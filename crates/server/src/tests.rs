//! Tests for the pure core: intents, filtering, identity and the wire.
//! The socket loop is covered by tests/socket.rs.

use prost::Message as _;
use tt_contracts::v1::{
    event, intent, server_message, Combatant, Creature, Encounter, Event, Grid, Hello, Intent,
    Level, Member, Role, RollDiceIntent, RollMode, RollVisibility, Scene, ServerMessage,
    SetControllersIntent, Token, Vec2,
};
use tt_contracts::v1::{ChatIntent, MoveTokenIntent};
use tt_rules::dice::Rng;

use crate::auth::{authenticate, parse_dev_token, AuthError, AuthMode};
use crate::campaign::{Campaign, Rejection, MAX_CHAT_CHARS, MAX_PATH_POINTS};
use crate::ids::{IdSource as _, SequentialIds};
use crate::net::{encode, rejection_message};
use crate::rng::RollSource;
use crate::view::Viewer;

// ------------------------------------------------------------------ helpers

/// Scripted randomness: cycles through `values`; `fail` simulates an OS
/// entropy failure. A d-N die shows `value % N + 1`.
struct Scripted {
    values: Vec<u64>,
    i: usize,
    fail: bool,
}

impl Scripted {
    fn new(values: &[u64]) -> Self {
        Self {
            values: values.to_vec(),
            i: 0,
            fail: false,
        }
    }
}

impl Rng for Scripted {
    fn next_u64(&mut self) -> u64 {
        let v = self.values[self.i % self.values.len()];
        self.i += 1;
        v
    }
}

impl RollSource for Scripted {
    fn take_failure(&mut self) -> bool {
        self.fail
    }
}

fn member(id: &str, role: Role) -> Member {
    Member {
        user_id: id.into(),
        display_name: id.into(),
        role: role as i32,
        online: false,
    }
}

fn token(id: &str, creature: &str, controllers: &[&str], hidden: bool, x: f32) -> Token {
    Token {
        token_id: id.into(),
        scene_id: "s1".into(),
        level_id: "l1".into(),
        creature_id: creature.into(),
        name: id.into(),
        position: Some(Vec2 { x, y: 105.0 }),
        hp_current: Some(10),
        hp_max: Some(12),
        hp_temp: Some(1),
        controller_user_ids: controllers.iter().map(|s| s.to_string()).collect(),
        hidden,
        ..Default::default()
    }
}

fn creature(id: &str, owner: &str) -> Creature {
    Creature {
        creature_id: id.into(),
        name: id.into(),
        owner_user_id: owner.into(),
        armor_class: 15,
        hp_current: 10,
        hp_max: 12,
        ..Default::default()
    }
}

/// Fill every token's live resources and spent recharge ids from its
/// creature, as the server does on create, seed load and re-import.
fn live(c: &mut Campaign) {
    for i in 0..c.tokens.len() {
        let sheet = c
            .creatures
            .iter()
            .find(|s| {
                !c.tokens[i].creature_id.is_empty() && s.creature_id == c.tokens[i].creature_id
            })
            .cloned();
        if let Some(sheet) = sheet {
            crate::campaign::fill_live_state(&mut c.tokens[i], &sheet);
        }
    }
}

/// [`live`], then mark `ids` as spent recharge abilities of `token_id`.
fn spent_on(c: &mut Campaign, token_id: &str, ids: &[&str]) {
    live(c);
    let t = c.tokens.iter_mut().find(|t| t.token_id == token_id);
    t.expect("token").recharge_spent_ability_ids = ids.iter().map(|s| s.to_string()).collect();
}

fn scene(id: &str, cell: f32, feet: f32) -> Scene {
    Scene {
        scene_id: id.into(),
        campaign_id: "camp".into(),
        name: id.into(),
        grid: Some(Grid {
            cell_size: cell,
            feet_per_cell: feet,
            ..Default::default()
        }),
        levels: vec![Level {
            level_id: format!("l-{id}"),
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// gm; players alice and bob; spectator spec.
/// Tokens: t-alice (alice, creature c-alice), t-goblin (nobody, creature
/// c-goblin), t-hidden (nobody, hidden, creature c-hidden).
fn campaign() -> Campaign {
    let mut s1 = scene("s1", 70.0, 5.0);
    s1.levels[0].level_id = "l1".into();
    Campaign {
        campaign_id: "camp".into(),
        members: vec![
            member("gm", Role::Gm),
            member("alice", Role::Player),
            member("bob", Role::Player),
            member("spec", Role::Spectator),
        ],
        scenes: vec![s1, scene("s2", 100.0, 10.0)],
        tokens: vec![
            token("t-alice", "c-alice", &["alice"], false, 105.0),
            token("t-goblin", "c-goblin", &[], false, 385.0),
            token("t-hidden", "c-hidden", &[], true, 525.0),
        ],
        creatures: vec![
            creature("c-alice", "alice"),
            creature("c-goblin", ""),
            creature("c-hidden", ""),
            creature("c-bob", "bob"),
        ],
        active_scene_id: "s1".into(),
        ..Default::default()
    }
}

fn viewer(c: &Campaign, id: &str) -> Viewer {
    Viewer {
        user_id: id.into(),
        role: c.role_of(id).expect("test user is a member"),
    }
}

fn intent_of(kind: intent::Kind) -> Intent {
    Intent {
        client_intent_id: "ci-1".into(),
        kind: Some(kind),
    }
}

fn p(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

fn mv(token_id: &str, path: Vec<Vec2>) -> Intent {
    intent_of(intent::Kind::MoveToken(MoveTokenIntent {
        token_id: token_id.into(),
        path,
        level_id: String::new(),
    }))
}

fn chat(text: &str) -> Intent {
    intent_of(intent::Kind::Chat(ChatIntent { text: text.into() }))
}

fn roll(notation: &str, mode: RollMode, vis: RollVisibility, label: &str) -> Intent {
    intent_of(intent::Kind::RollDice(RollDiceIntent {
        notation: notation.into(),
        mode: mode as i32,
        visibility: vis as i32,
        label: label.into(),
    }))
}

fn set_ctl(token_id: &str, users: &[&str]) -> Intent {
    intent_of(intent::Kind::SetControllers(SetControllersIntent {
        token_id: token_id.into(),
        controller_user_ids: users.iter().map(|s| s.to_string()).collect(),
    }))
}

/// Apply with fixed time, scripted dice and sequential ids.
fn run(c: &mut Campaign, actor: &str, i: Intent) -> Result<Vec<Event>, Rejection> {
    run_with(c, actor, i, &mut Scripted::new(&[0]))
}

fn run_with(
    c: &mut Campaign,
    actor: &str,
    i: Intent,
    rng: &mut Scripted,
) -> Result<Vec<Event>, Rejection> {
    c.apply(actor, i, 1_000, rng, &mut SequentialIds::new())
}

fn code(r: Result<Vec<Event>, Rejection>) -> &'static str {
    r.expect_err("expected a rejection").code
}

fn token_pos(c: &Campaign, id: &str) -> Option<Vec2> {
    c.tokens.iter().find(|t| t.token_id == id)?.position
}

fn roll_of(e: &Event) -> &tt_contracts::v1::RollResult {
    match e.kind.as_ref() {
        Some(event::Kind::DiceRolled(d)) => d.roll.as_ref().expect("roll present"),
        other => panic!("not a dice event: {other:?}"),
    }
}

/// Assert a rejected intent changed nothing.
fn assert_untouched(c: &Campaign, seq: u64, log: usize, tokens: &[Token]) {
    assert_eq!(c.seq, seq);
    assert_eq!(c.log.len(), log);
    assert_eq!(c.tokens, tokens);
}

// --------------------------------------------------------------- move_token

#[test]
fn gm_moves_any_token_and_state_changes() {
    let mut c = campaign();
    let events = run(
        &mut c,
        "gm",
        mv("t-goblin", vec![p(455.0, 105.0), p(455.0, 245.0)]),
    )
    .unwrap();
    assert_eq!(events.len(), 1);
    let e = &events[0];
    assert_eq!((e.seq, e.at_ms, e.scene_id.as_str()), (1, 1_000, "s1"));
    assert_eq!(e.actor_user_id, "gm");
    assert_eq!(e.client_intent_id, "ci-1");
    match e.kind.as_ref() {
        Some(event::Kind::TokenMoved(m)) => {
            // 385->455 = 70 units, then 140 units: 3 cells at 5 ft.
            assert_eq!(m.distance_feet, 15.0);
            assert_eq!(m.path.len(), 2);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(token_pos(&c, "t-goblin"), Some(p(455.0, 245.0)));
    assert_eq!(c.log, events);
}

#[test]
fn player_moves_controlled_token() {
    let mut c = campaign();
    run(&mut c, "alice", mv("t-alice", vec![p(175.0, 105.0)])).unwrap();
    assert_eq!(token_pos(&c, "t-alice"), Some(p(175.0, 105.0)));
}

#[test]
fn player_cannot_move_uncontrolled_missing_or_hidden_token() {
    let mut c = campaign();
    // Even a hidden token the player is (wrongly) listed on stays immovable.
    c.tokens[2].controller_user_ids = vec!["alice".into()];
    let before = c.tokens.clone();
    for id in ["t-goblin", "t-nope", "t-hidden"] {
        let r = run(&mut c, "alice", mv(id, vec![p(1.0, 1.0)]));
        assert_eq!(code(r), "not_permitted", "{id}");
    }
    // Bob does not control Alice's token.
    assert_eq!(
        code(run(&mut c, "bob", mv("t-alice", vec![p(1.0, 1.0)]))),
        "not_permitted"
    );
    assert_untouched(&c, 0, 0, &before);
}

#[test]
fn gm_gets_unknown_token() {
    let mut c = campaign();
    assert_eq!(
        code(run(&mut c, "gm", mv("t-nope", vec![p(1.0, 1.0)]))),
        "unknown_token"
    );
}

#[test]
fn set_controllers_then_player_can_move() {
    let mut c = campaign();
    assert_eq!(
        code(run(&mut c, "bob", mv("t-goblin", vec![p(1.0, 1.0)]))),
        "not_permitted"
    );
    run(&mut c, "gm", set_ctl("t-goblin", &["bob"])).unwrap();
    run(&mut c, "bob", mv("t-goblin", vec![p(1.0, 1.0)])).unwrap();
    assert_eq!(token_pos(&c, "t-goblin"), Some(p(1.0, 1.0)));
}

#[test]
fn bad_paths_are_rejected_and_change_nothing() {
    let mut c = campaign();
    let before = c.tokens.clone();
    let too_many = vec![p(1.0, 1.0); MAX_PATH_POINTS + 1];
    let cases: Vec<(Vec<Vec2>, &str)> = vec![
        (vec![], "empty_path"),
        (too_many, "path_too_long"),
        (vec![p(f32::NAN, 0.0)], "bad_coordinate"),
        (vec![p(0.0, f32::INFINITY)], "bad_coordinate"),
        (
            vec![p(1.0, 1.0), p(f32::NEG_INFINITY, 0.0)],
            "bad_coordinate",
        ),
        (vec![p(1.0e30, 0.0)], "bad_coordinate"),
    ];
    for (path, expected) in cases {
        assert_eq!(code(run(&mut c, "gm", mv("t-goblin", path))), expected);
    }
    assert_untouched(&c, 0, 0, &before);
    // The maximum is fine.
    run(
        &mut c,
        "gm",
        mv("t-goblin", vec![p(1.0, 1.0); MAX_PATH_POINTS]),
    )
    .unwrap();
}

#[test]
fn level_id_is_applied_or_rejected() {
    let mut c = campaign();
    let m = |level: &str| {
        intent_of(intent::Kind::MoveToken(MoveTokenIntent {
            token_id: "t-goblin".into(),
            path: vec![p(2.0, 2.0)],
            level_id: level.into(),
        }))
    };
    assert_eq!(code(run(&mut c, "gm", m("nowhere"))), "unknown_level");
    assert_eq!(c.tokens[1].level_id, "l1");
    run(&mut c, "gm", m("l1")).unwrap();
    assert_eq!(c.tokens[1].level_id, "l1");
}

#[test]
fn distance_uses_the_tokens_own_scene() {
    let mut c = campaign();
    c.tokens[1].scene_id = "s2".into();
    c.tokens[1].position = Some(p(0.0, 0.0));
    // s2: cell 100 units = 10 ft; 200 units = 20 ft (s1 would say 14 ft).
    let events = run(&mut c, "gm", mv("t-goblin", vec![p(200.0, 0.0)])).unwrap();
    match events[0].kind.as_ref() {
        Some(event::Kind::TokenMoved(m)) => assert_eq!(m.distance_feet, 20.0),
        other => panic!("{other:?}"),
    }
    assert_eq!(events[0].scene_id, "s2");
}

// --------------------------------------------------------------------- chat

#[test]
fn chat_happy_and_limits() {
    let mut c = campaign();
    let events = run(&mut c, "alice", chat("  hello  ")).unwrap();
    match events[0].kind.as_ref() {
        Some(event::Kind::ChatPosted(m)) => {
            assert_eq!((m.user_id.as_str(), m.text.as_str()), ("alice", "hello"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(code(run(&mut c, "alice", chat(""))), "empty_chat");
    assert_eq!(code(run(&mut c, "alice", chat(" \n\t "))), "empty_chat");
    run(&mut c, "alice", chat(&"x".repeat(MAX_CHAT_CHARS))).unwrap();
    assert_eq!(
        code(run(&mut c, "alice", chat(&"x".repeat(MAX_CHAT_CHARS + 1)))),
        "chat_too_long"
    );
    // Characters, not bytes.
    run(&mut c, "gm", chat(&"é".repeat(MAX_CHAT_CHARS))).unwrap();
    assert_eq!(c.seq, 3);
}

// -------------------------------------------------------------------- dice

#[test]
fn roll_happy_path_builds_full_result() {
    let mut c = campaign();
    // d20 shows 14 (13 % 20 + 1); 5 would be a d6 showing 6 but only one die.
    let mut rng = Scripted::new(&[13]);
    let i = roll(
        " D20 + 5 ",
        RollMode::Normal,
        RollVisibility::Public,
        "Stealth",
    );
    let events = run_with(&mut c, "alice", i, &mut rng).unwrap();
    let r = roll_of(&events[0]);
    assert_eq!(r.notation, "1d20+5");
    assert_eq!(r.total, 19);
    assert_eq!(r.dice.len(), 1);
    assert_eq!(r.dice[0].value, 14);
    assert_eq!(r.modifiers.len(), 1);
    assert_eq!(r.modifiers[0].value, 5);
    assert_eq!(r.roller_user_id, "alice");
    assert_eq!(r.label, "Stealth");
    assert_eq!(r.purpose, tt_contracts::v1::RollPurpose::Freeform as i32);
    assert_eq!(r.mode, RollMode::Normal as i32);
    assert_eq!(r.roll_id.len(), 36);
    assert!(!r.critical && !r.fumble);
}

#[test]
fn roll_critical_and_advantage_are_reported() {
    let mut c = campaign();
    let mut rng = Scripted::new(&[19, 4]);
    let i = roll("d20", RollMode::Advantage, RollVisibility::Public, "");
    let events = run_with(&mut c, "alice", i, &mut rng).unwrap();
    let r = roll_of(&events[0]);
    assert_eq!(r.mode, RollMode::Advantage as i32);
    assert_eq!(r.dice.len(), 2);
    assert_eq!(r.total, 20);
    assert!(r.critical);
}

#[test]
fn only_a_gm_can_hide_a_roll() {
    let mut c = campaign();
    let hidden = |who: &str, vis, c: &mut Campaign| {
        let events = run(c, who, roll("d20", RollMode::Normal, vis, "")).unwrap();
        roll_of(&events[0]).visibility
    };
    assert_eq!(
        hidden("alice", RollVisibility::GmOnly, &mut c),
        RollVisibility::Public as i32
    );
    assert_eq!(
        hidden("gm", RollVisibility::GmOnly, &mut c),
        RollVisibility::GmOnly as i32
    );
    assert_eq!(
        hidden("gm", RollVisibility::Public, &mut c),
        RollVisibility::Public as i32
    );
    assert_eq!(
        hidden("gm", RollVisibility::Unspecified, &mut c),
        RollVisibility::Public as i32
    );
}

#[test]
fn bad_notation_maps_to_dice_error_code() {
    let mut c = campaign();
    let go = |c: &mut Campaign, n: &str| {
        run(
            c,
            "alice",
            roll(n, RollMode::Normal, RollVisibility::Public, ""),
        )
    };
    let r = go(&mut c, "").unwrap_err();
    assert_eq!(r.code, "dice_empty");
    assert!(!r.message.is_empty());
    assert_eq!(code(go(&mut c, "2d")), "dice_syntax");
    assert_eq!(code(go(&mut c, "1d7")), "dice_bad_sides");
    assert_eq!(code(go(&mut c, "101d6")), "dice_too_many_dice");
    assert_eq!(c.seq, 0);
}

#[test]
fn label_limit() {
    let mut c = campaign();
    let go = |c: &mut Campaign, n: usize| {
        run(
            c,
            "alice",
            roll(
                "d20",
                RollMode::Normal,
                RollVisibility::Public,
                &"l".repeat(n),
            ),
        )
    };
    go(&mut c, 120).unwrap();
    assert_eq!(code(go(&mut c, 121)), "label_too_long");
}

#[test]
fn rng_failure_rejects_and_changes_nothing() {
    let mut c = campaign();
    let mut rng = Scripted::new(&[0]);
    rng.fail = true;
    let i = roll("d20", RollMode::Normal, RollVisibility::Public, "");
    assert_eq!(
        code(run_with(&mut c, "alice", i, &mut rng)),
        "rng_unavailable"
    );
    assert_eq!(c.seq, 0);
    assert!(c.log.is_empty());
}

// ---------------------------------------------------------- set_controllers

#[test]
fn set_controllers_rules() {
    let mut c = campaign();
    let before = c.tokens.clone();
    assert_eq!(
        code(run(&mut c, "alice", set_ctl("t-alice", &["alice", "bob"]))),
        "not_permitted"
    );
    assert_eq!(
        code(run(&mut c, "gm", set_ctl("t-nope", &["bob"]))),
        "unknown_token"
    );
    assert_eq!(
        code(run(&mut c, "gm", set_ctl("t-alice", &["bob", "ghost"]))),
        "unknown_user"
    );
    assert_eq!(
        code(run(&mut c, "gm", set_ctl("t-alice", &["spec"]))),
        "invalid_controller"
    );
    assert_untouched(&c, 0, 0, &before);

    let events = run(&mut c, "gm", set_ctl("t-alice", &["bob", "bob", "gm"])).unwrap();
    assert_eq!(c.tokens[0].controller_user_ids, ["bob", "gm"]);
    // Token update, then the creature sheet for the new controller.
    assert_eq!(events.len(), 2);
    assert_eq!((events[0].seq, events[1].seq), (1, 2));
    assert!(matches!(
        events[0].kind,
        Some(event::Kind::TokenUpserted(_))
    ));
    assert!(matches!(
        events[1].kind,
        Some(event::Kind::CreatureUpserted(_))
    ));
    // Clearing the list is allowed.
    run(&mut c, "gm", set_ctl("t-alice", &[])).unwrap();
    assert!(c.tokens[0].controller_user_ids.is_empty());
}

// --------------------------------------------------- spectators / the rest

#[test]
fn spectators_and_strangers_are_refused_everything() {
    let mut c = campaign();
    let before = c.tokens.clone();
    let intents = vec![
        mv("t-alice", vec![p(1.0, 1.0)]),
        chat("hi"),
        roll("d20", RollMode::Normal, RollVisibility::Public, ""),
        set_ctl("t-alice", &["spec"]),
        intent_of(intent::Kind::Undo(tt_contracts::v1::UndoIntent {
            event_seq: 1,
        })),
        Intent::default(),
    ];
    for who in ["spec", "nobody", ""] {
        for i in &intents {
            assert_eq!(code(run(&mut c, who, i.clone())), "not_permitted", "{who}");
        }
    }
    assert_untouched(&c, 0, 0, &before);
}

#[test]
fn an_intent_with_no_kind_is_malformed() {
    let mut c = campaign();
    let r = run(&mut c, "gm", Intent::default());
    assert_eq!(code(r), "malformed_intent");
    assert_eq!(c.seq, 0);
}

#[test]
fn seq_strictly_increases_and_log_matches() {
    let mut c = campaign();
    let mut seen = Vec::new();
    seen.extend(run(&mut c, "alice", chat("a")).unwrap());
    let _ = run(&mut c, "alice", chat(""));
    seen.extend(run(&mut c, "gm", set_ctl("t-goblin", &["bob"])).unwrap());
    seen.extend(run(&mut c, "bob", mv("t-goblin", vec![p(3.0, 3.0)])).unwrap());
    let seqs: Vec<u64> = seen.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [1, 2, 3, 4]);
    assert_eq!(c.seq, 4);
    assert_eq!(c.log, seen);
}

// ---------------------------------------------------------------- filtering

#[test]
fn gm_only_roll_reaches_only_the_gm() {
    let mut c = campaign();
    let secret = run(
        &mut c,
        "gm",
        roll("d20", RollMode::Normal, RollVisibility::GmOnly, ""),
    )
    .unwrap();
    let public = run(
        &mut c,
        "gm",
        roll("d20", RollMode::Normal, RollVisibility::Public, ""),
    )
    .unwrap();
    let (gm, alice, spec) = (viewer(&c, "gm"), viewer(&c, "alice"), viewer(&c, "spec"));
    assert!(c.event_for(&secret[0], &gm).is_some());
    assert!(c.event_for(&secret[0], &alice).is_none());
    assert!(c.event_for(&secret[0], &spec).is_none());
    assert!(c.event_for(&public[0], &alice).is_some());
    assert!(c.event_for(&public[0], &spec).is_some());
    // An unspecified visibility is never shared.
    let mut odd = public[0].clone();
    if let Some(event::Kind::DiceRolled(d)) = odd.kind.as_mut() {
        d.roll.as_mut().unwrap().visibility = RollVisibility::Unspecified as i32;
    }
    assert!(c.event_for(&odd, &alice).is_none());
    assert!(c.event_for(&odd, &gm).is_some());
}

#[test]
fn snapshot_omits_what_a_player_may_not_see() {
    let c = campaign();
    let s = c.snapshot_for(&viewer(&c, "alice"));
    assert_eq!((s.user_id.as_str(), s.role), ("alice", Role::Player as i32));
    assert_eq!(s.seq, 0);
    assert_eq!(s.active_scene_id, "s1");
    assert_eq!(s.members.len(), 4);
    assert_eq!(s.scenes.len(), 2);
    let ids: Vec<&str> = s.tokens.iter().map(|t| t.token_id.as_str()).collect();
    assert_eq!(ids, ["t-alice", "t-goblin"]);
    // Controlled token keeps hp; the goblin loses it.
    assert_eq!(s.tokens[0].hp_current, Some(10));
    assert_eq!(s.tokens[0].hp_max, Some(12));
    assert_eq!(s.tokens[0].hp_temp, Some(1));
    assert_eq!(
        (
            s.tokens[1].hp_current,
            s.tokens[1].hp_max,
            s.tokens[1].hp_temp
        ),
        (None, None, None)
    );
    // Alice's sheet only: not the goblin's, not hidden, not Bob's.
    let sheets: Vec<&str> = s.creatures.iter().map(|c| c.creature_id.as_str()).collect();
    assert_eq!(sheets, ["c-alice"]);
}

#[test]
fn snapshot_for_gm_and_others() {
    let c = campaign();
    let gm = c.snapshot_for(&viewer(&c, "gm"));
    assert_eq!((gm.user_id.as_str(), gm.role), ("gm", Role::Gm as i32));
    assert_eq!(gm.tokens.len(), 3);
    assert!(gm.tokens.iter().all(|t| t.hp_current == Some(10)));
    assert_eq!(gm.creatures.len(), 4);
    let bob = c.snapshot_for(&viewer(&c, "bob"));
    assert_eq!(bob.tokens[0].hp_current, None);
    let sheets: Vec<&str> = bob
        .creatures
        .iter()
        .map(|c| c.creature_id.as_str())
        .collect();
    assert_eq!(sheets, ["c-bob"]);
    let spec = c.snapshot_for(&viewer(&c, "spec"));
    assert_eq!(
        (spec.user_id.as_str(), spec.role),
        ("spec", Role::Spectator as i32)
    );
    assert_eq!(spec.tokens.len(), 2);
    assert!(spec.tokens.iter().all(|t| t.hp_current.is_none()));
    assert!(spec.creatures.is_empty());
}

#[test]
fn spectator_listed_as_controller_still_sees_no_hp_or_sheet() {
    let mut c = campaign();
    c.tokens[0].controller_user_ids.push("spec".into());
    c.creatures[0].owner_user_id = "spec".into();
    let s = c.snapshot_for(&viewer(&c, "spec"));
    assert!(s.tokens.iter().all(|t| t.hp_current.is_none()));
    assert!(s.creatures.is_empty());
}

#[test]
fn hidden_token_events_do_not_reach_players() {
    let mut c = campaign();
    let moved = run(&mut c, "gm", mv("t-hidden", vec![p(9.0, 9.0)])).unwrap();
    let upserted = run(&mut c, "gm", set_ctl("t-hidden", &["bob"])).unwrap();
    for who in ["alice", "bob", "spec"] {
        let v = viewer(&c, who);
        for e in moved.iter().chain(&upserted) {
            assert!(c.event_for(e, &v).is_none(), "{who} got {:?}", e.kind);
        }
    }
    let gm = viewer(&c, "gm");
    assert!(moved
        .iter()
        .chain(&upserted)
        .all(|e| c.event_for(e, &gm).is_some()));
    // Control of a hidden token does not reveal it or its creature either.
    let s = c.snapshot_for(&viewer(&c, "bob"));
    assert!(s.tokens.iter().all(|t| t.token_id != "t-hidden"));
    assert!(s.creatures.iter().all(|c| c.creature_id != "c-hidden"));
}

#[test]
fn visible_token_move_reaches_everyone() {
    let mut c = campaign();
    let moved = run(&mut c, "gm", mv("t-goblin", vec![p(9.0, 9.0)])).unwrap();
    for who in ["gm", "alice", "bob", "spec"] {
        assert!(c.event_for(&moved[0], &viewer(&c, who)).is_some(), "{who}");
    }
}

#[test]
fn token_upserted_redacts_hp_for_non_controllers() {
    let mut c = campaign();
    let events = run(&mut c, "gm", set_ctl("t-goblin", &["bob"])).unwrap();
    let hp_of = |who: &str| match c.event_for(&events[0], &viewer(&c, who)).map(|e| e.kind) {
        Some(Some(event::Kind::TokenUpserted(u))) => u.token.map(|t| t.hp_current),
        other => panic!("{who}: {other:?}"),
    };
    assert_eq!(hp_of("gm"), Some(Some(10)));
    assert_eq!(hp_of("bob"), Some(Some(10)));
    assert_eq!(hp_of("alice"), Some(None));
    assert_eq!(hp_of("spec"), Some(None));
    // The source event in the log keeps the full token.
    assert!(matches!(
        &c.log[0].kind,
        Some(event::Kind::TokenUpserted(u)) if u.token.as_ref().unwrap().hp_current == Some(10)
    ));
    // A controller who is removed gets a redacted token.
    let after = run(&mut c, "gm", set_ctl("t-goblin", &[])).unwrap();
    match c
        .event_for(&after[0], &viewer(&c, "bob"))
        .and_then(|e| e.kind)
    {
        Some(event::Kind::TokenUpserted(u)) => assert_eq!(u.token.unwrap().hp_current, None),
        other => panic!("{other:?}"),
    }
}

#[test]
fn new_controller_gets_the_creature_sheet() {
    let mut c = campaign();
    let events = run(&mut c, "gm", set_ctl("t-goblin", &["bob"])).unwrap();
    let sheet = &events[1];
    assert!(c.event_for(sheet, &viewer(&c, "gm")).is_some());
    assert!(c.event_for(sheet, &viewer(&c, "bob")).is_some());
    assert!(c.event_for(sheet, &viewer(&c, "alice")).is_none());
    assert!(c.event_for(sheet, &viewer(&c, "spec")).is_none());
    let ids: Vec<String> = c
        .snapshot_for(&viewer(&c, "bob"))
        .creatures
        .into_iter()
        .map(|c| c.creature_id)
        .collect();
    assert_eq!(ids, ["c-goblin", "c-bob"]);
}

#[test]
fn encounters_whose_combatants_are_all_hidden_or_missing_are_gm_only() {
    let mut c = campaign();
    let enc = |token: &str| Encounter {
        encounter_id: format!("e-{token}"),
        scene_id: "s1".into(),
        combatants: vec![Combatant {
            token_id: token.into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    c.encounters = vec![enc("t-alice"), enc("t-hidden"), enc("t-missing")];
    let alice = c.snapshot_for(&viewer(&c, "alice"));
    assert_eq!(alice.encounters.len(), 1);
    assert_eq!(alice.encounters[0].encounter_id, "e-t-alice");
    assert_eq!(c.snapshot_for(&viewer(&c, "gm")).encounters.len(), 3);
}

#[test]
fn event_kinds_not_emitted_yet_default_to_gm_only() {
    let c = campaign();
    let mk = |kind| Event {
        seq: 1,
        kind: Some(kind),
        ..Default::default()
    };
    let removed = mk(event::Kind::TokenRemoved(tt_contracts::v1::TokenRemoved {
        token_id: "t-goblin".into(),
    }));
    let undone = mk(event::Kind::EventUndone(tt_contracts::v1::EventUndone {
        undone_seq: 1,
    }));
    let empty = Event::default();
    let (gm, alice) = (viewer(&c, "gm"), viewer(&c, "alice"));
    for e in [&removed, &undone, &empty] {
        assert!(c.event_for(e, &alice).is_none());
    }
    assert!(c.event_for(&removed, &gm).is_some());
    assert!(c.event_for(&undone, &gm).is_some());
}

// ----------------------------------------------------------------- identity

fn hello(token: &str, campaign_id: &str) -> Hello {
    Hello {
        campaign_id: campaign_id.into(),
        session_token: token.into(),
        last_seq: 0,
        server_instance: String::new(),
    }
}

#[test]
fn dev_token_parsing() {
    assert_eq!(parse_dev_token("dev:alice"), Some("alice"));
    assert_eq!(parse_dev_token("dev:a:b"), Some("a:b"));
    assert_eq!(parse_dev_token("dev:"), None);
    assert_eq!(parse_dev_token("alice"), None);
    assert_eq!(parse_dev_token("gm"), None);
    assert_eq!(parse_dev_token(""), None);
    assert_eq!(parse_dev_token("DEV:alice"), None);
}

#[test]
fn dev_auth_signs_in_members_with_their_role() {
    let c = campaign();
    let v = authenticate(&c, &AuthMode::Dev, &hello("dev:gm", "")).unwrap();
    assert_eq!((v.user_id.as_str(), v.role), ("gm", Role::Gm));
    let v = authenticate(&c, &AuthMode::Dev, &hello("dev:alice", "camp")).unwrap();
    assert_eq!(v.role, Role::Player);
    let v = authenticate(&c, &AuthMode::Dev, &hello("dev:spec", "")).unwrap();
    assert_eq!(v.role, Role::Spectator);
}

#[test]
fn dev_auth_refuses_everyone_else() {
    let c = campaign();
    let err = |t: &str, id: &str| authenticate(&c, &AuthMode::Dev, &hello(t, id)).unwrap_err();
    assert_eq!(err("dev:mallory", ""), AuthError::UnknownMember);
    assert_eq!(err("", ""), AuthError::BadToken);
    assert_eq!(err("dev:", ""), AuthError::BadToken);
    assert_eq!(err("alice", ""), AuthError::BadToken);
    assert_eq!(err("dev:alice", "other-campaign"), AuthError::WrongCampaign);
    // A member with an unset role is not a player by default.
    let mut odd = campaign();
    odd.members.push(Member {
        user_id: "odd".into(),
        ..Default::default()
    });
    assert_eq!(
        authenticate(&odd, &AuthMode::Dev, &hello("dev:odd", "")).unwrap_err(),
        AuthError::UnknownMember
    );
}

#[test]
fn disabled_dev_auth_refuses_every_hello() {
    let c = campaign();
    for token in ["dev:gm", "dev:alice", "dev:mallory", "", "gm"] {
        assert_eq!(
            authenticate(&c, &AuthMode::Disabled, &hello(token, "")).unwrap_err(),
            AuthError::Disabled
        );
    }
}

// ------------------------------------------------------------- invite auth

use crate::auth::{choose_mode, digest_to_hex, hash_secret, new_secret, Members};

/// Members for gm, alice and spec with fresh secrets: (members, secrets).
fn invite_members(c: &Campaign) -> (Members, Vec<(String, String)>) {
    let secrets: Vec<(String, String)> = ["gm", "alice", "spec"]
        .iter()
        .map(|id| (id.to_string(), new_secret().unwrap()))
        .collect();
    let entries = secrets
        .iter()
        .map(|(id, s)| (id.clone(), hash_secret(s)))
        .collect();
    (Members::from_entries(entries, &c.members).unwrap(), secrets)
}

#[test]
fn invite_secret_signs_in_with_the_campaign_role() {
    let c = campaign();
    let (members, secrets) = invite_members(&c);
    let mode = AuthMode::Invite(members);
    let roles = [Role::Gm, Role::Player, Role::Spectator];
    for ((id, secret), role) in secrets.iter().zip(roles) {
        let v = authenticate(&c, &mode, &hello(secret, "camp")).unwrap();
        assert_eq!((v.user_id.as_str(), v.role), (id.as_str(), role));
    }
}

#[test]
fn invite_refuses_wrong_short_long_and_empty_tokens() {
    let c = campaign();
    let (members, secrets) = invite_members(&c);
    let mode = AuthMode::Invite(members);
    let good = &secrets[0].1;
    let almost = format!("{}x", &good[..good.len() - 1]);
    let longer = format!("{good}A");
    let shorter = good[..good.len() - 1].to_string();
    for token in [
        "",
        "x",
        almost.as_str(),
        longer.as_str(),
        shorter.as_str(),
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        assert_eq!(
            authenticate(&c, &mode, &hello(token, "")).unwrap_err(),
            AuthError::BadToken,
            "{token:?}"
        );
    }
    // The digest itself is not a secret that signs in.
    let digest_hex = digest_to_hex(&hash_secret(good));
    assert_eq!(
        authenticate(&c, &mode, &hello(&digest_hex, "")).unwrap_err(),
        AuthError::BadToken
    );
}

#[test]
fn invite_mode_refuses_dev_tokens_and_wrong_campaign() {
    let c = campaign();
    let (members, secrets) = invite_members(&c);
    let mode = AuthMode::Invite(members);
    for token in ["dev:gm", "dev:alice", "gm"] {
        assert_eq!(
            authenticate(&c, &mode, &hello(token, "")).unwrap_err(),
            AuthError::BadToken
        );
    }
    assert_eq!(
        authenticate(&c, &mode, &hello(&secrets[0].1, "other-campaign")).unwrap_err(),
        AuthError::WrongCampaign
    );
}

#[test]
fn members_file_parses_and_matches() {
    let c = campaign();
    let secret = new_secret().unwrap();
    assert_eq!(secret.len(), 43);
    let json = format!(
        r#"{{ "members": [ {{ "user_id": "alice", "secret_sha256": "{}" }} ] }}"#,
        digest_to_hex(&hash_secret(&secret))
    );
    let members = Members::parse(&json, &c.members).unwrap();
    assert_eq!(members.lookup(&secret), Some("alice"));
    assert_eq!(members.lookup("nope"), None);
    assert!(!format!("{members:?}").contains(&digest_to_hex(&hash_secret(&secret))));
}

#[test]
fn members_file_refuses_bad_shapes() {
    let c = campaign();
    let d1 = digest_to_hex(&hash_secret("one"));
    let d2 = digest_to_hex(&hash_secret("two"));
    let entry = |id: &str, d: &str| format!(r#"{{"user_id":"{id}","secret_sha256":"{d}"}}"#);
    let file = |entries: &[String]| format!(r#"{{"members":[{}]}}"#, entries.join(","));
    let upper = d1.to_uppercase();
    let cases: Vec<(String, &str)> = vec![
        ("not json".into(), "not valid JSON"),
        ("[]".into(), "\"members\" array"),
        (r#"{"members":[]}"#.into(), "no members"),
        (file(&[entry("mallory", &d1)]), "not a member"),
        (
            file(&[entry("alice", &d1), entry("alice", &d2)]),
            "appears twice",
        ),
        (
            file(&[entry("alice", &d1), entry("gm", &d1)]),
            "same secret_sha256",
        ),
        (file(&[entry("alice", "abc")]), "64 lowercase hex"),
        (file(&[entry("alice", &upper)]), "64 lowercase hex"),
        (
            file(&[entry("alice", &format!("{d1}00"))]),
            "64 lowercase hex",
        ),
        (file(&[entry("", &d1)]), "non-empty"),
        (
            r#"{"members":[{"user_id":"alice"}]}"#.into(),
            "64 lowercase hex",
        ),
    ];
    for (json, expect) in cases {
        let err = Members::parse(&json, &c.members).unwrap_err();
        assert!(err.contains(expect), "{err:?} should mention {expect:?}");
        assert!(
            !err.contains(&d1) && !err.contains(&d2),
            "error leaks a digest"
        );
    }
}

#[test]
fn both_auth_modes_at_once_are_refused() {
    let c = campaign();
    let json = format!(
        r#"{{"members":[{{"user_id":"gm","secret_sha256":"{}"}}]}}"#,
        digest_to_hex(&hash_secret("s"))
    );
    let err = choose_mode(true, Some(&json), &c.members).unwrap_err();
    assert!(err.contains("TT_DEV_AUTH") && err.contains("TT_MEMBERS_FILE"));
    assert!(matches!(
        choose_mode(true, None, &c.members),
        Ok(AuthMode::Dev)
    ));
    assert!(matches!(
        choose_mode(false, Some(&json), &c.members),
        Ok(AuthMode::Invite(_))
    ));
    assert!(matches!(
        choose_mode(false, None, &c.members),
        Ok(AuthMode::Disabled)
    ));
}

// --------------------------------------------------------------------- wire

#[test]
fn server_messages_round_trip_through_prost() {
    let mut c = campaign();
    let events = run(
        &mut c,
        "gm",
        roll("2d6+1", RollMode::Normal, RollVisibility::Public, "x"),
    )
    .unwrap();
    let msgs = vec![
        server_message::Kind::Event(events[0].clone()),
        server_message::Kind::Snapshot(c.snapshot_for(&viewer(&c, "alice"))),
        rejection_message("ci-9", &Rejection::new("not_permitted", "no"))
            .kind
            .unwrap(),
    ];
    for kind in msgs {
        let bytes = encode(kind.clone());
        let decoded = ServerMessage::decode(bytes.as_ref()).unwrap();
        assert_eq!(decoded.kind, Some(kind));
    }
}

// -------------------------------------------------------- set_level_background

fn asset(id: &str) -> tt_contracts::v1::AssetRef {
    tt_contracts::v1::AssetRef {
        asset_id: id.into(),
        media_type: "image/png".into(),
        url: format!("http://x/assets/{id}.png"),
        width: 64,
        height: 32,
    }
}

fn set_bg(scene: &str, level: &str, asset_id: &str) -> Intent {
    intent_of(intent::Kind::SetLevelBackground(
        tt_contracts::v1::SetLevelBackgroundIntent {
            scene_id: scene.into(),
            level_id: level.into(),
            asset_id: asset_id.into(),
        },
    ))
}

fn background_of(c: &Campaign, scene: &str, level: &str) -> Option<tt_contracts::v1::AssetRef> {
    c.scenes
        .iter()
        .find(|s| s.scene_id == scene)?
        .levels
        .iter()
        .find(|l| l.level_id == level)?
        .background
        .clone()
}

#[test]
fn gm_sets_and_clears_a_level_background() {
    let mut c = campaign();
    c.register_asset(asset("a1"));
    let events = run(&mut c, "gm", set_bg("s1", "l1", "a1")).expect("accepted");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].scene_id, "s1");
    assert_eq!(events[0].seq, 1);
    match events[0].kind.as_ref() {
        Some(event::Kind::SceneUpserted(u)) => {
            let scene = u.scene.as_ref().expect("scene");
            assert_eq!(scene.levels[0].background, Some(asset("a1")));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(background_of(&c, "s1", "l1"), Some(asset("a1")));
    // Other scenes untouched.
    assert_eq!(background_of(&c, "s2", "l-s2"), None);

    let events = run(&mut c, "gm", set_bg("s1", "l1", "")).expect("clear");
    assert_eq!(events.len(), 1);
    assert_eq!(background_of(&c, "s1", "l1"), None);
    assert_eq!(c.seq, 2);
}

#[test]
fn set_level_background_rejections_change_nothing() {
    let mut c = campaign();
    c.register_asset(asset("a1"));
    let scenes = c.scenes.clone();
    let tokens = c.tokens.clone();
    let cases = [
        ("alice", set_bg("s1", "l1", "a1"), "not_permitted"),
        ("spec", set_bg("s1", "l1", "a1"), "not_permitted"),
        ("gm", set_bg("nope", "l1", "a1"), "unknown_scene"),
        ("gm", set_bg("s1", "l-s2", "a1"), "unknown_level"),
        ("gm", set_bg("s1", "l1", "missing"), "unknown_asset"),
    ];
    for (actor, i, want) in cases {
        assert_eq!(code(run(&mut c, actor, i)), want);
        assert_untouched(&c, 0, 0, &tokens);
        assert_eq!(c.scenes, scenes);
    }
}

#[test]
fn snapshot_for_shows_the_new_background_to_everyone() {
    let mut c = campaign();
    c.register_asset(asset("a1"));
    run(&mut c, "gm", set_bg("s1", "l1", "a1")).expect("accepted");
    for who in ["gm", "alice", "spec"] {
        let snap = c.snapshot_for(&viewer(&c, who));
        let level = &snap.scenes[0].levels[0];
        assert_eq!(level.background, Some(asset("a1")), "{who}");
    }
}

#[test]
fn registering_an_asset_twice_keeps_the_first_record() {
    let mut c = campaign();
    c.register_asset(asset("a1"));
    let mut other = asset("a1");
    other.url = "http://elsewhere/a1.png".into();
    c.register_asset(other);
    assert_eq!(c.assets.get("a1"), Some(&asset("a1")));
    assert_eq!(c.assets.len(), 1);
}

fn seed_ref(id: &str) -> Option<tt_contracts::v1::AssetRef> {
    Some(tt_contracts::v1::AssetRef {
        asset_id: id.into(),
        ..Default::default()
    })
}

#[test]
fn seed_image_references_get_the_stored_file() {
    let mut c = campaign();
    c.scenes[0].levels[0].background = seed_ref("a1");
    c.tokens[0].image = seed_ref("a2");
    c.creatures[0].portrait = seed_ref("a2");
    c.register_asset(asset("a1"));
    c.register_asset(asset("a2"));
    assert!(c.resolve_seed_assets().is_empty());
    assert_eq!(c.scenes[0].levels[0].background, Some(asset("a1")));
    assert_eq!(c.tokens[0].image, Some(asset("a2")));
    assert_eq!(c.creatures[0].portrait, Some(asset("a2")));
}

#[test]
fn seed_references_with_a_url_or_no_stored_file_are_kept() {
    let mut c = campaign();
    let mut explicit = asset("a1");
    explicit.url = "https://cdn.example/a1.png".into();
    c.scenes[0].levels[0].background = Some(explicit.clone());
    c.tokens[0].image = seed_ref("gone");
    c.tokens[1].image = seed_ref("gone");
    c.register_asset(asset("a1"));
    assert_eq!(c.resolve_seed_assets(), vec!["gone".to_string()]);
    assert_eq!(c.scenes[0].levels[0].background, Some(explicit));
    assert_eq!(c.tokens[0].image, seed_ref("gone"));
}

// -------------------------------------------------------------- use_ability

mod use_ability {
    use super::*;
    use tt_contracts::v1 as pb;

    fn attack_step(bonus: i32, dice: &str) -> pb::EffectStep {
        pb::EffectStep {
            step: Some(pb::effect_step::Step::Attack(pb::AttackStep {
                to_hit_bonus: bonus,
                damage: vec![pb::DamagePart {
                    dice: dice.into(),
                    r#type: pb::DamageType::Slashing as i32,
                }],
            })),
        }
    }

    fn ability(id: &str, shape: pb::TargetShape, steps: Vec<pb::EffectStep>) -> pb::Ability {
        pb::Ability {
            ability_id: id.into(),
            name: id.into(),
            targeting: Some(pb::Targeting {
                shape: shape as i32,
                range_feet: 30.0,
                max_targets: 1,
                ..Default::default()
            }),
            steps,
            ..Default::default()
        }
    }

    /// The test campaign plus abilities. c-alice: `sword` (free), `smite`
    /// (spends 1 of 2 `slots`), `empty` (needs 1 of 0 `none`), `fireball`
    /// (cone, not implemented), `save` (a save step), `bad-dice` (unparsable
    /// damage dice). c-goblin: `claw`. Plus a token with no creature.
    fn armed() -> Campaign {
        let mut c = campaign();
        let attack = |id| {
            ability(
                id,
                pb::TargetShape::Creatures,
                vec![attack_step(5, "1d8+3")],
            )
        };
        let alice = c.creatures.iter_mut().find(|x| x.creature_id == "c-alice");
        let alice = alice.expect("c-alice");
        let mut smite = attack("smite");
        smite.resource_key = "slots".into();
        smite.resource_amount = 1;
        let mut empty = attack("empty");
        empty.resource_key = "none".into();
        empty.resource_amount = 1;
        alice.abilities = vec![
            attack("sword"),
            smite,
            empty,
            ability(
                "fireball",
                pb::TargetShape::Cone,
                vec![attack_step(5, "1d8")],
            ),
            ability(
                "save",
                pb::TargetShape::Creatures,
                vec![pb::EffectStep {
                    step: Some(pb::effect_step::Step::Save(pb::SaveStep::default())),
                }],
            ),
            ability(
                "bad-dice",
                pb::TargetShape::Creatures,
                vec![attack_step(5, "banana")],
            ),
        ];
        alice.resources = vec![pb::Resource {
            key: "slots".into(),
            label: "slots".into(),
            current: 2,
            max: 2,
        }];
        let goblin = c.creatures.iter_mut().find(|x| x.creature_id == "c-goblin");
        goblin.expect("c-goblin").abilities = vec![ability(
            "claw",
            pb::TargetShape::Creatures,
            vec![attack_step(4, "1d6")],
        )];
        c.tokens.push(token("t-bare", "", &["alice"], false, 175.0));
        live(&mut c);
        c
    }

    fn use_ab(source: &str, ability: &str, targets: &[&str]) -> Intent {
        intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
            source_token_id: source.into(),
            ability_id: ability.into(),
            target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }))
    }

    fn resolution_of(e: &Event) -> &pb::Resolution {
        match e.kind.as_ref() {
            Some(event::Kind::ResolutionUpdated(u)) => u.resolution.as_ref().expect("resolution"),
            other => panic!("not a resolution event: {other:?}"),
        }
    }

    /// Attack roll 15 (+5 = 20, a hit on AC 15), damage 4 (+3).
    fn hit_script() -> Scripted {
        Scripted::new(&[14, 3])
    }

    /// The live slots of the token t-alice (the creature's are the template).
    fn slots(c: &Campaign) -> i32 {
        c.tokens
            .iter()
            .find(|x| x.token_id == "t-alice")
            .and_then(|x| x.resources.first())
            .map(|r| r.current)
            .expect("slots")
    }

    #[test]
    fn controller_attack_appends_one_resolution_event() {
        let mut c = armed();
        let hp_before: Vec<(i32, i32)> = c
            .creatures
            .iter()
            .map(|x| (x.hp_current, x.hp_max))
            .collect();
        let tokens_before = c.tokens.clone();
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "sword", &["t-goblin"]),
            &mut hit_script(),
        )
        .unwrap();
        // No resource spent: the resolution, then the goblin's token.
        assert_eq!(events.len(), 2);
        let e = &events[0];
        assert_eq!((e.seq, e.scene_id.as_str()), (1, "s1"));
        assert_eq!(e.actor_user_id, "alice");
        assert_eq!(e.client_intent_id, "ci-1");
        assert!(e.warnings.is_empty());
        let r = resolution_of(e);
        assert_eq!(r.state, pb::ResolutionState::Done as i32);
        assert_eq!(r.source_token_id, "t-alice");
        assert_eq!(r.ability_id, "sword");
        assert_eq!(r.outcomes.len(), 1);
        let o = &r.outcomes[0];
        assert_eq!(o.token_id, "t-goblin");
        assert_eq!(o.outcome, pb::HitOutcome::Hit as i32);
        assert_eq!(o.roll.as_ref().expect("attack").total, 20);
        assert_eq!(o.damage_rolls.len(), 1);
        assert_eq!(o.damage_rolls[0].total, 7);
        // Damage lands on the token only: 7 hits 1 temporary then 6 hit
        // points (10 to 4), so Bloodied. Creature sheets never change.
        let hp_after: Vec<(i32, i32)> = c
            .creatures
            .iter()
            .map(|x| (x.hp_current, x.hp_max))
            .collect();
        assert_eq!(hp_before, hp_after);
        assert!(!o.dropped_to_zero);
        assert_eq!(o.damage.len(), 1);
        assert_eq!(o.damage[0].applied, 7);
        let goblin = c.tokens.iter().find(|t| t.token_id == "t-goblin").unwrap();
        assert_eq!(
            (goblin.hp_current, goblin.hp_temp, goblin.health_state),
            (Some(4), Some(0), pb::HealthState::Bloodied as i32)
        );
        match events[1].kind.as_ref() {
            Some(event::Kind::TokenUpserted(u)) => {
                assert_eq!(u.token.as_ref(), Some(goblin));
            }
            other => panic!("expected TokenUpserted, got {other:?}"),
        }
        assert_eq!(events[1].seq, 2);
        assert_eq!(events[1].client_intent_id, "ci-1");
        let others: Vec<&Token> = tokens_before
            .iter()
            .filter(|t| t.token_id != "t-goblin")
            .collect();
        for t in others {
            assert!(c.tokens.contains(t), "{} is unchanged", t.token_id);
        }
    }

    #[test]
    fn gm_can_use_any_creatures_ability() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-goblin", "claw", &["t-alice"]),
            &mut hit_script(),
        )
        .unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(resolution_of(&events[0]).ability_id, "claw");
        assert_eq!(events[0].actor_user_id, "gm");
    }

    #[test]
    fn spent_resource_adds_the_source_token_after_the_resolution() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "smite", &["t-goblin"]),
            &mut hit_script(),
        )
        .unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(
            events.iter().map(|e| e.seq).collect::<Vec<_>>(),
            [1, 2, 3],
            "consecutive seq"
        );
        assert!(events.iter().all(|e| e.client_intent_id == "ci-1"));
        assert!(matches!(
            events[0].kind,
            Some(event::Kind::ResolutionUpdated(_))
        ));
        assert!(matches!(
            events[1].kind,
            Some(event::Kind::TokenUpserted(_))
        ));
        match events[2].kind.as_ref() {
            Some(event::Kind::TokenUpserted(u)) => {
                let t = u.token.as_ref().expect("token");
                assert_eq!(t.token_id, "t-alice");
                assert_eq!(t.resources[0].current, 1);
            }
            other => panic!("expected TokenUpserted, got {other:?}"),
        }
        assert_eq!(slots(&c), 1, "token state updated");
        let sheet = c.creatures.iter().find(|x| x.creature_id == "c-alice");
        assert_eq!(sheet.unwrap().resources[0].current, 2, "template untouched");
    }

    #[test]
    fn warnings_ride_on_the_resolution_event_and_never_stop_the_action() {
        let mut c = armed();
        // `smite` now costs 3 of the 2 slots: it warns, still spends (the
        // slots floor at 0) and so emits a TokenUpserted for the source too. The goblin
        // is also moved beyond the 30 ft range (t-alice at x=105, 8 cells =
        // 40 ft).
        c.creatures
            .iter_mut()
            .find(|x| x.creature_id == "c-alice")
            .expect("c-alice")
            .abilities
            .iter_mut()
            .find(|a| a.ability_id == "smite")
            .expect("smite")
            .resource_amount = 3;
        c.scenes[0].grid.as_mut().expect("grid").kind = pb::GridKind::Square as i32;
        c.tokens
            .iter_mut()
            .find(|t| t.token_id == "t-goblin")
            .expect("goblin")
            .position = Some(p(385.0 + 280.0, 105.0));
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "smite", &["t-goblin"]),
            &mut hit_script(),
        )
        .unwrap();
        assert_eq!(events.len(), 3, "resolution, goblin token, source token");
        assert!(matches!(
            events[2].kind,
            Some(event::Kind::TokenUpserted(_))
        ));
        assert_eq!(slots(&c), 0, "slots floor at zero");
        let r = resolution_of(&events[0]);
        let codes: Vec<&str> = r.warnings.iter().map(|w| w.code.as_str()).collect();
        assert_eq!(codes, ["not_enough_resource", "out_of_range"]);
        assert_eq!(events[0].warnings, r.warnings);
        // Only the first event carries them.
        assert!(events[1].warnings.is_empty() && events[2].warnings.is_empty());
        assert_eq!(r.outcomes.len(), 1, "still rolled");
    }

    #[test]
    fn plain_intents_carry_no_warnings() {
        let mut c = armed();
        let e = run(&mut c, "alice", chat("hi")).unwrap();
        assert!(e[0].warnings.is_empty());
    }

    #[test]
    fn ids_are_filled_non_empty_and_unique_and_rolls_are_public() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "sword", &["t-goblin"]),
            &mut hit_script(),
        )
        .unwrap();
        let r = resolution_of(&events[0]);
        let o = &r.outcomes[0];
        let rolls: Vec<&pb::RollResult> = o.roll.iter().chain(o.damage_rolls.iter()).collect();
        assert_eq!(rolls.len(), 2);
        let mut ids: Vec<&str> = rolls.iter().map(|x| x.roll_id.as_str()).collect();
        ids.push(&r.resolution_id);
        assert!(ids.iter().all(|i| !i.is_empty()));
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "ids unique: {ids:?}");
        for roll in rolls {
            assert_eq!(roll.roller_user_id, "alice");
            assert_eq!(roll.visibility, RollVisibility::Public as i32);
        }
    }

    #[test]
    fn gm_rolls_are_attributed_to_the_gm_and_public() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-goblin", "claw", &["t-alice"]),
            &mut hit_script(),
        )
        .unwrap();
        let o = &resolution_of(&events[0]).outcomes[0];
        let roll = o.roll.as_ref().expect("attack");
        assert_eq!(roll.roller_user_id, "gm");
        assert_eq!(roll.visibility, RollVisibility::Public as i32);
    }

    #[test]
    fn log_keeps_every_event_unredacted_in_order() {
        let mut c = armed();
        let mut all = Vec::new();
        all.extend(run(&mut c, "alice", chat("a")).unwrap());
        all.extend(
            run_with(
                &mut c,
                "alice",
                use_ab("t-alice", "smite", &["t-goblin"]),
                &mut hit_script(),
            )
            .unwrap(),
        );
        // A hidden target: only the GM may receive it, but the log keeps it.
        all.extend(
            run_with(
                &mut c,
                "gm",
                use_ab("t-alice", "sword", &["t-hidden"]),
                &mut hit_script(),
            )
            .unwrap(),
        );
        assert_eq!(
            all.iter().map(|e| e.seq).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(c.log, all);
        assert_eq!(c.seq, 6);
        let kept = resolution_of(&c.log[1]);
        assert_eq!(kept.outcomes[0].damage_rolls.len(), 1);
        assert!(matches!(c.log[2].kind, Some(event::Kind::TokenUpserted(_))));
        assert!(matches!(c.log[3].kind, Some(event::Kind::TokenUpserted(_))));
        assert_eq!(resolution_of(&c.log[4]).outcomes[0].token_id, "t-hidden");
        // The hidden token's numbers are in the log, unredacted.
        match c.log[5].kind.as_ref() {
            Some(event::Kind::TokenUpserted(u)) => {
                let t = u.token.as_ref().expect("token");
                assert_eq!((t.token_id.as_str(), t.hp_max), ("t-hidden", Some(12)));
                assert!(t.hp_current.is_some());
            }
            other => panic!("expected TokenUpserted, got {other:?}"),
        }
    }

    /// A rejected use leaves seq, log, tokens and creatures untouched.
    fn assert_rejected(c: &mut Campaign, actor: &str, i: Intent, expect: &str) {
        let (seq, log, tokens, creatures) =
            (c.seq, c.log.len(), c.tokens.clone(), c.creatures.clone());
        let r = run_with(c, actor, i, &mut hit_script());
        assert_eq!(code(r), expect);
        assert_untouched(c, seq, log, &tokens);
        assert_eq!(c.creatures, creatures);
    }

    #[test]
    fn permission_failures_are_not_permitted_and_leak_nothing() {
        let mut c = armed();
        // Not a controller; hidden; missing.
        for source in ["t-goblin", "t-hidden", "t-nobody"] {
            assert_rejected(
                &mut c,
                "alice",
                use_ab(source, "claw", &["t-alice"]),
                "not_permitted",
            );
        }
        // Another player's token; a spectator.
        assert_rejected(
            &mut c,
            "bob",
            use_ab("t-alice", "sword", &["t-goblin"]),
            "not_permitted",
        );
        assert_rejected(
            &mut c,
            "spec",
            use_ab("t-alice", "sword", &["t-goblin"]),
            "not_permitted",
        );
        // A hidden source token the player controls is still invisible.
        c.tokens
            .iter_mut()
            .find(|t| t.token_id == "t-alice")
            .expect("alice token")
            .hidden = true;
        assert_rejected(
            &mut c,
            "alice",
            use_ab("t-alice", "sword", &["t-goblin"]),
            "not_permitted",
        );
    }

    #[test]
    fn gm_naming_a_missing_source_gets_unknown_token() {
        let mut c = armed();
        assert_rejected(
            &mut c,
            "gm",
            use_ab("t-nobody", "sword", &["t-goblin"]),
            "unknown_token",
        );
    }

    #[test]
    fn source_without_a_creature_is_no_creature() {
        let mut c = armed();
        assert_rejected(
            &mut c,
            "alice",
            use_ab("t-bare", "sword", &["t-goblin"]),
            "no_creature",
        );
        // A token whose creature id points nowhere is the same.
        c.tokens
            .push(token("t-ghost", "c-gone", &["alice"], false, 175.0));
        assert_rejected(
            &mut c,
            "alice",
            use_ab("t-ghost", "sword", &["t-goblin"]),
            "no_creature",
        );
    }

    #[test]
    fn unknown_ability_is_rejected() {
        let mut c = armed();
        assert_rejected(
            &mut c,
            "alice",
            use_ab("t-alice", "no-such", &["t-goblin"]),
            "unknown_ability",
        );
        assert_rejected(&mut c, "gm", use_ab("t-alice", "", &[]), "unknown_ability");
    }

    #[test]
    fn creature_ability_without_targets_is_no_targets() {
        let mut c = armed();
        assert_rejected(
            &mut c,
            "alice",
            use_ab("t-alice", "smite", &[]),
            "no_targets",
        );
        assert_eq!(slots(&c), 2, "nothing spent");
    }

    #[test]
    fn bad_targets_are_unknown_target() {
        let mut c = armed();
        // Missing; hidden from a player; no creature.
        for target in ["t-nobody", "t-hidden", "t-bare"] {
            assert_rejected(
                &mut c,
                "alice",
                use_ab("t-alice", "sword", &["t-goblin", target]),
                "unknown_target",
            );
        }
        // The GM may target a hidden token, but not a missing one.
        assert_rejected(
            &mut c,
            "gm",
            use_ab("t-alice", "sword", &["t-nobody"]),
            "unknown_target",
        );
        assert_rejected(
            &mut c,
            "gm",
            use_ab("t-alice", "sword", &["t-bare"]),
            "unknown_target",
        );
        run(&mut c, "gm", use_ab("t-alice", "sword", &["t-hidden"])).unwrap();
    }

    #[test]
    fn unsupported_abilities_are_not_implemented() {
        let mut c = armed();
        for id in ["save", "bad-dice"] {
            assert_rejected(
                &mut c,
                "alice",
                use_ab("t-alice", id, &["t-goblin"]),
                "not_implemented",
            );
        }
        assert_eq!(slots(&c), 2);
    }

    #[test]
    fn entropy_failure_rejects_and_spends_nothing() {
        let mut c = armed();
        let mut rng = hit_script();
        rng.fail = true;
        let r = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "smite", &["t-goblin"]),
            &mut rng,
        );
        assert_eq!(code(r), "rng_unavailable");
        assert_eq!((c.seq, c.log.len(), slots(&c)), (0, 0, 2));
    }

    // ------------------------------------------------------------ visibility

    #[test]
    fn public_resolution_reaches_every_viewer() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "sword", &["t-goblin"]),
            &mut hit_script(),
        )
        .unwrap();
        let gm_copy = c.event_for(&events[0], &viewer(&c, "gm"));
        assert_eq!(gm_copy.as_ref(), Some(&events[0]), "the GM's copy is whole");
        for who in ["alice", "bob", "spec"] {
            let got = c
                .event_for(&events[0], &viewer(&c, who))
                .unwrap_or_else(|| panic!("{who} sees it"));
            let (full, seen) = (resolution_of(&events[0]), resolution_of(&got));
            assert_eq!(seen.outcomes.len(), full.outcomes.len(), "{who}");
            // The goblin's sheet is not theirs to see: no applied damage.
            assert!(seen.outcomes.iter().all(|o| o.damage.is_empty()), "{who}");
        }
    }

    #[test]
    fn resolution_with_a_hidden_token_is_gm_only() {
        let mut c = armed();
        // Hidden target, GM attacker.
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-alice", "sword", &["t-hidden"]),
            &mut hit_script(),
        )
        .unwrap();
        assert!(c.event_for(&events[0], &viewer(&c, "gm")).is_some());
        for who in ["alice", "bob", "spec"] {
            assert!(c.event_for(&events[0], &viewer(&c, who)).is_none());
        }
        // Hidden source (a monster in hiding attacks a player).
        c.creatures
            .iter_mut()
            .find(|x| x.creature_id == "c-hidden")
            .expect("hidden creature")
            .abilities = vec![ability(
            "stab",
            pb::TargetShape::Creatures,
            vec![attack_step(4, "1d6")],
        )];
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-hidden", "stab", &["t-alice"]),
            &mut hit_script(),
        )
        .unwrap();
        assert!(c.event_for(&events[0], &viewer(&c, "alice")).is_none());
        assert!(c.event_for(&events[0], &viewer(&c, "gm")).is_some());
    }

    #[test]
    fn a_monsters_resource_warning_reaches_only_those_who_see_its_sheet() {
        let mut c = armed();
        // The goblin's claw needs a use it does not have: the engine warns
        // not_enough_resource, naming the goblin's resource and uses left.
        let goblin = c
            .creatures
            .iter_mut()
            .find(|x| x.creature_id == "c-goblin")
            .expect("c-goblin");
        goblin.resources = vec![pb::Resource {
            key: "uses".into(),
            label: "uses".into(),
            current: 0,
            max: 1,
        }];
        goblin.abilities[0].resource_key = "uses".into();
        goblin.abilities[0].resource_amount = 1;
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-goblin", "claw", &["t-alice"]),
            &mut hit_script(),
        )
        .unwrap();
        let has_warning = |e: &Event| {
            e.warnings.iter().any(|w| w.code == "not_enough_resource")
                || resolution_of(e)
                    .warnings
                    .iter()
                    .any(|w| w.code == "not_enough_resource")
        };
        assert!(has_warning(&events[0]), "the log keeps the warning");
        let gm_copy = c.event_for(&events[0], &viewer(&c, "gm")).expect("gm");
        assert!(has_warning(&gm_copy), "the GM sees it");
        for who in ["alice", "bob", "spec"] {
            let copy = c
                .event_for(&events[0], &viewer(&c, who))
                .unwrap_or_else(|| panic!("{who} still gets the public resolution"));
            assert!(
                !has_warning(&copy),
                "{who} must not learn the goblin's uses"
            );
            let (full, seen) = (resolution_of(&events[0]), resolution_of(&copy));
            assert_eq!(seen.outcomes.len(), full.outcomes.len(), "{who}");
            for (a, b) in seen.outcomes.iter().zip(&full.outcomes) {
                assert_eq!(
                    a.roll.as_ref().map(|r| r.total),
                    b.roll.as_ref().map(|r| r.total),
                    "{who} still sees the totals"
                );
            }
        }
    }

    // ------------------------------------------------ #133 result cards

    fn copy_for(c: &Campaign, e: &Event, who: &str) -> Event {
        c.event_for(e, &viewer(c, who))
            .unwrap_or_else(|| panic!("{who} receives the resolution"))
    }

    fn codes(warnings: &[pb::Warning]) -> Vec<&str> {
        warnings.iter().map(|w| w.code.as_str()).collect()
    }

    #[test]
    fn player_attack_on_a_monster_hides_applied_damage_and_keeps_own_dice() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "sword", &["t-goblin"]),
            &mut hit_script(),
        )
        .unwrap();
        let full = resolution_of(&events[0]);
        assert!(!full.outcomes[0].damage.is_empty(), "the log has applied");
        let gm = copy_for(&c, &events[0], "gm");
        assert_eq!(&gm, &events[0], "the GM copy is whole");
        let mine = copy_for(&c, &events[0], "alice");
        let o = &resolution_of(&mine).outcomes[0];
        assert!(o.damage.is_empty(), "no applied damage for the goblin");
        // Alice's own rolls keep their dice, modifiers and notation.
        assert_eq!(o.roll, full.outcomes[0].roll);
        assert_eq!(o.damage_rolls, full.outcomes[0].damage_rolls);
        assert!(!o.roll.as_ref().unwrap().dice.is_empty());
        assert!(!o.damage_rolls[0].notation.is_empty());
        // Bob cannot see alice's sheet either: totals only.
        let theirs = copy_for(&c, &events[0], "bob");
        let o = &resolution_of(&theirs).outcomes[0];
        let r = o.roll.as_ref().unwrap();
        assert!(r.dice.is_empty() && r.modifiers.is_empty() && r.notation.is_empty());
        assert_eq!(r.total, full.outcomes[0].roll.as_ref().unwrap().total);
    }

    #[test]
    fn healing_dice_are_a_healing_roll_on_every_outcome_and_redacted_like_damage_rolls() {
        let mut c = armed();
        let heal = pb::EffectStep {
            step: Some(pb::effect_step::Step::Flat(pb::FlatStep {
                damage: Vec::new(),
                healing_dice: "1d8+2".into(),
            })),
        };
        let mut mend = ability("mend", pb::TargetShape::Creatures, vec![heal]);
        mend.targeting.as_mut().unwrap().max_targets = 2;
        let alice = c.creatures.iter_mut().find(|x| x.creature_id == "c-alice");
        alice.expect("c-alice").abilities.push(mend);
        // Faces 5 for the one healing die: 5 + 2 = 7.
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "mend", &["t-alice", "t-goblin"]),
            &mut Scripted::new(&[4]),
        )
        .unwrap();
        let full = resolution_of(&events[0]);
        assert_eq!(full.outcomes.len(), 2);
        for o in &full.outcomes {
            assert!(o.damage_rolls.is_empty(), "healing is not a damage roll");
            assert_eq!(o.healing_rolls.len(), 1);
            let r = &o.healing_rolls[0];
            assert_eq!(r.purpose, pb::RollPurpose::Healing as i32);
            assert_eq!((r.notation.as_str(), r.total), ("1d8+2", 7));
            assert_eq!(r.label, "mend healing");
            assert_eq!(r.roller_user_id, "alice");
            assert_eq!(r.roller_creature_id, "c-alice");
            assert!(!r.roll_id.is_empty());
        }
        // The same roll, copied to both targets, so one id.
        assert_eq!(
            full.outcomes[0].healing_rolls[0].roll_id,
            full.outcomes[1].healing_rolls[0].roll_id
        );
        assert_ne!(
            full.outcomes[0].healing_rolls[0].roll_id,
            String::new(),
            "ids are minted"
        );
        // Alice sees her own dice; bob, who cannot see her sheet, gets the
        // total only.
        let mine = copy_for(&c, &events[0], "alice");
        assert_eq!(
            resolution_of(&mine).outcomes[0].healing_rolls,
            full.outcomes[0].healing_rolls
        );
        let theirs = copy_for(&c, &events[0], "bob");
        let r = &resolution_of(&theirs).outcomes[0].healing_rolls[0];
        assert!(r.dice.is_empty() && r.modifiers.is_empty() && r.notation.is_empty());
        assert_eq!(r.total, 7);
    }

    #[test]
    fn monster_attack_on_a_player_blanks_its_rolls_but_keeps_totals_and_own_damage() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-goblin", "claw", &["t-alice"]),
            &mut hit_script(),
        )
        .unwrap();
        let full = resolution_of(&events[0]);
        let (fr, fd) = (
            full.outcomes[0].roll.as_ref().unwrap(),
            &full.outcomes[0].damage_rolls[0],
        );
        assert!(!fr.dice.is_empty() && !fr.modifiers.is_empty() && !fd.dice.is_empty());
        assert_eq!(&copy_for(&c, &events[0], "gm"), &events[0]);
        let mine = copy_for(&c, &events[0], "alice");
        let o = &resolution_of(&mine).outcomes[0];
        for (seen, orig) in [(o.roll.as_ref().unwrap(), fr), (&o.damage_rolls[0], fd)] {
            assert!(seen.dice.is_empty(), "no dice");
            assert!(seen.modifiers.is_empty(), "no modifiers");
            assert!(seen.notation.is_empty(), "no notation");
            assert_eq!(seen.total, orig.total);
            assert_eq!((seen.critical, seen.fumble), (orig.critical, orig.fumble));
            assert_eq!(seen.roll_id, orig.roll_id);
            assert_eq!(seen.label, orig.label);
            assert_eq!(seen.purpose, orig.purpose);
            assert_eq!(seen.visibility, orig.visibility);
        }
        // Alice sees her own sheet: the applied damage on her token stays.
        assert!(!full.outcomes[0].damage.is_empty());
        assert_eq!(o.damage, full.outcomes[0].damage);
    }

    #[test]
    fn sheet_warnings_are_stripped_for_players_and_kept_for_the_gm() {
        let mut c = armed();
        let goblin = c
            .creatures
            .iter_mut()
            .find(|x| x.creature_id == "c-goblin")
            .expect("c-goblin");
        goblin.abilities[0].targeting.as_mut().unwrap().range_feet = 5.0;
        goblin.abilities[0].recharge = Some(pb::Recharge { min_roll: 5 });
        goblin.abilities[0].recharge_spent = true;
        c.tokens
            .push(token("t-bob", "c-bob", &["bob"], false, 245.0));
        spent_on(&mut c, "t-goblin", &["claw"]);
        c.scenes[0].grid.as_mut().expect("grid").kind = pb::GridKind::Square as i32;
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-goblin", "claw", &["t-alice", "t-bob"]),
            &mut hit_script(),
        )
        .unwrap();
        let sent = codes(&resolution_of(&events[0]).warnings);
        for code in ["ability_recharging", "too_many_targets", "out_of_range"] {
            assert!(sent.contains(&code), "{code} in {sent:?}");
        }
        let gm = copy_for(&c, &events[0], "gm");
        assert_eq!(&gm, &events[0]);
        for who in ["alice", "bob", "spec"] {
            let copy = copy_for(&c, &events[0], who);
            assert!(resolution_of(&copy).warnings.is_empty(), "{who}");
            assert!(copy.warnings.is_empty(), "{who}");
        }
    }

    #[test]
    fn condition_immune_is_kept_only_for_those_who_see_the_targets_sheet() {
        let mut c = armed();
        for id in ["c-goblin", "c-alice"] {
            c.creatures
                .iter_mut()
                .find(|x| x.creature_id == id)
                .expect("creature")
                .condition_immunities = vec!["poisoned".into()];
        }
        let hex = ability(
            "hex",
            pb::TargetShape::Creatures,
            vec![pb::EffectStep {
                step: Some(pb::effect_step::Step::ApplyEffect(pb::ApplyEffectStep {
                    effect_id: "poisoned".into(),
                    ..Default::default()
                })),
            }],
        );
        for id in ["c-alice", "c-goblin"] {
            c.creatures
                .iter_mut()
                .find(|x| x.creature_id == id)
                .expect("creature")
                .abilities
                .push(hex.clone());
        }
        let immune = |e: &Event| codes(&resolution_of(e).warnings).contains(&"condition_immune");
        // Alice poisons the goblin (immune): alice cannot see its sheet.
        let events = run(&mut c, "alice", use_ab("t-alice", "hex", &["t-goblin"])).unwrap();
        assert!(immune(&events[0]));
        assert!(immune(&copy_for(&c, &events[0], "gm")));
        assert!(!immune(&copy_for(&c, &events[0], "alice")));
        // The goblin poisons alice (immune): alice owns that sheet.
        let events = run(&mut c, "gm", use_ab("t-goblin", "hex", &["t-alice"])).unwrap();
        assert!(immune(&copy_for(&c, &events[0], "alice")));
        assert!(!immune(&copy_for(&c, &events[0], "bob")));
    }

    #[test]
    fn a_player_never_receives_a_monsters_creature() {
        let mut c = armed();
        // Give the goblin a spendable resource: the claw spends it on the
        // goblin TOKEN, and no creature event is emitted at all.
        let goblin = c
            .creatures
            .iter_mut()
            .find(|x| x.creature_id == "c-goblin")
            .expect("c-goblin");
        goblin.resources = vec![pb::Resource {
            key: "uses".into(),
            label: "uses".into(),
            current: 1,
            max: 1,
        }];
        goblin.abilities[0].resource_key = "uses".into();
        goblin.abilities[0].resource_amount = 1;
        live(&mut c);
        let mut all = Vec::new();
        all.extend(
            run_with(
                &mut c,
                "alice",
                use_ab("t-alice", "smite", &["t-goblin"]),
                &mut hit_script(),
            )
            .unwrap(),
        );
        all.extend(
            run_with(
                &mut c,
                "gm",
                use_ab("t-goblin", "claw", &["t-alice"]),
                &mut hit_script(),
            )
            .unwrap(),
        );
        let monsters = ["c-goblin", "c-hidden"];
        assert!(
            all.iter()
                .all(|e| !matches!(e.kind, Some(event::Kind::CreatureUpserted(_)))),
            "an ability use never emits a creature"
        );
        assert_eq!(
            c.creatures
                .iter()
                .find(|x| x.creature_id == "c-goblin")
                .unwrap()
                .resources[0]
                .current,
            1,
            "the template keeps its value"
        );
        assert_eq!(
            c.tokens
                .iter()
                .find(|x| x.token_id == "t-goblin")
                .unwrap()
                .resources[0]
                .current,
            0
        );
        for who in ["alice", "bob", "spec"] {
            let v = viewer(&c, who);
            let snap = c.snapshot_for(&v);
            assert!(
                snap.creatures
                    .iter()
                    .all(|x| !monsters.contains(&x.creature_id.as_str())),
                "{who} snapshot"
            );
            for e in &all {
                if let Some(out) = c.event_for(e, &v) {
                    if let Some(event::Kind::CreatureUpserted(u)) = out.kind {
                        let id = u.creature.expect("creature").creature_id;
                        assert!(!monsters.contains(&id.as_str()), "{who} got {id}");
                    }
                }
            }
        }
        // The goblin's own sheet is still the GM's.
        assert!(c
            .snapshot_for(&viewer(&c, "gm"))
            .creatures
            .iter()
            .any(|x| x.creature_id == "c-goblin"));
    }

    #[test]
    fn live_pools_in_the_source_token_event_keep_hp_visibility() {
        let mut c = armed();
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "smite", &["t-goblin"]),
            &mut hit_script(),
        )
        .unwrap();
        // alice's token: everyone sees it, but only the GM and its controller
        // see the live pools.
        let pools = |who: &str| {
            let out = c.event_for(&events[2], &viewer(&c, who)).expect("event");
            let Some(event::Kind::TokenUpserted(u)) = out.kind else {
                panic!("token event")
            };
            u.token.expect("token").resources.len()
        };
        assert_eq!(pools("gm"), 1);
        assert_eq!(pools("alice"), 1);
        assert_eq!(pools("bob"), 0);
        assert_eq!(pools("spec"), 0);
    }
}

// ------------------------------------------------- applied results (#100)

/// Everything a rejected intent must leave alone.
type State = (
    u64,
    usize,
    Vec<Token>,
    Vec<Creature>,
    usize,
    std::collections::HashMap<String, bool>,
);

fn state_of(c: &Campaign) -> State {
    (
        c.seq,
        c.log.len(),
        c.tokens.clone(),
        c.creatures.clone(),
        c.groups.len(),
        c.removed_token_hidden.clone(),
    )
}

/// Abilities that change state, run against the plain test campaign.
mod applying {
    use super::*;
    use tt_contracts::v1 as pb;

    fn part(dice: &str, ty: pb::DamageType) -> pb::DamagePart {
        pb::DamagePart {
            dice: dice.into(),
            r#type: ty as i32,
        }
    }

    fn ability(id: &str, shape: pb::TargetShape, steps: Vec<pb::effect_step::Step>) -> pb::Ability {
        pb::Ability {
            ability_id: id.into(),
            name: id.into(),
            targeting: Some(pb::Targeting {
                shape: shape as i32,
                range_feet: 0.0,
                max_targets: 0,
                ..Default::default()
            }),
            steps: steps
                .into_iter()
                .map(|s| pb::EffectStep { step: Some(s) })
                .collect(),
            ..Default::default()
        }
    }

    fn attack() -> pb::effect_step::Step {
        pb::effect_step::Step::Attack(pb::AttackStep {
            to_hit_bonus: 5,
            damage: vec![part("1d8+3", pb::DamageType::Slashing)],
        })
    }

    fn save(half: bool) -> pb::effect_step::Step {
        pb::effect_step::Step::Save(pb::SaveStep {
            ability: pb::AbilityScore::Dexterity as i32,
            dc: 100,
            damage: vec![part("2d6", pb::DamageType::Fire)],
            half_on_success: half,
        })
    }

    fn effect(id: &str, unit: pb::DurationUnit, amount: u32) -> pb::effect_step::Step {
        pb::effect_step::Step::ApplyEffect(pb::ApplyEffectStep {
            effect_id: id.into(),
            duration: Some(pb::Duration {
                unit: unit as i32,
                amount,
                concentration: false,
            }),
            only_on_failure: false,
        })
    }

    /// Alice's creature gets: `sword` (attack), `burn` (a Dex save DC 100 for
    /// 2d6 fire, then `burning` for a minute), `blast` (the same save, cone),
    /// `ward` (a two round `warded` effect and nothing else).
    fn world() -> Campaign {
        let mut c = campaign();
        let alice = c.creatures.iter_mut().find(|x| x.creature_id == "c-alice");
        alice.expect("c-alice").abilities = vec![
            ability("sword", pb::TargetShape::Creatures, vec![attack()]),
            ability(
                "burn",
                pb::TargetShape::Creatures,
                vec![save(false), effect("burning", pb::DurationUnit::Minutes, 1)],
            ),
            ability("blast", pb::TargetShape::Cone, vec![save(true)]),
            ability(
                "ward",
                pb::TargetShape::Creatures,
                vec![effect("warded", pb::DurationUnit::Rounds, 2)],
            ),
        ];
        c
    }

    fn use_ab(source: &str, ability: &str, targets: &[&str]) -> Intent {
        intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
            source_token_id: source.into(),
            ability_id: ability.into(),
            target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }))
    }

    fn resolution_of(e: &Event) -> &pb::Resolution {
        match e.kind.as_ref() {
            Some(event::Kind::ResolutionUpdated(u)) => u.resolution.as_ref().expect("resolution"),
            other => panic!("not a resolution event: {other:?}"),
        }
    }

    fn token_of(e: &Event) -> &Token {
        match e.kind.as_ref() {
            Some(event::Kind::TokenUpserted(u)) => u.token.as_ref().expect("token"),
            other => panic!("not a token event: {other:?}"),
        }
    }

    fn stored<'a>(c: &'a Campaign, id: &str) -> &'a Token {
        c.tokens.iter().find(|t| t.token_id == id).expect("token")
    }

    #[test]
    fn a_shared_damage_roll_has_one_id_and_every_other_roll_its_own() {
        let mut c = world();
        // Every die shows 6: the save fails (6 + 0 < 100), 2d6 = 12.
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-alice", "burn", &["t-goblin", "t-hidden"]),
            &mut Scripted::new(&[5]),
        )
        .unwrap();
        let r = resolution_of(&events[0]);
        let burn: Vec<_> = r.outcomes.iter().filter(|o| o.step_index == 0).collect();
        assert_eq!(burn.len(), 2);
        let (a, b) = (&burn[0], &burn[1]);
        assert_eq!(a.damage_rolls.len(), 1);
        assert_eq!(a.damage_rolls[0], b.damage_rolls[0], "a copy, id included");
        assert!(!a.damage_rolls[0].roll_id.is_empty());
        let saves = [&a.roll, &b.roll].map(|r| r.as_ref().expect("save").roll_id.clone());
        assert_ne!(saves[0], saves[1], "each save roll has its own id");
        assert!(!saves.contains(&a.damage_rolls[0].roll_id));

        // Attack damage is rolled per target: equal-looking rolls stay apart.
        let mut c = world();
        c.creatures[0].abilities[0] = ability(
            "sword",
            pb::TargetShape::Creatures,
            vec![attack(), attack()],
        );
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-alice", "sword", &["t-goblin", "t-hidden"]),
            // Each hit: d20 15 (+5 beats AC 15), then 1d8 = 6.
            &mut Scripted::new(&[14, 5, 14, 5]),
        )
        .unwrap();
        let r = resolution_of(&events[0]);
        assert_eq!(r.outcomes.len(), 2);
        let (x, y) = (&r.outcomes[0], &r.outcomes[1]);
        assert_eq!(x.damage_rolls[0].total, y.damage_rolls[0].total);
        assert_ne!(x.damage_rolls[0].roll_id, y.damage_rolls[0].roll_id);
        let mut ids: Vec<&str> = r
            .outcomes
            .iter()
            .flat_map(|o| o.roll.iter().chain(o.damage_rolls.iter()))
            .map(|x| x.roll_id.as_str())
            .collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "four rolls, four ids");
    }

    #[test]
    fn damage_and_conditions_land_on_each_target_token_in_engine_order() {
        let mut c = world();
        let creatures_before = c.creatures.clone();
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "burn", &["t-goblin", "t-alice"]),
            &mut Scripted::new(&[5]),
        )
        .unwrap();
        // alice may target a visible goblin and herself.
        assert_eq!(events.len(), 3);
        assert_eq!(events.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(events.iter().all(|e| e.client_intent_id == "ci-1"));
        let r = resolution_of(&events[0]);
        assert_eq!(r.state, pb::ResolutionState::Done as i32);
        let (goblin, alice) = (token_of(&events[1]), token_of(&events[2]));
        assert_eq!(goblin.token_id, "t-goblin");
        assert_eq!(alice.token_id, "t-alice");
        // 12 fire: 1 temporary, 11 of 10 hit points, floor at 0.
        for t in [goblin, alice] {
            assert_eq!(
                (t.hp_current, t.hp_temp, t.health_state),
                (Some(0), Some(0), pb::HealthState::Down as i32)
            );
            assert_eq!(t.conditions, ["burning"]);
            assert_eq!(stored(&c, &t.token_id), t);
        }
        assert_eq!(c.creatures, creatures_before, "sheets are not changed");
        assert!(r.outcomes.iter().all(|o| o.dropped_to_zero));
        // The one group names exactly the two tokens.
        let g = c.groups.last().expect("group");
        assert_eq!((g.first_seq, g.last_seq), (1, 3));
        assert_eq!(g.changed_token_ids, ["t-alice", "t-goblin"]);
        assert!(g.changed_creature_ids.is_empty());
    }

    #[test]
    fn a_target_whose_state_did_not_change_gets_no_token_event() {
        let mut c = world();
        // A miss: d20 shows 1, no damage, nothing applied.
        let events = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "sword", &["t-goblin"]),
            &mut Scripted::new(&[0]),
        )
        .unwrap();
        assert_eq!(events.len(), 1);
        let g = c.groups.last().expect("group");
        assert!(g.changed_token_ids.is_empty() && g.changed_creature_ids.is_empty());
    }

    #[test]
    fn an_area_ability_resolves_with_area_not_checked() {
        let mut c = world();
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-alice", "blast", &["t-goblin"]),
            &mut Scripted::new(&[5]),
        )
        .unwrap();
        let r = resolution_of(&events[0]);
        let codes: Vec<&str> = r.warnings.iter().map(|w| w.code.as_str()).collect();
        assert_eq!(codes, ["area_not_checked"]);
        assert_eq!(events[0].warnings, r.warnings);
        assert_eq!(token_of(&events[1]).token_id, "t-goblin");
    }

    #[test]
    fn a_token_with_no_hit_points_warns_and_gets_no_token_event() {
        let mut c = world();
        let mut ghost = token("t-ghost", "c-goblin", &[], false, 455.0);
        (ghost.hp_current, ghost.hp_max, ghost.hp_temp) = (None, None, None);
        c.tokens.push(ghost);
        let events = run_with(
            &mut c,
            "gm",
            use_ab("t-alice", "burn", &["t-ghost"]),
            &mut Scripted::new(&[5]),
        )
        .unwrap();
        let r = resolution_of(&events[0]);
        assert!(r.warnings.iter().any(|w| w.code == "no_hit_points"));
        assert!(events
            .iter()
            .all(|e| !matches!(&e.kind, Some(event::Kind::TokenUpserted(u))
                if u.token.as_ref().is_some_and(|t| t.hp_current.is_some()))));
    }

    #[test]
    fn the_scenes_running_encounter_decides_the_timers() {
        let mut c = world();
        c.encounters.push(Encounter {
            encounter_id: "enc-1".into(),
            scene_id: "s1".into(),
            round: 3,
            combatants: vec![
                Combatant {
                    token_id: "t-alice".into(),
                    ..Default::default()
                },
                Combatant {
                    token_id: "t-goblin".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        });
        let events = run(&mut c, "alice", use_ab("t-alice", "ward", &["t-goblin"])).unwrap();
        let g = token_of(&events[1]);
        assert_eq!(g.conditions, ["warded"]);
        assert_eq!(g.condition_timers.len(), 1);
        let t = &g.condition_timers[0];
        assert_eq!(
            (t.effect_id.as_str(), t.encounter_id.as_str(), t.ends_round),
            ("warded", "enc-1", 5)
        );
        assert_eq!(t.source_token_id, "t-alice");
        // An encounter on another scene does not count.
        let mut c = world();
        c.encounters.push(Encounter {
            encounter_id: "enc-2".into(),
            scene_id: "s2".into(),
            round: 1,
            ..Default::default()
        });
        let events = run(&mut c, "alice", use_ab("t-alice", "ward", &["t-goblin"])).unwrap();
        assert!(token_of(&events[1]).condition_timers.is_empty());
        assert!(resolution_of(&events[0])
            .warnings
            .iter()
            .any(|w| w.code == "duration_not_tracked"));
    }

    #[test]
    fn rejected_abilities_leave_everything_unchanged() {
        let mut c = world();
        let before = state_of(&c);
        let mut rng = Scripted::new(&[5]);
        rng.fail = true;
        let r = run_with(
            &mut c,
            "gm",
            use_ab("t-alice", "burn", &["t-goblin"]),
            &mut rng,
        );
        assert_eq!(code(r), "rng_unavailable");
        assert_eq!(state_of(&c), before);
    }
}

// ------------------------------------------- set hp, conditions, tokens

mod intents {
    use super::*;
    use tt_contracts::v1 as pb;

    fn refuse(c: &mut Campaign, actor: &str, i: Intent, expect: &str) {
        let before = state_of(c);
        assert_eq!(code(run(c, actor, i)), expect);
        assert_eq!(state_of(c), before, "{expect}: state changed");
    }

    fn set_hp(token_id: &str, cur: i32, temp: i32) -> Intent {
        intent_of(intent::Kind::SetHitPoints(pb::SetHitPointsIntent {
            token_id: token_id.into(),
            hp_current: cur,
            hp_temp: temp,
        }))
    }

    fn set_cond(token_id: &str, add: &[&str], remove: &[&str]) -> Intent {
        let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        intent_of(intent::Kind::SetConditions(pb::SetConditionsIntent {
            token_id: token_id.into(),
            add: own(add),
            remove: own(remove),
        }))
    }

    fn create(f: impl FnOnce(&mut pb::CreateTokenIntent)) -> Intent {
        let mut t = pb::CreateTokenIntent {
            scene_id: "s1".into(),
            position: Some(p(35.0, 35.0)),
            ..Default::default()
        };
        f(&mut t);
        intent_of(intent::Kind::CreateToken(t))
    }

    fn remove(token_id: &str) -> Intent {
        intent_of(intent::Kind::RemoveToken(pb::RemoveTokenIntent {
            token_id: token_id.into(),
        }))
    }

    fn stored<'a>(c: &'a Campaign, id: &str) -> &'a Token {
        c.tokens.iter().find(|t| t.token_id == id).expect("token")
    }

    fn token_of(e: &Event) -> &Token {
        match e.kind.as_ref() {
            Some(event::Kind::TokenUpserted(u)) => u.token.as_ref().expect("token"),
            other => panic!("not a token event: {other:?}"),
        }
    }

    // -------------------------------------------------------- set_hit_points

    #[test]
    fn gm_and_controller_set_hit_points() {
        let mut c = campaign();
        let sheets = c.creatures.clone();
        let events = run(&mut c, "alice", set_hp("t-alice", 3, 0)).unwrap();
        assert_eq!(events.len(), 1);
        let t = token_of(&events[0]);
        // 3 of 12 is a quarter or less: near death. Temporary HP cleared.
        assert_eq!(
            (t.hp_current, t.hp_max, t.hp_temp, t.health_state),
            (
                Some(3),
                Some(12),
                Some(0),
                pb::HealthState::NearDeath as i32
            )
        );
        assert_eq!(stored(&c, "t-alice"), t);
        assert_eq!((events[0].seq, events[0].scene_id.as_str()), (1, "s1"));
        assert_eq!(events[0].client_intent_id, "ci-1");
        // The GM sets any token, even a hidden one, up to the maximum.
        let events = run(&mut c, "gm", set_hp("t-hidden", 12, 999)).unwrap();
        let t = token_of(&events[0]);
        assert_eq!(
            (t.hp_current, t.hp_temp, t.health_state),
            (Some(12), Some(999), pb::HealthState::Healthy as i32)
        );
        let events = run(&mut c, "gm", set_hp("t-goblin", 0, 0)).unwrap();
        assert_eq!(
            token_of(&events[0]).health_state,
            pb::HealthState::Down as i32
        );
        assert_eq!(c.creatures, sheets, "Creature.hp_* is not changed");
        assert_eq!(c.groups.len(), 3);
        assert_eq!(c.groups[0].changed_token_ids, ["t-alice"]);
        assert!(c.groups[0].changed_creature_ids.is_empty());
    }

    #[test]
    fn set_hit_points_rejections_change_nothing() {
        let mut c = campaign();
        c.tokens.push(token("t-prop", "", &[], false, 175.0));
        let prop = c.tokens.last_mut().expect("prop");
        (prop.hp_current, prop.hp_max, prop.hp_temp) = (None, None, None);
        // A player: someone else's, a hidden one, a missing one.
        for id in ["t-goblin", "t-hidden", "t-nobody"] {
            refuse(&mut c, "alice", set_hp(id, 1, 0), "not_permitted");
        }
        refuse(&mut c, "bob", set_hp("t-alice", 1, 0), "not_permitted");
        refuse(&mut c, "spec", set_hp("t-alice", 1, 0), "not_permitted");
        refuse(&mut c, "gm", set_hp("t-nobody", 1, 0), "unknown_token");
        refuse(&mut c, "gm", set_hp("t-prop", 1, 0), "no_hit_points");
        refuse(&mut c, "gm", set_hp("t-alice", -1, 0), "bad_hit_points");
        refuse(&mut c, "gm", set_hp("t-alice", 13, 0), "bad_hit_points");
        refuse(&mut c, "gm", set_hp("t-alice", 5, -1), "bad_hit_points");
        refuse(&mut c, "gm", set_hp("t-alice", 5, 1000), "bad_hit_points");
        // A controller of a token that is hidden gets not_permitted too.
        c.tokens[0].hidden = true;
        refuse(&mut c, "alice", set_hp("t-alice", 1, 0), "not_permitted");
    }

    // ---------------------------------------------------------- set_conditions

    #[test]
    fn conditions_are_added_removed_and_their_timers_go() {
        let mut c = campaign();
        c.tokens[1].conditions = vec!["prone".into(), "blessed".into()];
        c.tokens[1].condition_timers = vec![
            pb::ConditionTimer {
                effect_id: "blessed".into(),
                ends_round: 4,
                ..Default::default()
            },
            pb::ConditionTimer {
                effect_id: "prone".into(),
                ends_round: 2,
                ..Default::default()
            },
        ];
        let events = run(
            &mut c,
            "gm",
            set_cond(
                "t-goblin",
                &["poisoned", "prone", "poisoned"],
                &["blessed", "absent"],
            ),
        )
        .unwrap();
        assert_eq!(events.len(), 1);
        assert!(events[0].warnings.is_empty());
        let t = token_of(&events[0]);
        assert_eq!(t.conditions, ["prone", "poisoned"]);
        assert_eq!(t.condition_timers.len(), 1);
        assert_eq!(t.condition_timers[0].effect_id, "prone");
        assert_eq!(stored(&c, "t-goblin"), t);
        // Nothing to change still answers with the token.
        let events = run(&mut c, "gm", set_cond("t-goblin", &["prone"], &["absent"])).unwrap();
        assert_eq!(token_of(&events[0]).conditions, ["prone", "poisoned"]);
        assert!(c.groups.last().unwrap().changed_token_ids.is_empty());
    }

    #[test]
    fn an_immune_condition_is_added_with_a_warning() {
        let mut c = campaign();
        c.creatures[1].condition_immunities = vec!["poisoned".into()];
        let events = run(
            &mut c,
            "gm",
            set_cond("t-goblin", &["poisoned", "prone"], &[]),
        )
        .unwrap();
        assert_eq!(events[0].warnings.len(), 1);
        assert_eq!(events[0].warnings[0].code, "condition_immune");
        assert_eq!(stored(&c, "t-goblin").conditions, ["poisoned", "prone"]);
    }

    #[test]
    fn set_conditions_rejections_change_nothing() {
        let mut c = campaign();
        refuse(
            &mut c,
            "alice",
            set_cond("t-alice", &["prone"], &[]),
            "not_permitted",
        );
        refuse(
            &mut c,
            "alice",
            set_cond("t-nobody", &["prone"], &[]),
            "not_permitted",
        );
        refuse(
            &mut c,
            "gm",
            set_cond("t-nobody", &["prone"], &[]),
            "unknown_token",
        );
        for bad in ["", "Prone", "has space", "dash-ed", &"a".repeat(41)] {
            refuse(
                &mut c,
                "gm",
                set_cond("t-goblin", &[bad], &[]),
                "bad_condition_id",
            );
            refuse(
                &mut c,
                "gm",
                set_cond("t-goblin", &[], &[bad]),
                "bad_condition_id",
            );
        }
        refuse(
            &mut c,
            "gm",
            set_cond("t-goblin", &["prone"], &["prone"]),
            "conflicting_conditions",
        );
        let many: Vec<String> = (0..33).map(|n| format!("c{n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        refuse(
            &mut c,
            "gm",
            set_cond("t-goblin", &many, &[]),
            "too_many_conditions",
        );
        // Exactly 32 is fine.
        run(&mut c, "gm", set_cond("t-goblin", &many[..32], &[])).unwrap();
        assert_eq!(stored(&c, "t-goblin").conditions.len(), 32);
        refuse(
            &mut c,
            "gm",
            set_cond("t-goblin", &["one_more"], &[]),
            "too_many_conditions",
        );
    }

    // ------------------------------------------------------------ create_token

    #[test]
    fn create_token_copies_hit_points_and_mints_the_id() {
        let mut c = campaign();
        c.creatures[1].hp_current = 6;
        c.creatures[1].hp_temp = 2;
        c.creatures[1].size = pb::CreatureSize::Large as i32;
        let events = run(
            &mut c,
            "gm",
            create(|t| {
                t.creature_id = "c-goblin".into();
                t.hidden = true;
            }),
        )
        .unwrap();
        assert_eq!(events.len(), 1, "no controllers, no creature event");
        let t = token_of(&events[0]);
        assert_eq!(t.token_id, SequentialIds::new().next_id(1_000));
        assert_eq!(
            (t.scene_id.as_str(), t.level_id.as_str(), t.name.as_str()),
            ("s1", "l1", "c-goblin")
        );
        assert_eq!(t.position, Some(p(35.0, 35.0)));
        assert_eq!(t.size, pb::CreatureSize::Large as i32);
        assert_eq!(
            (t.hp_current, t.hp_max, t.hp_temp, t.health_state),
            (Some(6), Some(12), Some(2), pb::HealthState::Bloodied as i32)
        );
        assert!(t.hidden && t.conditions.is_empty() && t.condition_timers.is_empty());
        assert_eq!(c.tokens.last(), Some(t));
        assert_eq!(
            c.groups.last().unwrap().changed_token_ids,
            std::slice::from_ref(&t.token_id)
        );
        assert_eq!(events[0].scene_id, "s1");
    }

    #[test]
    fn create_token_with_controllers_also_sends_the_sheet() {
        let mut c = campaign();
        let events = run(
            &mut c,
            "gm",
            create(|t| {
                t.creature_id = "c-bob".into();
                t.name = "Bob the Bold".into();
                t.size = pb::CreatureSize::Small as i32;
                t.controller_user_ids = vec!["bob".into(), "bob".into()];
            }),
        )
        .unwrap();
        assert_eq!(events.len(), 2);
        let t = token_of(&events[0]);
        assert_eq!(t.name, "Bob the Bold");
        assert_eq!(t.size, pb::CreatureSize::Small as i32);
        assert_eq!(t.controller_user_ids, ["bob"]);
        match events[1].kind.as_ref() {
            Some(event::Kind::CreatureUpserted(u)) => {
                assert_eq!(u.creature.as_ref().unwrap().creature_id, "c-bob");
            }
            other => panic!("expected CreatureUpserted, got {other:?}"),
        }
        assert!(c.event_for(&events[1], &viewer(&c, "bob")).is_some());
        assert!(c.event_for(&events[1], &viewer(&c, "alice")).is_none());
    }

    #[test]
    fn create_token_prop_has_no_creature_and_no_hit_points() {
        let mut c = campaign();
        let events = run(&mut c, "gm", create(|t| t.level_id = String::new())).unwrap();
        let t = token_of(&events[0]);
        assert_eq!((t.name.as_str(), t.creature_id.as_str()), ("Token", ""));
        assert_eq!(t.size, pb::CreatureSize::Medium as i32);
        assert_eq!((t.hp_current, t.hp_max, t.hp_temp), (None, None, None));
        // Controllers on a prop: no creature to send.
        let events = run(
            &mut c,
            "gm",
            create(|t| t.controller_user_ids = vec!["alice".into()]),
        )
        .unwrap();
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn create_token_rejections_change_nothing() {
        let mut c = campaign();
        refuse(&mut c, "alice", create(|_| {}), "not_permitted");
        refuse(
            &mut c,
            "gm",
            create(|t| t.scene_id = "nope".into()),
            "unknown_scene",
        );
        refuse(
            &mut c,
            "gm",
            create(|t| t.level_id = "nope".into()),
            "unknown_level",
        );
        refuse(
            &mut c,
            "gm",
            create(|t| t.creature_id = "nope".into()),
            "unknown_creature",
        );
        refuse(
            &mut c,
            "gm",
            create(|t| t.position = None),
            "bad_coordinate",
        );
        for bad in [f32::NAN, f32::INFINITY, 1_000_001.0, -1_000_001.0] {
            refuse(
                &mut c,
                "gm",
                create(|t| t.position = Some(p(bad, 0.0))),
                "bad_coordinate",
            );
            refuse(
                &mut c,
                "gm",
                create(|t| t.position = Some(p(0.0, bad))),
                "bad_coordinate",
            );
        }
        refuse(
            &mut c,
            "gm",
            create(|t| t.name = "x".repeat(121)),
            "name_too_long",
        );
        refuse(
            &mut c,
            "gm",
            create(|t| t.controller_user_ids = vec!["ghost".into()]),
            "unknown_user",
        );
        refuse(
            &mut c,
            "gm",
            create(|t| t.controller_user_ids = vec!["spec".into()]),
            "invalid_controller",
        );
        // Edges that are accepted.
        run(&mut c, "gm", create(|t| t.name = "x".repeat(120))).unwrap();
        run(
            &mut c,
            "gm",
            create(|t| t.position = Some(p(1_000_000.0, -1_000_000.0))),
        )
        .unwrap();
        // 500 tokens is the limit.
        while c.tokens.len() < 500 {
            run(&mut c, "gm", create(|_| {})).unwrap();
        }
        refuse(&mut c, "gm", create(|_| {}), "too_many_tokens");
        assert_eq!(c.tokens.len(), 500);
    }

    // ------------------------------------------------------------ remove_token

    #[test]
    fn remove_token_keeps_the_creature_and_who_could_see_it() {
        let mut c = campaign();
        let creatures = c.creatures.clone();
        let events = run(&mut c, "gm", remove("t-goblin")).unwrap();
        assert_eq!(events.len(), 1);
        assert!(matches!(
            &events[0].kind,
            Some(event::Kind::TokenRemoved(r)) if r.token_id == "t-goblin"
        ));
        assert_eq!(events[0].scene_id, "s1");
        assert!(c.tokens.iter().all(|t| t.token_id != "t-goblin"));
        assert_eq!(c.creatures, creatures);
        // It was visible: everyone gets the removal, the log keeps it.
        for who in ["gm", "alice", "bob", "spec"] {
            assert!(c.event_for(&events[0], &viewer(&c, who)).is_some(), "{who}");
        }
        assert_eq!(c.log[0], events[0]);
        assert_eq!(c.groups[0].changed_token_ids, ["t-goblin"]);
        // A hidden token: the GM only.
        let events = run(&mut c, "gm", remove("t-hidden")).unwrap();
        assert!(c.event_for(&events[0], &viewer(&c, "gm")).is_some());
        for who in ["alice", "bob", "spec"] {
            assert!(c.event_for(&events[0], &viewer(&c, who)).is_none(), "{who}");
        }
        assert!(c.removed_token_hidden["t-hidden"]);
        assert!(!c.removed_token_hidden["t-goblin"]);
    }

    #[test]
    fn remove_token_rejections_change_nothing() {
        let mut c = campaign();
        c.encounters.push(Encounter {
            encounter_id: "enc".into(),
            scene_id: "s1".into(),
            combatants: vec![Combatant {
                token_id: "t-alice".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        refuse(&mut c, "alice", remove("t-alice"), "not_permitted");
        refuse(&mut c, "alice", remove("t-nobody"), "not_permitted");
        refuse(&mut c, "gm", remove("t-nobody"), "unknown_token");
        refuse(&mut c, "gm", remove("t-alice"), "in_encounter");
        run(&mut c, "gm", remove("t-goblin")).unwrap();
    }

    // ------------------------------------------------- load and visibility

    #[test]
    fn loading_recomputes_health_state_from_the_numbers() {
        let mut snap = campaign().snapshot_for(&viewer(&campaign(), "gm"));
        for t in &mut snap.tokens {
            t.health_state = pb::HealthState::Down as i32;
        }
        snap.tokens[0].hp_current = Some(12);
        snap.tokens[1].hp_current = Some(6);
        snap.tokens[2].hp_current = Some(3);
        let mut prop = token("t-prop", "", &[], false, 1.0);
        (prop.hp_current, prop.hp_max, prop.hp_temp) = (None, None, None);
        prop.health_state = pb::HealthState::Down as i32;
        snap.tokens.push(prop);
        snap.tokens.push(Token {
            hp_current: None,
            hp_max: Some(8),
            ..token("t-fresh", "", &[], false, 1.0)
        });
        let c = Campaign::from_snapshot(snap);
        let states: Vec<i32> = c.tokens.iter().map(|t| t.health_state).collect();
        assert_eq!(
            states,
            [
                pb::HealthState::Healthy as i32,
                pb::HealthState::Bloodied as i32,
                pb::HealthState::NearDeath as i32,
                pb::HealthState::Down as i32, // no hp_max: left as stored
                pb::HealthState::Healthy as i32, // no hp_current: full
            ]
        );
    }

    #[test]
    fn a_player_never_receives_a_monsters_hit_points() {
        let mut c = campaign();
        c.creatures[0].abilities = vec![pb::Ability {
            ability_id: "sword".into(),
            name: "sword".into(),
            targeting: Some(pb::Targeting {
                shape: pb::TargetShape::Creatures as i32,
                ..Default::default()
            }),
            steps: vec![pb::EffectStep {
                step: Some(pb::effect_step::Step::Attack(pb::AttackStep {
                    to_hit_bonus: 5,
                    damage: vec![pb::DamagePart {
                        dice: "1d8+3".into(),
                        r#type: pb::DamageType::Slashing as i32,
                    }],
                })),
            }],
            ..Default::default()
        }];
        let mut events = Vec::new();
        events.extend(
            run_with(
                &mut c,
                "alice",
                {
                    intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
                        source_token_id: "t-alice".into(),
                        ability_id: "sword".into(),
                        target_token_ids: vec!["t-goblin".into()],
                        ..Default::default()
                    }))
                },
                &mut Scripted::new(&[14, 3]),
            )
            .unwrap(),
        );
        events.extend(run(&mut c, "gm", set_hp("t-goblin", 5, 3)).unwrap());
        events.extend(run(&mut c, "gm", set_cond("t-goblin", &["prone"], &[])).unwrap());
        let made = run(&mut c, "gm", create(|t| t.creature_id = "c-goblin".into())).unwrap();
        let new_id = token_of(&made[0]).token_id.clone();
        events.extend(made);
        let mut seen = 0;
        for who in ["alice", "bob", "spec"] {
            let v = viewer(&c, who);
            let snap = c.snapshot_for(&v);
            for t in snap.tokens.iter().filter(|t| t.creature_id == "c-goblin") {
                assert_eq!(
                    (t.hp_current, t.hp_max, t.hp_temp),
                    (None, None, None),
                    "{who} snapshot"
                );
                assert_ne!(t.health_state, pb::HealthState::Unspecified as i32);
            }
            assert!(snap.tokens.iter().any(|t| t.token_id == new_id));
            for e in events.iter().filter_map(|e| c.event_for(e, &v)) {
                if let Some(event::Kind::TokenUpserted(u)) = &e.kind {
                    let t = u.token.as_ref().unwrap();
                    if t.creature_id == "c-goblin" {
                        seen += 1;
                        assert_eq!((t.hp_current, t.hp_max, t.hp_temp), (None, None, None));
                        assert_ne!(t.health_state, pb::HealthState::Unspecified as i32);
                    }
                }
            }
        }
        assert_eq!(seen, 3 * 4, "every viewer got the four goblin token events");
        // The GM got the numbers.
        let gm = viewer(&c, "gm");
        let e = c.event_for(&events[1], &gm).unwrap();
        assert!(token_of(&e).hp_current.is_some());
    }
}

// ------------------------------------------------------------- undo (#101)

mod undoing {
    use super::*;
    use tt_contracts::v1 as pb;

    fn attack_ability(id: &str, resource: &str) -> pb::Ability {
        pb::Ability {
            ability_id: id.into(),
            name: id.into(),
            resource_key: resource.into(),
            resource_amount: if resource.is_empty() { 0 } else { 1 },
            targeting: Some(pb::Targeting {
                shape: pb::TargetShape::Creatures as i32,
                ..Default::default()
            }),
            steps: vec![pb::EffectStep {
                step: Some(pb::effect_step::Step::Attack(pb::AttackStep {
                    to_hit_bonus: 5,
                    damage: vec![pb::DamagePart {
                        dice: "1d8+3".into(),
                        r#type: pb::DamageType::Slashing as i32,
                    }],
                })),
            }],
            ..Default::default()
        }
    }

    /// Choking Ash: a Constitution save DC 100 (always fails), poison damage,
    /// then `blinded` for one round.
    fn ash() -> pb::Ability {
        pb::Ability {
            ability_id: "ash".into(),
            name: "ash".into(),
            targeting: Some(pb::Targeting {
                shape: pb::TargetShape::Creatures as i32,
                ..Default::default()
            }),
            steps: vec![
                pb::EffectStep {
                    step: Some(pb::effect_step::Step::Save(pb::SaveStep {
                        ability: pb::AbilityScore::Constitution as i32,
                        dc: 100,
                        damage: vec![pb::DamagePart {
                            dice: "2d4".into(),
                            r#type: pb::DamageType::Poison as i32,
                        }],
                        half_on_success: true,
                    })),
                },
                pb::EffectStep {
                    step: Some(pb::effect_step::Step::ApplyEffect(pb::ApplyEffectStep {
                        effect_id: "blinded".into(),
                        duration: Some(pb::Duration {
                            unit: pb::DurationUnit::Rounds as i32,
                            amount: 1,
                            concentration: false,
                        }),
                        only_on_failure: true,
                    })),
                },
            ],
            ..Default::default()
        }
    }

    /// Alice's creature: `bolt` (spends a spell slot of 3) and `sword`.
    /// The goblin's creature: `ash`. An encounter runs on scene s1.
    fn world() -> Campaign {
        let mut c = campaign();
        let alice = c.creatures.iter_mut().find(|x| x.creature_id == "c-alice");
        let alice = alice.expect("c-alice");
        alice.abilities = vec![
            attack_ability("bolt", "spell_slot_1"),
            attack_ability("sword", ""),
        ];
        alice.resources = vec![pb::Resource {
            key: "spell_slot_1".into(),
            label: "1st".into(),
            current: 3,
            max: 3,
        }];
        let goblin = c.creatures.iter_mut().find(|x| x.creature_id == "c-goblin");
        goblin.expect("c-goblin").abilities = vec![ash()];
        c.encounters.push(Encounter {
            encounter_id: "enc-1".into(),
            scene_id: "s1".into(),
            round: 1,
            combatants: vec![Combatant {
                token_id: "t-alice".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        live(&mut c);
        c
    }

    fn use_ab(source: &str, ability: &str, target: &str) -> Intent {
        intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
            source_token_id: source.into(),
            ability_id: ability.into(),
            target_token_ids: vec![target.into()],
            ..Default::default()
        }))
    }

    fn undo(seq: u64) -> Intent {
        Intent {
            client_intent_id: "undo-1".into(),
            kind: Some(intent::Kind::Undo(pb::UndoIntent { event_seq: seq })),
        }
    }

    fn set_hp(token_id: &str, cur: i32, temp: i32) -> Intent {
        intent_of(intent::Kind::SetHitPoints(pb::SetHitPointsIntent {
            token_id: token_id.into(),
            hp_current: cur,
            hp_temp: temp,
        }))
    }

    fn set_cond(token_id: &str, add: &[&str], remove: &[&str]) -> Intent {
        let own = |v: &[&str]| v.iter().map(|s| s.to_string()).collect();
        intent_of(intent::Kind::SetConditions(pb::SetConditionsIntent {
            token_id: token_id.into(),
            add: own(add),
            remove: own(remove),
        }))
    }

    fn remove(token_id: &str) -> Intent {
        intent_of(intent::Kind::RemoveToken(pb::RemoveTokenIntent {
            token_id: token_id.into(),
        }))
    }

    fn create(creature_id: &str) -> Intent {
        intent_of(intent::Kind::CreateToken(pb::CreateTokenIntent {
            scene_id: "s1".into(),
            creature_id: creature_id.into(),
            position: Some(p(35.0, 35.0)),
            ..Default::default()
        }))
    }

    fn stored<'a>(c: &'a Campaign, id: &str) -> &'a Token {
        c.tokens.iter().find(|t| t.token_id == id).expect("token")
    }

    fn sheet<'a>(c: &'a Campaign, id: &str) -> &'a Creature {
        c.creatures
            .iter()
            .find(|t| t.creature_id == id)
            .expect("creature")
    }

    fn kinds(events: &[Event]) -> Vec<&event::Kind> {
        events
            .iter()
            .map(|e| e.kind.as_ref().expect("kind"))
            .collect()
    }

    fn refuse(c: &mut Campaign, actor: &str, i: Intent, expect: &str) -> Rejection {
        let before = state_of(c);
        let groups = c.groups.clone();
        let r = run(c, actor, i).expect_err("expected a rejection");
        assert_eq!(r.code, expect, "{}", r.message);
        assert_eq!(state_of(c), before, "{expect}: state changed");
        assert_eq!(c.groups, groups, "{expect}: a group changed");
        r
    }

    fn undone_seqs(events: &[Event]) -> Vec<u64> {
        events
            .iter()
            .filter_map(|e| match e.kind.as_ref() {
                Some(event::Kind::EventUndone(u)) => Some(u.undone_seq),
                _ => None,
            })
            .collect()
    }

    fn sword_hit(c: &mut Campaign, target: &str) -> Vec<Event> {
        run_with(
            c,
            "alice",
            use_ab("t-alice", "sword", target),
            &mut Scripted::new(&[14, 5]),
        )
        .unwrap()
    }

    #[test]
    fn undo_an_attack_restores_hit_points_health_state_and_the_spell_slot() {
        let mut c = world();
        let (goblin0, alice0) = (
            stored(&c, "t-goblin").clone(),
            stored(&c, "t-alice").clone(),
        );
        let sheet0 = sheet(&c, "c-alice").clone();
        // d20 15 + 5 beats AC 15; 1d8 shows 6, +3 = 9 damage.
        let used = run_with(
            &mut c,
            "alice",
            use_ab("t-alice", "bolt", "t-goblin"),
            &mut Scripted::new(&[14, 5]),
        )
        .unwrap();
        assert_eq!(used.len(), 3, "resolution, goblin token, alice token");
        assert_ne!(stored(&c, "t-goblin").hp_current, goblin0.hp_current);
        assert_ne!(stored(&c, "t-goblin").health_state, goblin0.health_state);
        assert_eq!(stored(&c, "t-alice").resources[0].current, 2);
        assert_eq!(sheet(&c, "c-alice"), &sheet0, "the sheet is the template");

        let undone = run(&mut c, "gm", undo(used[0].seq)).unwrap();
        assert_eq!(stored(&c, "t-goblin"), &goblin0);
        assert_eq!(stored(&c, "t-alice"), &alice0);
        assert_eq!(sheet(&c, "c-alice"), &sheet0);
        assert_eq!(
            undone.iter().map(|e| e.seq).collect::<Vec<_>>(),
            [4, 5, 6, 7, 8]
        );
        assert!(undone.iter().all(|e| e.client_intent_id == "undo-1"));
        match kinds(&undone)[..] {
            [event::Kind::TokenUpserted(s), event::Kind::TokenUpserted(t), event::Kind::EventUndone(a), event::Kind::EventUndone(b), event::Kind::EventUndone(d)] =>
            {
                assert_eq!(t.token.as_ref(), Some(&goblin0));
                assert_eq!(s.token.as_ref(), Some(&alice0));
                assert_eq!((a.undone_seq, b.undone_seq, d.undone_seq), (1, 2, 3));
            }
            ref other => panic!("unexpected undo group: {other:?}"),
        }
        // The players see the restored health_state and no hit points.
        let e = c.event_for(&undone[1], &viewer(&c, "bob")).expect("token");
        match e.kind {
            Some(event::Kind::TokenUpserted(u)) => {
                let t = u.token.expect("token");
                assert_eq!(t.health_state, goblin0.health_state);
                assert_eq!((t.hp_current, t.hp_max, t.hp_temp), (None, None, None));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn undo_choking_ash_removes_the_condition_and_its_timer() {
        let mut c = world();
        let alice0 = stored(&c, "t-alice").clone();
        let used = run_with(
            &mut c,
            "gm",
            use_ab("t-goblin", "ash", "t-alice"),
            &mut Scripted::new(&[0, 1]),
        )
        .unwrap();
        let hit = stored(&c, "t-alice");
        assert_eq!(hit.conditions, ["blinded"]);
        assert_eq!(hit.condition_timers.len(), 1);
        run(&mut c, "gm", undo(used[0].seq)).unwrap();
        let back = stored(&c, "t-alice");
        assert!(back.conditions.is_empty() && back.condition_timers.is_empty());
        assert_eq!(back, &alice0);
    }

    #[test]
    fn undo_set_hit_points_set_conditions_and_move() {
        let mut c = world();
        let before = c.tokens.clone();
        let hp = run(&mut c, "gm", set_hp("t-goblin", 2, 0)).unwrap();
        run(&mut c, "gm", undo(hp[0].seq)).unwrap();
        assert_eq!(c.tokens, before);

        let cond = run(&mut c, "gm", set_cond("t-alice", &["prone"], &[])).unwrap();
        assert_eq!(stored(&c, "t-alice").conditions, ["prone"]);
        run(&mut c, "gm", undo(cond[0].seq)).unwrap();
        assert_eq!(c.tokens, before);

        let start = token_pos(&c, "t-goblin").unwrap();
        let path = vec![p(1.0, 1.0), p(3.0, 3.0)];
        let moved = run(&mut c, "gm", mv("t-goblin", path)).unwrap();
        assert_eq!(token_pos(&c, "t-goblin"), Some(p(3.0, 3.0)));
        let undone = run(&mut c, "gm", undo(moved[0].seq)).unwrap();
        assert_eq!(token_pos(&c, "t-goblin"), Some(start));
        match kinds(&undone)[..] {
            [event::Kind::TokenMoved(m), event::Kind::EventUndone(_)] => {
                assert_eq!(m.token_id, "t-goblin");
                assert_eq!(m.path, [start]);
                assert_eq!(m.level_id, "l1");
            }
            ref other => panic!("unexpected undo group: {other:?}"),
        }
        assert_eq!(c.tokens, before);
    }

    #[test]
    fn undo_a_create_and_a_remove() {
        let mut c = world();
        let made = run(&mut c, "gm", create("c-goblin")).unwrap();
        let new_id = match kinds(&made)[0] {
            event::Kind::TokenUpserted(u) => u.token.as_ref().unwrap().token_id.clone(),
            other => panic!("{other:?}"),
        };
        let undone = run(&mut c, "gm", undo(made[0].seq)).unwrap();
        assert!(c.tokens.iter().all(|t| t.token_id != new_id));
        match kinds(&undone)[..] {
            [event::Kind::TokenRemoved(r), event::Kind::EventUndone(_)] => {
                assert_eq!(r.token_id, new_id)
            }
            ref other => panic!("unexpected undo group: {other:?}"),
        }

        // A removed token comes back whole, with its sheet when controlled.
        let alice0 = stored(&c, "t-alice").clone();
        let goblin0 = stored(&c, "t-goblin").clone();
        let gone = run(&mut c, "gm", remove("t-goblin")).unwrap();
        assert!(c.removed_token_hidden.contains_key("t-goblin"));
        let back = run(&mut c, "gm", undo(gone[0].seq)).unwrap();
        assert_eq!(stored(&c, "t-goblin"), &goblin0);
        assert_eq!(stored(&c, "t-goblin").hp_current, Some(10));
        assert!(!c.removed_token_hidden.contains_key("t-goblin"));
        assert_eq!(back.len(), 2, "no sheet event: nobody controls the goblin");

        // t-alice is in the world's encounter: take her out first.
        c.encounters.clear();
        let gone = run(&mut c, "gm", remove("t-alice")).unwrap();
        let back = run(&mut c, "gm", undo(gone[0].seq)).unwrap();
        assert_eq!(stored(&c, "t-alice"), &alice0);
        match kinds(&back)[..] {
            [event::Kind::TokenUpserted(t), event::Kind::CreatureUpserted(s), event::Kind::EventUndone(_)] =>
            {
                assert_eq!(t.token.as_ref(), Some(&alice0));
                assert_eq!(s.creature.as_ref().unwrap().creature_id, "c-alice");
            }
            ref other => panic!("unexpected undo group: {other:?}"),
        }
    }

    #[test]
    fn every_refusal_code_in_order_and_nothing_changes() {
        let mut c = world();
        let hp = run(&mut c, "gm", set_hp("t-goblin", 5, 0)).unwrap();
        let said = run(&mut c, "alice", chat("hi")).unwrap();
        let d20 = roll("d20", RollMode::Normal, RollVisibility::Public, "");
        let rolled = run(&mut c, "gm", d20).unwrap();
        let ctl = run(&mut c, "gm", set_ctl("t-hidden", &["bob"])).unwrap();
        let bg = run(&mut c, "gm", set_bg("s1", "l1", "")).unwrap();
        let hp2 = run(&mut c, "gm", set_hp("t-goblin", 4, 0)).unwrap();

        for who in ["alice", "spec", "stranger"] {
            refuse(&mut c, who, undo(hp[0].seq), "not_permitted");
        }
        // The permission check comes first, even for a seq that is unknown.
        refuse(&mut c, "alice", undo(9999), "not_permitted");
        refuse(&mut c, "gm", undo(9999), "unknown_event");
        refuse(&mut c, "gm", undo(0), "unknown_event");
        for e in [&said, &rolled, &ctl, &bg] {
            refuse(&mut c, "gm", undo(e[0].seq), "not_undoable");
        }
        // Set controllers sent two events: the second is not a first event.
        assert_eq!(ctl.len(), 2);
        refuse(&mut c, "gm", undo(ctl[1].seq), "not_first_event");
        let r = refuse(&mut c, "gm", undo(hp[0].seq), "undo_blocked");
        assert!(r.message.contains(&hp2[0].seq.to_string()), "{}", r.message);
        // Undo the later change, then the earlier one, then neither again.
        let u2 = run(&mut c, "gm", undo(hp2[0].seq)).unwrap();
        refuse(&mut c, "gm", undo(hp2[0].seq), "already_undone");
        // An undo group cannot be undone, and an event inside it is not first.
        refuse(&mut c, "gm", undo(u2[0].seq), "not_undoable");
        refuse(&mut c, "gm", undo(u2[1].seq), "not_first_event");
        run(&mut c, "gm", undo(hp[0].seq)).unwrap();
        refuse(&mut c, "gm", undo(hp[0].seq), "already_undone");
    }

    #[test]
    fn events_before_the_seed_seq_are_unknown() {
        let mut c = world();
        c.seq = 40;
        let hp = run(&mut c, "gm", set_hp("t-goblin", 5, 0)).unwrap();
        assert_eq!(hp[0].seq, 41);
        refuse(&mut c, "gm", undo(40), "unknown_event");
        refuse(&mut c, "gm", undo(1), "unknown_event");
        run(&mut c, "gm", undo(41)).unwrap();
    }

    #[test]
    fn a_later_attack_blocks_the_earlier_undo_until_it_is_undone() {
        let mut c = world();
        let goblin0 = stored(&c, "t-goblin").clone();
        let first = sword_hit(&mut c, "t-goblin");
        let second = sword_hit(&mut c, "t-goblin");
        let r = refuse(&mut c, "gm", undo(first[0].seq), "undo_blocked");
        assert!(r.message.contains(&second[0].seq.to_string()));
        run(&mut c, "gm", undo(second[0].seq)).unwrap();
        run(&mut c, "gm", undo(first[0].seq)).unwrap();
        assert_eq!(stored(&c, "t-goblin"), &goblin0);
    }

    #[test]
    fn naming_the_attacks_token_event_is_not_first_event() {
        let mut c = world();
        let used = sword_hit(&mut c, "t-goblin");
        assert!(matches!(used[1].kind, Some(event::Kind::TokenUpserted(_))));
        let r = refuse(&mut c, "gm", undo(used[1].seq), "not_first_event");
        assert!(r.message.contains(&used[0].seq.to_string()));
    }

    #[test]
    fn a_token_shared_by_two_groups_blocks_too() {
        let mut c = world();
        // Both attacks spend t-alice's slot but hit different tokens.
        let mut bolt = |target: &str| {
            run_with(
                &mut c,
                "alice",
                use_ab("t-alice", "bolt", target),
                &mut Scripted::new(&[14, 5]),
            )
            .unwrap()
        };
        let first = bolt("t-goblin");
        bolt("t-alice");
        refuse(&mut c, "gm", undo(first[0].seq), "undo_blocked");
    }

    #[test]
    fn the_log_keeps_the_originals_and_the_undo_group() {
        let mut c = world();
        let hp = run(&mut c, "gm", set_hp("t-goblin", 5, 0)).unwrap();
        let undone = run(&mut c, "gm", undo(hp[0].seq)).unwrap();
        let all: Vec<Event> = hp.iter().chain(undone.iter()).cloned().collect();
        assert_eq!(c.log, all);
        let seqs: Vec<u64> = c.log.iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [1, 2, 3]);
        assert_eq!(undone_seqs(&undone), [1]);
        // The undo group changed the token, so it is a group of its own.
        let g = c.groups.last().unwrap();
        assert_eq!((g.first_seq, g.last_seq), (2, 3));
        assert_eq!(g.changed_token_ids, ["t-goblin"]);
        assert!(c.groups[0].undone);
        assert!(!g.undone);
    }

    #[test]
    fn who_gets_the_event_undone() {
        let mut c = world();
        let (alice, bob, gm) = (viewer(&c, "alice"), viewer(&c, "bob"), viewer(&c, "gm"));
        // A public attack on the visible goblin: players see the undo.
        let used = sword_hit(&mut c, "t-goblin");
        let undone = run(&mut c, "gm", undo(used[0].seq)).unwrap();
        let marks: Vec<&Event> = undone
            .iter()
            .filter(|e| matches!(e.kind, Some(event::Kind::EventUndone(_))))
            .collect();
        assert_eq!(marks.len(), 2);
        for v in [&alice, &bob, &gm, &viewer(&c, "spec")] {
            assert!(marks.iter().all(|e| c.event_for(e, v).is_some()));
        }

        // A change to the hidden token: only the GM.
        let hp = run(&mut c, "gm", set_hp("t-hidden", 3, 0)).unwrap();
        let undone = run(&mut c, "gm", undo(hp[0].seq)).unwrap();
        for e in &undone {
            assert!(c.event_for(e, &gm).is_some());
            assert!(c.event_for(e, &alice).is_none(), "{:?}", e.kind);
        }

        // Removing a visible token and undoing it: players got the removal,
        // so they get the undo; for the hidden token they get neither.
        let gone = run(&mut c, "gm", remove("t-goblin")).unwrap();
        let back = run(&mut c, "gm", undo(gone[0].seq)).unwrap();
        assert!(back.iter().all(|e| c.event_for(e, &bob).is_some()));
        let gone = run(&mut c, "gm", remove("t-hidden")).unwrap();
        let back = run(&mut c, "gm", undo(gone[0].seq)).unwrap();
        assert!(back.iter().all(|e| c.event_for(e, &bob).is_none()));
        assert!(back.iter().all(|e| c.event_for(e, &gm).is_some()));

        // A create undone: the new token's removal and the undo reach players.
        let made = run(&mut c, "gm", create("")).unwrap();
        let back = run(&mut c, "gm", undo(made[0].seq)).unwrap();
        assert!(back.iter().all(|e| c.event_for(e, &bob).is_some()));
    }

    #[test]
    fn the_before_state_is_kept_whole_for_undoable_groups_only() {
        let mut c = world();
        let goblin0 = stored(&c, "t-goblin").clone();
        run(&mut c, "gm", remove("t-goblin")).unwrap();
        let g = c.groups.last().unwrap();
        assert_eq!(g.before_tokens, [goblin0]);
        assert_eq!(g.kind, crate::campaign::GroupKind::Edit);
        run(&mut c, "alice", chat("x")).unwrap();
        let g = c.groups.last().unwrap();
        assert!(g.before_tokens.is_empty() && g.before_creatures.is_empty());
    }
}

// ------------------------------------------------------- encounters (#102)

mod encountering {
    use super::*;
    use tt_contracts::v1 as pb;

    fn start(scene: &str, tokens: &[&str]) -> Intent {
        intent_of(intent::Kind::StartEncounter(pb::StartEncounterIntent {
            scene_id: scene.into(),
            token_ids: tokens.iter().map(|s| s.to_string()).collect(),
        }))
    }

    fn end_turn(encounter: &str) -> Intent {
        intent_of(intent::Kind::EndTurn(pb::EndTurnIntent {
            encounter_id: encounter.into(),
        }))
    }

    fn set_init(encounter: &str, token: &str, initiative: i32, order: u32) -> Intent {
        intent_of(intent::Kind::SetInitiative(pb::SetInitiativeIntent {
            encounter_id: encounter.into(),
            token_id: token.into(),
            initiative,
            order,
        }))
    }

    fn end_enc(encounter: &str) -> Intent {
        intent_of(intent::Kind::EndEncounter(pb::EndEncounterIntent {
            encounter_id: encounter.into(),
        }))
    }

    fn undo(seq: u64) -> Intent {
        intent_of(intent::Kind::Undo(pb::UndoIntent { event_seq: seq }))
    }

    /// The test campaign plus t-bob (bob, creature c-bob) and a second
    /// hidden token, t-hidden2 (creature c-hidden). Initiative bonuses:
    /// c-alice +2, c-goblin 0, c-bob 0, c-hidden 0.
    fn world() -> Campaign {
        let mut c = campaign();
        c.tokens
            .push(token("t-bob", "c-bob", &["bob"], false, 245.0));
        c.tokens
            .push(token("t-hidden2", "c-hidden", &[], true, 595.0));
        for cr in &mut c.creatures {
            cr.initiative_bonus = if cr.creature_id == "c-alice" { 2 } else { 0 };
        }
        c
    }

    fn combatant(token_id: &str, order: u32) -> pb::Combatant {
        pb::Combatant {
            token_id: token_id.into(),
            initiative: 20 - order as i32,
            order,
            ..Default::default()
        }
    }

    /// `enc-1` on s1 with the given order, in round `round`, turn 0.
    fn running(c: &mut Campaign, order: &[&str], round: u32) {
        c.encounters.push(Encounter {
            encounter_id: "enc-1".into(),
            scene_id: "s1".into(),
            round,
            turn_index: 0,
            combatants: order
                .iter()
                .enumerate()
                .map(|(i, t)| combatant(t, i as u32))
                .collect(),
        });
    }

    fn timer(effect: &str, source: &str, ends_round: u32, at_end: bool) -> pb::ConditionTimer {
        pb::ConditionTimer {
            effect_id: effect.into(),
            encounter_id: "enc-1".into(),
            source_token_id: source.into(),
            ends_round,
            at_end_of_turn: at_end,
        }
    }

    fn timed(c: &mut Campaign, token_id: &str, t: pb::ConditionTimer) {
        let tok = c.tokens.iter_mut().find(|x| x.token_id == token_id);
        let tok = tok.expect("token");
        tok.conditions.push(t.effect_id.clone());
        tok.condition_timers.push(t);
    }

    fn stored<'a>(c: &'a Campaign, id: &str) -> &'a Token {
        c.tokens.iter().find(|t| t.token_id == id).expect("token")
    }

    fn encounter_of(e: &Event) -> &Encounter {
        match e.kind.as_ref() {
            Some(event::Kind::EncounterUpdated(u)) => u.encounter.as_ref().expect("encounter"),
            other => panic!("not EncounterUpdated: {other:?}"),
        }
    }

    fn order_of(e: &Encounter) -> Vec<&str> {
        e.combatants.iter().map(|c| c.token_id.as_str()).collect()
    }

    fn orders_of(e: &Encounter) -> Vec<u32> {
        e.combatants.iter().map(|c| c.order).collect()
    }

    fn upserted(e: &Event) -> &Token {
        match e.kind.as_ref() {
            Some(event::Kind::TokenUpserted(u)) => u.token.as_ref().expect("token"),
            other => panic!("not TokenUpserted: {other:?}"),
        }
    }

    fn refuse(c: &mut Campaign, actor: &str, i: Intent, rng: &mut Scripted, expect: &str) {
        let before = state_of(c);
        let encounters = c.encounters.clone();
        let r = run_with(c, actor, i, rng).expect_err("expected a rejection");
        assert_eq!(r.code, expect, "{}", r.message);
        assert_eq!(state_of(c), before, "{expect}: state changed");
        assert_eq!(c.encounters, encounters, "{expect}: encounters changed");
    }

    fn breath(spent: bool, min_roll: u32) -> pb::Ability {
        pb::Ability {
            ability_id: "breath".into(),
            name: "Fire Breath".into(),
            recharge: Some(pb::Recharge { min_roll }),
            recharge_spent: spent,
            ..Default::default()
        }
    }

    // ------------------------------------------------------------- #133

    fn set_cond(token_id: &str, add: &[&str]) -> Intent {
        intent_of(intent::Kind::SetConditions(pb::SetConditionsIntent {
            token_id: token_id.into(),
            add: add.iter().map(|s| s.to_string()).collect(),
            remove: vec![],
        }))
    }

    fn timers_of(t: &Token) -> Vec<(&str, &str, u32, bool)> {
        t.condition_timers
            .iter()
            .map(|x| {
                (
                    x.source_token_id.as_str(),
                    x.encounter_id.as_str(),
                    x.ends_round,
                    x.at_end_of_turn,
                )
            })
            .collect()
    }

    #[test]
    fn a_timer_from_a_hidden_source_is_blanked_in_events_and_snapshots_for_players() {
        let mut c = world();
        running(&mut c, &["t-hidden", "t-alice"], 1);
        timed(&mut c, "t-alice", timer("blinded", "t-hidden", 3, true));
        let events = run(&mut c, "gm", set_cond("t-alice", &["prone"])).unwrap();
        let (gm, alice) = (viewer(&c, "gm"), viewer(&c, "alice"));
        let gm_copy = c.event_for(&events[0], &gm).unwrap();
        assert_eq!(
            timers_of(upserted(&gm_copy)),
            [("t-hidden", "enc-1", 3, true)]
        );
        // Players have a copy of the encounter (t-alice is visible, #207),
        // so its id stays; the hidden source does not.
        let seen = c.event_for(&events[0], &alice).unwrap();
        assert_eq!(timers_of(upserted(&seen)), [("", "enc-1", 3, true)]);
        let snap = |c: &Campaign, v: &Viewer| {
            let s = c.snapshot_for(v);
            s.tokens
                .into_iter()
                .find(|t| t.token_id == "t-alice")
                .unwrap()
        };
        assert_eq!(timers_of(&snap(&c, &gm)), [("t-hidden", "enc-1", 3, true)]);
        assert_eq!(timers_of(&snap(&c, &alice)), [("", "enc-1", 3, true)]);
        // Bob and the spectator are no different.
        for who in ["bob", "spec"] {
            let v = viewer(&c, who);
            assert_eq!(timers_of(&snap(&c, &v)), [("", "enc-1", 3, true)], "{who}");
        }

        // Every combatant hidden: players have no copy, so no encounter id.
        let mut c = world();
        running(&mut c, &["t-hidden"], 1);
        timed(&mut c, "t-alice", timer("blinded", "t-hidden", 3, true));
        let events = run(&mut c, "gm", set_cond("t-alice", &["prone"])).unwrap();
        let seen = c.event_for(&events[0], &alice).unwrap();
        assert_eq!(timers_of(upserted(&seen)), [("", "", 3, true)]);
        assert_eq!(timers_of(&snap(&c, &alice)), [("", "", 3, true)]);
        assert_eq!(timers_of(&snap(&c, &gm)), [("t-hidden", "enc-1", 3, true)]);
    }

    #[test]
    fn a_timer_keeps_visible_ids_and_blanks_a_removed_source() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-goblin"], 1);
        timed(&mut c, "t-alice", timer("blinded", "t-goblin", 2, false));
        timed(&mut c, "t-alice", timer("dazed", "t-gone", 2, false));
        let events = run(&mut c, "gm", set_cond("t-alice", &["prone"])).unwrap();
        let seen = c.event_for(&events[0], &viewer(&c, "bob")).unwrap();
        assert_eq!(
            timers_of(upserted(&seen)),
            [("t-goblin", "enc-1", 2, false), ("", "enc-1", 2, false)]
        );
    }

    #[test]
    fn a_timer_of_a_gone_encounter_has_a_blank_encounter_id() {
        let mut c = world();
        timed(&mut c, "t-alice", timer("blinded", "t-goblin", 2, false));
        let events = run(&mut c, "gm", set_cond("t-alice", &["prone"])).unwrap();
        let seen = c.event_for(&events[0], &viewer(&c, "bob")).unwrap();
        assert_eq!(timers_of(upserted(&seen)), [("t-goblin", "", 2, false)]);
    }

    #[test]
    fn a_condition_immune_warning_on_a_token_reaches_the_gm_alone() {
        let mut c = world();
        for cr in &mut c.creatures {
            if cr.creature_id == "c-goblin" || cr.creature_id == "c-alice" {
                cr.condition_immunities = vec!["poisoned".into()];
            }
        }
        let events = run(&mut c, "gm", set_cond("t-goblin", &["poisoned"])).unwrap();
        assert_eq!(events[0].warnings[0].code, "condition_immune");
        assert_eq!(
            c.event_for(&events[0], &viewer(&c, "gm")).unwrap().warnings,
            events[0].warnings
        );
        for who in ["alice", "bob", "spec"] {
            let seen = c.event_for(&events[0], &viewer(&c, who)).unwrap();
            assert!(seen.warnings.is_empty(), "{who}");
            assert_eq!(upserted(&seen).token_id, "t-goblin");
        }
        // The owner of an immune creature may see the sheet, so the warning.
        let events = run(&mut c, "gm", set_cond("t-alice", &["poisoned"])).unwrap();
        let mine = c.event_for(&events[0], &viewer(&c, "alice")).unwrap();
        assert_eq!(mine.warnings[0].code, "condition_immune");
        let theirs = c.event_for(&events[0], &viewer(&c, "bob")).unwrap();
        assert!(theirs.warnings.is_empty());
    }

    #[test]
    fn players_get_their_copy_of_an_encounter_with_a_hidden_combatant() {
        let mut c = world();
        // alice 1 + 2 = 3, t-hidden 20: the hidden one acts first.
        let started = run_with(
            &mut c,
            "gm",
            start("s1", &["t-alice", "t-hidden"]),
            &mut Scripted::new(&[0, 19]),
        )
        .unwrap();
        assert_eq!(started.len(), 3);
        assert_eq!(
            roll_of(&started[0]).visibility,
            RollVisibility::Public as i32
        );
        assert_eq!(
            roll_of(&started[1]).visibility,
            RollVisibility::GmOnly as i32
        );
        let gm = viewer(&c, "gm");
        // The GM's events are unchanged.
        for e in &started {
            assert_eq!(c.event_for(e, &gm).as_ref(), Some(e));
        }
        let full = encounter_of(&started[2]).clone();
        assert_eq!(order_of(&full), ["t-hidden", "t-alice"]);
        assert_eq!(full.turn_index, 0);
        for who in ["alice", "bob", "spec"] {
            let v = viewer(&c, who);
            assert!(c.event_for(&started[0], &v).is_some(), "{who}");
            assert!(c.event_for(&started[1], &v).is_none(), "{who}");
            let seen = c.event_for(&started[2], &v).expect("the players' copy");
            let copy = encounter_of(&seen);
            assert_eq!(order_of(copy), ["t-alice"], "{who}");
            assert_eq!(orders_of(copy), [0], "{who}");
            // The hidden combatant has the turn: one past the end.
            assert_eq!((copy.round, copy.turn_index), (1, 1), "{who}");
            assert_eq!(copy.encounter_id, full.encounter_id);
            assert_eq!(copy.scene_id, "s1");
            let snap = c.snapshot_for(&v);
            assert_eq!(snap.encounters, std::slice::from_ref(copy), "{who}");
            // Everything else of the event is the same.
            assert_eq!(seen.seq, started[2].seq);
            assert_eq!(seen.client_intent_id, started[2].client_intent_id);
        }
        assert_eq!(c.snapshot_for(&gm).encounters, std::slice::from_ref(&full));
        // A player cannot end the hidden combatant's turn.
        refuse(
            &mut c,
            "alice",
            end_turn(&full.encounter_id),
            &mut Scripted::new(&[0]),
            "not_permitted",
        );
        let ended = run(&mut c, "gm", end_enc(&full.encounter_id)).unwrap();
        for who in ["gm", "alice", "bob", "spec"] {
            assert!(c.event_for(&ended[0], &viewer(&c, who)).is_some(), "{who}");
        }
    }

    #[test]
    fn an_all_visible_encounter_reaches_players_from_start_to_end() {
        let mut c = world();
        let started = run(&mut c, "gm", start("s1", &["t-alice", "t-goblin"])).unwrap();
        for who in ["gm", "alice", "bob", "spec"] {
            let v = viewer(&c, who);
            for e in &started {
                assert!(c.event_for(e, &v).is_some(), "{who} {:?}", e.kind);
            }
        }
        let id = encounter_of(&started[2]).encounter_id.clone();
        let ended = run(&mut c, "gm", end_enc(&id)).unwrap();
        for who in ["gm", "alice", "bob", "spec"] {
            assert!(c.event_for(&ended[0], &viewer(&c, who)).is_some(), "{who}");
        }
    }

    #[test]
    fn a_visible_owned_creatures_recharge_roll_is_public_with_a_hidden_combatant() {
        let mut c = world();
        c.tokens
            .push(token("t-dragon", "c-dragon", &[], false, 315.0));
        let mut dragon = creature("c-dragon", "alice");
        dragon.abilities = vec![breath(true, 1)];
        c.creatures.push(dragon);
        spent_on(&mut c, "t-dragon", &["breath"]);
        running(&mut c, &["t-alice", "t-dragon", "t-hidden"], 1);
        let events = run(&mut c, "gm", end_turn("enc-1")).unwrap();
        let roll = events
            .iter()
            .find(|e| matches!(e.kind, Some(event::Kind::DiceRolled(_))))
            .expect("a recharge roll");
        assert_eq!(roll_of(roll).visibility, RollVisibility::Public as i32);
        assert!(c.event_for(roll, &viewer(&c, "bob")).is_some());
    }

    #[test]
    fn start_rolls_one_initiative_per_token_and_sorts_with_both_tie_breaks() {
        let mut c = world();
        // List order bob, goblin, alice, bob again. d20 raw shows 12, 12, 10:
        // totals 12, 12 and 10 + 2 = 12. All tie; alice wins on her bonus,
        // then bob before the goblin by list order.
        let events = run_with(
            &mut c,
            "gm",
            start("s1", &["t-bob", "t-goblin", "t-alice", "t-bob"]),
            &mut Scripted::new(&[11, 11, 9]),
        )
        .unwrap();
        assert_eq!(events.len(), 4, "three rolls and the encounter");
        let labels: Vec<_> = events[..3]
            .iter()
            .map(|e| roll_of(e).label.clone())
            .collect();
        assert_eq!(
            labels,
            [
                "t-bob initiative",
                "t-goblin initiative",
                "t-alice initiative"
            ]
        );
        for e in &events[..3] {
            let r = roll_of(e);
            assert_eq!(r.purpose, pb::RollPurpose::Initiative as i32);
            assert_eq!(r.visibility, RollVisibility::Public as i32);
            assert_eq!(r.roller_user_id, "gm");
            assert!(!r.roll_id.is_empty());
            assert_eq!(r.total, 12);
        }
        assert_eq!(roll_of(&events[0]).roller_creature_id, "c-bob");
        assert_eq!(roll_of(&events[2]).notation, "1d20+2");
        assert_eq!(roll_of(&events[2]).modifiers[0].value, 2);
        assert_eq!(roll_of(&events[1]).notation, "1d20");
        let enc = encounter_of(&events[3]);
        assert_eq!(order_of(enc), ["t-alice", "t-bob", "t-goblin"]);
        assert_eq!((enc.round, enc.turn_index), (1, 0));
        assert_eq!(enc.scene_id, "s1");
        assert!(!enc.encounter_id.is_empty());
        let orders: Vec<_> = enc.combatants.iter().map(|x| x.order).collect();
        assert_eq!(orders, [0, 1, 2]);
        assert_eq!(c.encounters.len(), 1);
        assert_eq!(&c.encounters[0], enc);
        assert!(events.iter().all(|e| e.scene_id == "s1"));
        // The group never changes tokens or creatures and cannot be undone.
        let g = c.groups.last().unwrap();
        assert_eq!(g.kind, crate::campaign::GroupKind::NotUndoable);
        assert!(g.changed_token_ids.is_empty());
    }

    #[test]
    fn a_higher_roll_goes_first_and_a_token_without_a_creature_has_no_bonus() {
        let mut c = world();
        c.tokens.push(token("t-prop", "", &[], false, 35.0));
        // alice 1 + 2, prop 20 + 0.
        let events = run_with(
            &mut c,
            "gm",
            start("s1", &["t-alice", "t-prop"]),
            &mut Scripted::new(&[0, 19]),
        )
        .unwrap();
        assert_eq!(roll_of(&events[1]).total, 20);
        assert_eq!(roll_of(&events[1]).roller_creature_id, "");
        let enc = encounter_of(&events[2]);
        assert_eq!(order_of(enc), ["t-prop", "t-alice"]);
        assert_eq!(enc.combatants[0].initiative, 20);
        assert_eq!(enc.combatants[1].initiative, 3);
    }

    #[test]
    fn a_hidden_token_rolls_gm_only_and_a_visible_one_public() {
        let mut c = world();
        let events = run(
            &mut c,
            "gm",
            start("s1", &["t-alice", "t-hidden", "t-goblin"]),
        )
        .unwrap();
        // Per token (#207): rolls in list order, then the encounter.
        let vis: Vec<i32> = events[..3].iter().map(|e| roll_of(e).visibility).collect();
        assert_eq!(
            vis,
            [
                RollVisibility::Public as i32,
                RollVisibility::GmOnly as i32,
                RollVisibility::Public as i32
            ]
        );
        assert!(matches!(
            events[3].kind,
            Some(event::Kind::EncounterUpdated(_))
        ));
        let (gm, alice) = (viewer(&c, "gm"), viewer(&c, "alice"));
        let got: Vec<bool> = events
            .iter()
            .map(|e| c.event_for(e, &alice).is_some())
            .collect();
        assert_eq!(got, [true, false, true, true]);
        assert!(events.iter().all(|e| c.event_for(e, &gm).is_some()));
        // A monster's public initiative roll loses its dice for players.
        let goblin = c.event_for(&events[2], &alice).unwrap();
        assert!(roll_of(&goblin).dice.is_empty());
        assert_eq!(c.snapshot_for(&gm).encounters[0].combatants.len(), 3);
        assert_eq!(c.snapshot_for(&alice).encounters[0].combatants.len(), 2);
    }

    #[test]
    fn players_follow_the_turn_through_a_hidden_combatant_and_a_wrap() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-hidden", "t-goblin"], 1);
        let alice = viewer(&c, "alice");
        let copy = &c.snapshot_for(&alice).encounters[0];
        assert_eq!((copy.round, copy.turn_index), (1, 0));
        let mut seen = Vec::new();
        for _ in 0..3 {
            let events = run(&mut c, "gm", end_turn("enc-1")).unwrap();
            let mine = c.event_for(&events[0], &alice).expect("alice's copy");
            let copy = encounter_of(&mine).clone();
            assert_eq!(order_of(&copy), ["t-alice", "t-goblin"]);
            assert_eq!(orders_of(&copy), [0, 1]);
            seen.push((copy.round, copy.turn_index));
            assert_eq!(c.snapshot_for(&alice).encounters, [copy]);
        }
        assert_eq!(seen, [(1, 2), (1, 1), (2, 0)]);
    }

    #[test]
    fn ending_a_hidden_turn_is_refused_like_any_other_turn_not_yours() {
        let mut c = world();
        running(&mut c, &["t-hidden", "t-goblin", "t-alice"], 1);
        let mut rng = Scripted::new(&[0]);
        let hidden = run_with(&mut c, "alice", end_turn("enc-1"), &mut rng).unwrap_err();
        run(&mut c, "gm", end_turn("enc-1")).unwrap();
        assert_eq!(c.encounters[0].turn_index, 1, "the goblin's turn");
        let goblin = run_with(&mut c, "alice", end_turn("enc-1"), &mut rng).unwrap_err();
        assert_eq!(hidden.code, "not_permitted");
        assert_eq!(hidden, goblin);
        // On her own turn she may.
        run(&mut c, "gm", end_turn("enc-1")).unwrap();
        run(&mut c, "alice", end_turn("enc-1")).unwrap();
    }

    /// From t-hidden's turn: the GM ends it (to t-hidden2), sets t-hidden's
    /// initiative, then t-alice's. Players get only the last update.
    fn assert_withheld_updates(c: &mut Campaign) {
        let (gm, alice) = (viewer(c, "gm"), viewer(c, "alice"));
        let events = run(c, "gm", end_turn("enc-1")).unwrap();
        assert_eq!(c.encounters[0].turn_index, 2, "t-hidden2's turn");
        assert!(c.event_for(&events[0], &gm).is_some());
        assert!(c.event_for(&events[0], &alice).is_none());
        let events = run(c, "gm", set_init("enc-1", "t-hidden", 5, 0)).unwrap();
        assert!(c.event_for(&events[0], &gm).is_some());
        assert!(c.event_for(&events[0], &alice).is_none());
        let events = run(c, "gm", set_init("enc-1", "t-alice", 1, 0)).unwrap();
        let mine = c.event_for(&events[0], &alice).expect("alice's copy");
        let copy = encounter_of(&mine);
        assert_eq!(order_of(copy), ["t-alice"]);
        assert_eq!(copy.combatants[0].initiative, 1);
        assert_eq!(copy.turn_index, 1);
        // Every player and spectator alike.
        for who in ["bob", "spec"] {
            assert!(c.event_for(&events[0], &viewer(c, who)).is_some(), "{who}");
        }
    }

    #[test]
    fn an_update_that_leaves_the_players_copy_unchanged_is_withheld() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-hidden", "t-hidden2"], 1);
        c.encounters[0].turn_index = 1;
        assert_withheld_updates(&mut c);
    }

    #[test]
    fn withheld_updates_do_not_need_the_log_after_from_snapshot() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-hidden", "t-hidden2"], 1);
        c.encounters[0].turn_index = 1;
        run(&mut c, "gm", chat("before")).unwrap();
        let mut c = Campaign::from_snapshot(c.snapshot_for(&viewer(&c, "gm")));
        assert!(c.log.is_empty());
        assert_eq!(c.seq, 1);
        assert_withheld_updates(&mut c);
    }

    #[test]
    fn a_resume_withholds_the_same_updates_as_live() {
        let mut c = world();
        run(&mut c, "gm", chat("before")).unwrap();
        let alice = viewer(&c, "alice");
        let mut live = Vec::new();
        // Both hidden tokens roll 20, alice 3: hidden, hidden2, alice.
        let started = run_with(
            &mut c,
            "gm",
            start("s1", &["t-alice", "t-hidden", "t-hidden2"]),
            &mut Scripted::new(&[0, 19, 19]),
        )
        .unwrap();
        live.extend(started.iter().filter_map(|e| c.event_for(e, &alice)));
        let id = c.encounters[0].encounter_id.clone();
        assert_eq!(
            order_of(&c.encounters[0]),
            ["t-hidden", "t-hidden2", "t-alice"]
        );
        let hidden_to_hidden = run(&mut c, "gm", end_turn(&id)).unwrap();
        assert!(c.event_for(&hidden_to_hidden[0], &alice).is_none());
        let to_alice = run(&mut c, "gm", end_turn(&id)).unwrap();
        for e in hidden_to_hidden.iter().chain(&to_alice) {
            live.extend(c.event_for(e, &alice));
        }
        let replayed = c.replay_since(1, &alice).expect("a resume");
        assert_eq!(replayed, live);
        // One roll, the start and the turn reaching alice.
        assert_eq!(replayed.len(), 3);
        let copy = encounter_of(&replayed[2]);
        assert_eq!(copy.turn_index, 0);
    }

    #[test]
    fn a_players_snapshot_during_a_hidden_turn_points_past_the_end() {
        let mut c = world();
        running(&mut c, &["t-goblin", "t-hidden", "t-alice"], 2);
        c.encounters[0].turn_index = 1;
        for who in ["alice", "bob", "spec"] {
            let snap = c.snapshot_for(&viewer(&c, who));
            let copy = &snap.encounters[0];
            assert_eq!(order_of(copy), ["t-goblin", "t-alice"], "{who}");
            assert_eq!(orders_of(copy), [0, 1], "{who}");
            assert_eq!(copy.turn_index as usize, copy.combatants.len(), "{who}");
            assert_eq!(copy.round, 2);
        }
        let gm = c.snapshot_for(&viewer(&c, "gm"));
        assert_eq!(gm.encounters, c.encounters);
    }

    #[test]
    fn an_encounter_whose_combatants_are_all_hidden_stays_gm_only() {
        let mut c = world();
        let started = run(&mut c, "gm", start("s1", &["t-hidden", "t-hidden2"])).unwrap();
        assert_eq!(started.len(), 3);
        let gm = viewer(&c, "gm");
        for who in ["alice", "bob", "spec"] {
            let v = viewer(&c, who);
            for e in &started {
                assert!(c.event_for(e, &v).is_none(), "{who} {:?}", e.kind);
            }
            assert!(c.snapshot_for(&v).encounters.is_empty(), "{who}");
        }
        assert!(started.iter().all(|e| c.event_for(e, &gm).is_some()));
        let id = c.encounters[0].encounter_id.clone();
        refuse(
            &mut c,
            "alice",
            end_turn(&id),
            &mut Scripted::new(&[0]),
            "not_permitted",
        );
        let turned = run(&mut c, "gm", end_turn(&id)).unwrap();
        assert!(c.event_for(&turned[0], &viewer(&c, "alice")).is_none());
        let ended = run(&mut c, "gm", end_enc(&id)).unwrap();
        assert!(c.event_for(&ended[0], &gm).is_some());
        for who in ["alice", "bob", "spec"] {
            assert!(c.event_for(&ended[0], &viewer(&c, who)).is_none(), "{who}");
        }
    }

    #[test]
    fn a_timer_ending_between_two_hidden_turns_still_reaches_players() {
        // Accepted residue (ADR 0019): the TokenUpserted shows a hidden turn
        // ended, while the EncounterUpdated is withheld.
        let mut c = world();
        running(&mut c, &["t-alice", "t-hidden", "t-hidden2"], 1);
        c.encounters[0].turn_index = 1;
        timed(&mut c, "t-alice", timer("blinded", "t-hidden", 1, true));
        let events = run(&mut c, "gm", end_turn("enc-1")).unwrap();
        assert_eq!(events.len(), 2);
        let alice = viewer(&c, "alice");
        assert!(c.event_for(&events[0], &alice).is_none());
        let seen = c.event_for(&events[1], &alice).expect("the token");
        assert_eq!(upserted(&seen).token_id, "t-alice");
        assert!(upserted(&seen).condition_timers.is_empty());
    }

    #[test]
    fn ending_turns_wraps_the_round_and_expires_timers_in_order() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-bob", "t-goblin"], 1);
        // Ends when the goblin's own turn ends in round 1.
        timed(&mut c, "t-goblin", timer("dazed", "t-goblin", 1, true));
        // Ends when alice's turn starts in round 2.
        timed(&mut c, "t-bob", timer("blinded", "t-alice", 2, false));
        // Another encounter's timer is left alone.
        let mut other = timer("held", "t-alice", 1, false);
        other.encounter_id = "enc-other".into();
        timed(&mut c, "t-goblin", other);

        // A player ends the turn of the token they control.
        let events = run(&mut c, "alice", end_turn("enc-1")).unwrap();
        assert_eq!(events.len(), 1);
        let enc = encounter_of(&events[0]);
        assert_eq!((enc.round, enc.turn_index), (1, 1));
        // Not bob's turn... alice (not bob's controller) is refused; bob may.
        refuse(
            &mut c,
            "alice",
            end_turn("enc-1"),
            &mut Scripted::new(&[0]),
            "not_permitted",
        );
        run(&mut c, "bob", end_turn("enc-1")).unwrap();
        assert_eq!(c.encounters[0].turn_index, 2);

        // The goblin's turn ends (GM): its end timer, then alice starts round 2
        // and bob's start timer goes. Token events follow the token order.
        let events = run(&mut c, "gm", end_turn("enc-1")).unwrap();
        let enc = encounter_of(&events[0]);
        assert_eq!((enc.round, enc.turn_index), (2, 0));
        assert_eq!(events.len(), 3);
        assert_eq!(upserted(&events[1]).token_id, "t-goblin");
        assert_eq!(upserted(&events[1]).conditions, ["held"]);
        assert_eq!(upserted(&events[2]).token_id, "t-bob");
        assert!(upserted(&events[2]).conditions.is_empty());
        assert!(stored(&c, "t-bob").condition_timers.is_empty());
        assert_eq!(stored(&c, "t-goblin").condition_timers.len(), 1);
        assert_eq!(c.encounters[0].round, 2);
        // The turn change touched two tokens and is not undoable.
        let g = c.groups.last().unwrap();
        assert_eq!(g.kind, crate::campaign::GroupKind::NotUndoable);
        assert_eq!(g.changed_token_ids, ["t-goblin", "t-bob"]);
    }

    #[test]
    fn a_one_combatant_encounter_wraps_onto_itself() {
        let mut c = world();
        running(&mut c, &["t-goblin"], 1);
        timed(&mut c, "t-goblin", timer("dazed", "t-goblin", 2, false));
        let events = run(&mut c, "gm", end_turn("enc-1")).unwrap();
        let enc = encounter_of(&events[0]);
        assert_eq!((enc.round, enc.turn_index), (2, 0));
        assert_eq!(upserted(&events[1]).token_id, "t-goblin");
        assert!(stored(&c, "t-goblin").condition_timers.is_empty());
    }

    #[test]
    fn setting_initiative_mid_round_re_sorts_and_keeps_the_turn() {
        let mut c = world();
        // alice, bob, goblin at 12 each (orders 0, 1, 2), as in the start test.
        let events = run_with(
            &mut c,
            "gm",
            start("s1", &["t-bob", "t-goblin", "t-alice"]),
            &mut Scripted::new(&[11, 11, 9]),
        )
        .unwrap();
        let id = encounter_of(&events[3]).encounter_id.clone();
        run(&mut c, "alice", end_turn(&id)).unwrap();
        assert_eq!(c.encounters[0].turn_index, 1, "bob's turn");

        // Same initiative, a later order: the goblin stays last. `order` is
        // renumbered to the list positions, not kept as the GM gave it (#135).
        let events = run(&mut c, "gm", set_init(&id, "t-goblin", 12, 5)).unwrap();
        assert_eq!(events.len(), 1);
        let enc = encounter_of(&events[0]);
        assert_eq!(order_of(enc), ["t-alice", "t-bob", "t-goblin"]);
        assert_eq!(orders_of(enc), [0, 1, 2]);
        assert_eq!(enc.turn_index, 1);
        // Higher initiative: the goblin jumps in front, bob's turn follows him.
        let events = run(&mut c, "gm", set_init(&id, "t-goblin", 20, 9)).unwrap();
        let enc = encounter_of(&events[0]);
        assert_eq!(order_of(enc), ["t-goblin", "t-alice", "t-bob"]);
        assert_eq!(orders_of(enc), [0, 1, 2]);
        assert_eq!(enc.turn_index, 2);
        assert_eq!(enc.round, 1);
        assert_eq!(c.encounters[0], *enc);
        // Equal initiative: the lower order acts first, and the list is
        // numbered again, so bob's 0 goes in front of alice's 1.
        let events = run(&mut c, "gm", set_init(&id, "t-bob", 12, 0)).unwrap();
        let enc = encounter_of(&events[0]);
        assert_eq!(order_of(enc), ["t-goblin", "t-bob", "t-alice"]);
        assert_eq!(orders_of(enc), [0, 1, 2]);
        assert_eq!(enc.turn_index, 1, "still bob's turn");
        let events = run(&mut c, "gm", set_init(&id, "t-bob", 12, 0)).unwrap();
        assert_eq!(encounter_of(&events[0]).turn_index, 1);
        let events = run(&mut c, "gm", set_init(&id, "t-alice", 12, 3)).unwrap();
        let enc = encounter_of(&events[0]);
        assert_eq!(order_of(enc), ["t-goblin", "t-bob", "t-alice"]);
        assert_eq!(orders_of(enc), [0, 1, 2]);
        assert_eq!(enc.turn_index, 1, "still bob's turn");
        let g = c.groups.last().unwrap();
        assert_eq!(g.kind, crate::campaign::GroupKind::NotUndoable);
    }

    #[test]
    fn recharge_rolls_a_d6_when_the_turn_starts_and_succeeds_or_fails() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-bob", "t-goblin"], 1);
        c.encounters[0].turn_index = 1;
        let goblin = c.creatures.iter_mut().find(|x| x.creature_id == "c-goblin");
        goblin.expect("c-goblin").abilities = vec![
            breath(true, 5),
            // Spent but no recharge rule, and a ready one: no rolls for these.
            pb::Ability {
                ability_id: "plain".into(),
                recharge_spent: true,
                ..Default::default()
            },
            pb::Ability {
                recharge: Some(pb::Recharge { min_roll: 2 }),
                ..breath(false, 2)
            },
        ];
        spent_on(&mut c, "t-goblin", &["breath"]);
        // Fails: the die shows 4 (value 3) against 5.
        let events = run_with(&mut c, "bob", end_turn("enc-1"), &mut Scripted::new(&[3])).unwrap();
        assert_eq!(events.len(), 2, "no token event on a failure");
        let r = roll_of(&events[1]);
        assert_eq!(r.label, "Fire Breath recharge");
        assert_eq!(r.total, 4);
        assert_eq!(r.visibility, RollVisibility::GmOnly as i32);
        assert_eq!(r.roller_creature_id, "c-goblin");
        assert!(!r.roll_id.is_empty());
        assert_eq!(
            stored(&c, "t-goblin").recharge_spent_ability_ids,
            ["breath"]
        );
        assert!(c.event_for(&events[1], &viewer(&c, "alice")).is_none());

        // Succeeds on the next goblin turn: 5 or more. Alice and bob go first.
        run(&mut c, "gm", end_turn("enc-1")).unwrap();
        run(&mut c, "gm", end_turn("enc-1")).unwrap();
        assert_eq!(c.encounters[0].turn_index, 1);
        let events = run_with(&mut c, "gm", end_turn("enc-1"), &mut Scripted::new(&[4])).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(roll_of(&events[1]).total, 5);
        let Some(event::Kind::TokenUpserted(u)) = events[2].kind.as_ref() else {
            panic!("expected TokenUpserted, got {:?}", events[2].kind);
        };
        let token = u.token.as_ref().unwrap();
        assert!(token.recharge_spent_ability_ids.is_empty());
        assert_eq!(token, stored(&c, "t-goblin"));
        assert!(c.groups.last().unwrap().changed_creature_ids.is_empty());
        assert_eq!(c.groups.last().unwrap().changed_token_ids, ["t-goblin"]);
    }

    #[test]
    fn an_owned_creatures_recharge_roll_is_public() {
        let mut c = world();
        running(&mut c, &["t-goblin", "t-alice"], 1);
        let alice = c.creatures.iter_mut().find(|x| x.creature_id == "c-alice");
        alice.expect("c-alice").abilities = vec![breath(true, 6)];
        spent_on(&mut c, "t-alice", &["breath"]);
        let events = run(&mut c, "gm", end_turn("enc-1")).unwrap();
        let r = roll_of(&events[1]);
        assert_eq!(r.visibility, RollVisibility::Public as i32);
        assert!(c.event_for(&events[1], &viewer(&c, "bob")).is_some());
        // A hidden token's creature is GM only even with an owner.
        let mut c = world();
        running(&mut c, &["t-goblin", "t-hidden"], 1);
        let hidden = c.creatures.iter_mut().find(|x| x.creature_id == "c-hidden");
        let hidden = hidden.expect("c-hidden");
        hidden.owner_user_id = "bob".into();
        hidden.abilities = vec![breath(true, 6)];
        spent_on(&mut c, "t-hidden", &["breath"]);
        let events = run(&mut c, "gm", end_turn("enc-1")).unwrap();
        assert_eq!(
            roll_of(&events[1]).visibility,
            RollVisibility::GmOnly as i32
        );
    }

    #[test]
    fn ending_the_encounter_keeps_conditions_and_drops_their_timers() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-goblin"], 3);
        timed(&mut c, "t-goblin", timer("blinded", "t-alice", 5, false));
        c.tokens
            .iter_mut()
            .find(|t| t.token_id == "t-goblin")
            .unwrap()
            .conditions
            .push("poisoned".into());
        let events = run(&mut c, "gm", end_enc("enc-1")).unwrap();
        assert_eq!(events.len(), 2);
        let Some(event::Kind::EncounterEnded(e)) = events[0].kind.as_ref() else {
            panic!("expected EncounterEnded, got {:?}", events[0].kind);
        };
        assert_eq!(e.encounter_id, "enc-1");
        assert_eq!(events[0].scene_id, "s1");
        let t = upserted(&events[1]);
        assert_eq!(t.token_id, "t-goblin");
        assert_eq!(t.conditions, ["blinded", "poisoned"]);
        assert!(t.condition_timers.is_empty());
        assert_eq!(stored(&c, "t-goblin"), t);
        assert!(c.encounters.is_empty());
        for who in ["gm", "alice", "spec"] {
            assert!(c.snapshot_for(&viewer(&c, who)).encounters.is_empty());
            assert!(c.event_for(&events[0], &viewer(&c, who)).is_some());
        }
        // The scene may start another one now.
        run(&mut c, "gm", start("s1", &["t-alice"])).unwrap();
    }

    #[test]
    fn ended_encounter_with_a_hidden_combatant_reaches_players_who_had_a_copy() {
        let mut c = world();
        running(&mut c, &["t-hidden", "t-alice"], 1);
        let events = run(&mut c, "gm", end_enc("enc-1")).unwrap();
        assert_eq!(events.len(), 1);
        for who in ["gm", "alice", "bob", "spec"] {
            assert!(c.event_for(&events[0], &viewer(&c, who)).is_some(), "{who}");
        }
    }

    #[test]
    fn ended_all_hidden_encounter_reaches_the_gm_alone() {
        let mut c = world();
        running(&mut c, &["t-hidden"], 1);
        let events = run(&mut c, "gm", end_enc("enc-1")).unwrap();
        assert!(c.event_for(&events[0], &viewer(&c, "gm")).is_some());
        for who in ["alice", "bob", "spec"] {
            assert!(c.event_for(&events[0], &viewer(&c, who)).is_none(), "{who}");
        }
    }

    #[test]
    fn ended_all_visible_encounter_still_reaches_everyone() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-goblin"], 1);
        let events = run(&mut c, "gm", end_enc("enc-1")).unwrap();
        for who in ["gm", "alice", "bob", "spec"] {
            assert!(c.event_for(&events[0], &viewer(&c, who)).is_some(), "{who}");
        }
    }

    #[test]
    fn encounter_changes_block_undo_and_cannot_be_undone() {
        let mut c = world();
        running(&mut c, &["t-alice", "t-goblin"], 1);
        timed(&mut c, "t-goblin", timer("blinded", "t-alice", 2, false));
        // Edit group on the goblin (seq 1), then the end of the encounter
        // changes the goblin's timers (seq 2, 3).
        let hp = intent_of(intent::Kind::SetHitPoints(pb::SetHitPointsIntent {
            token_id: "t-goblin".into(),
            hp_current: 5,
            hp_temp: 0,
        }));
        run(&mut c, "gm", hp).unwrap();
        run(&mut c, "gm", end_enc("enc-1")).unwrap();
        assert_eq!(c.groups[1].kind, crate::campaign::GroupKind::NotUndoable);
        assert_eq!(c.groups[1].changed_token_ids, ["t-goblin"]);
        assert!(c.groups[1].before_tokens.is_empty());
        assert_eq!(code(run(&mut c, "gm", undo(1))), "undo_blocked");
        assert_eq!(code(run(&mut c, "gm", undo(2))), "not_undoable");
        // Starting is not undoable either.
        let events = run(&mut c, "gm", start("s1", &["t-bob"])).unwrap();
        assert_eq!(code(run(&mut c, "gm", undo(events[0].seq))), "not_undoable");
    }

    #[test]
    fn every_refusal_code_leaves_everything_untouched() {
        let mut c = world();
        c.tokens.push(token("t-far", "", &[], false, 35.0));
        c.tokens.last_mut().unwrap().scene_id = "s2".into();
        let mut ok = Scripted::new(&[0]);
        let mut bad = Scripted::new(&[0]);
        bad.fail = true;

        refuse(
            &mut c,
            "alice",
            start("s1", &["t-alice"]),
            &mut ok,
            "not_permitted",
        );
        refuse(
            &mut c,
            "spec",
            start("s1", &["t-alice"]),
            &mut ok,
            "not_permitted",
        );
        refuse(
            &mut c,
            "gm",
            start("nope", &["t-alice"]),
            &mut ok,
            "unknown_scene",
        );
        refuse(&mut c, "gm", start("s1", &[]), &mut ok, "no_combatants");
        refuse(
            &mut c,
            "gm",
            start("s1", &["t-alice", "t-x"]),
            &mut ok,
            "unknown_token",
        );
        refuse(
            &mut c,
            "gm",
            start("s1", &["t-far"]),
            &mut ok,
            "unknown_token",
        );
        // The entropy check comes before any state change.
        refuse(
            &mut c,
            "gm",
            start("s1", &["t-alice"]),
            &mut bad,
            "rng_unavailable",
        );
        run(&mut c, "gm", start("s1", &["t-alice", "t-goblin"])).unwrap();
        let id = c.encounters[0].encounter_id.clone();
        refuse(
            &mut c,
            "gm",
            start("s1", &["t-bob"]),
            &mut ok,
            "encounter_running",
        );

        refuse(&mut c, "spec", end_turn(&id), &mut ok, "not_permitted");
        refuse(&mut c, "gm", end_turn("nope"), &mut ok, "unknown_encounter");
        refuse(&mut c, "bob", end_turn("nope"), &mut ok, "not_permitted");
        let current = c.encounters[0].combatants[0].token_id.clone();
        let outsider = if current == "t-alice" { "bob" } else { "alice" };
        refuse(&mut c, outsider, end_turn(&id), &mut ok, "not_permitted");

        refuse(
            &mut c,
            "alice",
            set_init(&id, "t-alice", 1, 0),
            &mut ok,
            "not_permitted",
        );
        refuse(
            &mut c,
            "gm",
            set_init("nope", "t-alice", 1, 0),
            &mut ok,
            "unknown_encounter",
        );
        refuse(
            &mut c,
            "gm",
            set_init(&id, "t-bob", 1, 0),
            &mut ok,
            "unknown_combatant",
        );

        refuse(&mut c, "alice", end_enc(&id), &mut ok, "not_permitted");
        refuse(&mut c, "gm", end_enc("nope"), &mut ok, "unknown_encounter");

        // A failed recharge roll rejects the whole turn change.
        let goblin = c.creatures.iter_mut().find(|x| x.creature_id == "c-goblin");
        goblin.expect("c-goblin").abilities = vec![breath(true, 5)];
        let gi = c.encounters[0]
            .combatants
            .iter()
            .position(|x| x.token_id == "t-goblin")
            .unwrap();
        c.encounters[0].turn_index = ((gi + 1) % 2) as u32;
        refuse(&mut c, "gm", end_turn(&id), &mut bad, "rng_unavailable");
    }

    #[test]
    fn choking_ash_blinds_for_one_round_and_the_wisps_next_turn_lifts_it() {
        let seed: pb::Snapshot = serde_json::from_str(include_str!(
            "../../../contracts/fixtures/seeds/pregen-table.json"
        ))
        .expect("pregen seed parses");
        let mut c = Campaign::from_snapshot(seed);
        // Wisp 20 + 2, Brannoch 1 + 2: the wisp acts first.
        let events = run_with(
            &mut c,
            "mock-gm",
            start("scene-mock", &["token-ember-wisp", "token-brannoch"]),
            &mut Scripted::new(&[19, 0]),
        )
        .unwrap();
        let enc = encounter_of(&events[2]);
        assert_eq!(order_of(enc), ["token-ember-wisp", "token-brannoch"]);
        let id = enc.encounter_id.clone();

        let ash = intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
            source_token_id: "token-ember-wisp".into(),
            ability_id: "choking-ash".into(),
            target_token_ids: vec!["token-brannoch".into()],
            ..Default::default()
        }));
        // Every die shows 1: the Constitution save fails against DC 11.
        let events = run_with(&mut c, "mock-gm", ash, &mut Scripted::new(&[0])).unwrap();
        let brannoch = stored(&c, "token-brannoch");
        assert_eq!(brannoch.conditions, ["blinded"]);
        assert_eq!(brannoch.condition_timers.len(), 1);
        let t = &brannoch.condition_timers[0];
        assert_eq!(t.ends_round, 2);
        assert_eq!(t.encounter_id, id);
        assert_eq!(t.source_token_id, "token-ember-wisp");
        assert!(events.iter().any(|e| matches!(
            e.kind.as_ref(),
            Some(event::Kind::TokenUpserted(u))
                if u.token.as_ref().is_some_and(|t| t.token_id == "token-brannoch")
        )));

        // Round 1, Brannoch's turn: still blind. The wisp's round 2 turn lifts it.
        let events = run(&mut c, "mock-gm", end_turn(&id)).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(stored(&c, "token-brannoch").conditions, ["blinded"]);
        let events = run(&mut c, "mock-player", end_turn(&id)).unwrap();
        assert_eq!(encounter_of(&events[0]).round, 2);
        assert_eq!(upserted(&events[1]).token_id, "token-brannoch");
        assert!(stored(&c, "token-brannoch").conditions.is_empty());
        assert!(stored(&c, "token-brannoch").condition_timers.is_empty());
    }

    // ------------------------------------------------------------- #208

    /// A short, valid move one cell to the right of `x`.
    fn step(token_id: &str, x: f32) -> Intent {
        mv(token_id, vec![p(x + 70.0, 105.0)])
    }

    #[test]
    fn a_player_moves_only_the_combatant_whose_turn_it_is() {
        let mut c = world();
        running(&mut c, &["t-goblin", "t-alice"], 1);
        let mut ok = Scripted::new(&[0]);
        let (seq, log, tokens) = (c.seq, c.log.len(), c.tokens.clone());
        let r = run(&mut c, "alice", step("t-alice", 105.0)).expect_err("out of turn");
        assert_eq!(r.code, "not_your_turn");
        assert_untouched(&c, seq, log, &tokens);
        refuse(
            &mut c,
            "alice",
            step("t-alice", 105.0),
            &mut ok,
            "not_your_turn",
        );

        c.encounters[0].turn_index = 1;
        let events = run(&mut c, "alice", step("t-alice", 105.0)).unwrap();
        assert!(matches!(
            events[0].kind.as_ref(),
            Some(event::Kind::TokenMoved(m)) if m.token_id == "t-alice"
        ));
        assert_eq!(token_pos(&c, "t-alice"), Some(p(175.0, 105.0)));
    }

    /// #220 (ADR 0021): the turn check comes first, so a wall never speaks
    /// for a token whose turn it is not.
    #[test]
    fn not_your_turn_wins_over_a_wall() {
        let mut c = world();
        super::walls::walled(&mut c);
        running(&mut c, &["t-goblin", "t-alice"], 1);
        let through = || mv("t-alice", vec![p(175.0, 105.0)]);
        let (seq, log, tokens) = (c.seq, c.log.len(), c.tokens.clone());
        assert_eq!(code(run(&mut c, "alice", through())), "not_your_turn");
        c.encounters[0].turn_index = 1;
        assert_eq!(code(run(&mut c, "alice", through())), "blocked_by_wall");
        assert_untouched(&c, seq, log, &tokens);
    }

    #[test]
    fn only_the_current_one_of_several_combatants_moves() {
        let mut c = world();
        c.tokens
            .push(token("t-alice2", "c-alice", &["alice"], false, 175.0));
        // Shared by alice and bob: either moves it on its turn.
        c.tokens
            .push(token("t-shared", "c-bob", &["alice", "bob"], false, 315.0));
        running(&mut c, &["t-alice", "t-alice2", "t-shared"], 1);
        let mut ok = Scripted::new(&[0]);

        refuse(
            &mut c,
            "alice",
            step("t-alice2", 175.0),
            &mut ok,
            "not_your_turn",
        );
        refuse(
            &mut c,
            "alice",
            step("t-shared", 315.0),
            &mut ok,
            "not_your_turn",
        );
        refuse(
            &mut c,
            "bob",
            step("t-shared", 315.0),
            &mut ok,
            "not_your_turn",
        );
        run(&mut c, "alice", step("t-alice", 105.0)).unwrap();

        c.encounters[0].turn_index = 1;
        refuse(
            &mut c,
            "alice",
            step("t-alice", 175.0),
            &mut ok,
            "not_your_turn",
        );
        run(&mut c, "alice", step("t-alice2", 175.0)).unwrap();

        c.encounters[0].turn_index = 2;
        refuse(
            &mut c,
            "alice",
            step("t-alice2", 245.0),
            &mut ok,
            "not_your_turn",
        );
        run(&mut c, "alice", step("t-shared", 315.0)).unwrap();
        run(&mut c, "bob", step("t-shared", 385.0)).unwrap();
    }

    #[test]
    fn tokens_outside_the_turn_order_move_freely() {
        let mut c = world();
        let mut far = token("t-alice-s2", "c-alice", &["alice"], false, 105.0);
        far.scene_id = "s2".into();
        far.level_id = "l-s2".into();
        c.tokens.push(far);
        running(&mut c, &["t-goblin", "t-alice"], 1);

        run(&mut c, "bob", step("t-bob", 245.0)).unwrap();
        run(&mut c, "alice", step("t-alice-s2", 105.0)).unwrap();
        assert_eq!(token_pos(&c, "t-bob"), Some(p(315.0, 105.0)));
        assert_eq!(token_pos(&c, "t-alice-s2"), Some(p(175.0, 105.0)));
    }

    #[test]
    fn the_gm_moves_any_combatant_on_any_turn() {
        let mut c = world();
        running(&mut c, &["t-hidden", "t-alice", "t-goblin", "t-bob"], 1);
        for turn in 0..4 {
            c.encounters[0].turn_index = turn;
            for (id, x) in [
                ("t-hidden", 525.0),
                ("t-alice", 105.0),
                ("t-goblin", 385.0),
                ("t-bob", 245.0),
            ] {
                let y = 105.0 + 70.0 * (turn + 1) as f32;
                run(&mut c, "gm", mv(id, vec![p(x, y)])).unwrap();
            }
        }
    }

    #[test]
    fn refusal_order_for_moves_in_an_encounter() {
        let mut c = world();
        running(&mut c, &["t-goblin", "t-alice"], 1);
        let mut ok = Scripted::new(&[0]);
        // Permission first: the visible combatant alice does not control.
        refuse(
            &mut c,
            "alice",
            step("t-goblin", 385.0),
            &mut ok,
            "not_permitted",
        );
        // A spectator is refused before any rule runs.
        refuse(
            &mut c,
            "spec",
            step("t-alice", 105.0),
            &mut ok,
            "not_permitted",
        );
        // The turn before the path checks.
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![]),
            &mut ok,
            "not_your_turn",
        );
        let long = vec![p(105.0, 105.0); MAX_PATH_POINTS + 1];
        refuse(
            &mut c,
            "alice",
            mv("t-alice", long),
            &mut ok,
            "not_your_turn",
        );
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(f32::NAN, 0.0)]),
            &mut ok,
            "not_your_turn",
        );
        // On its turn, the path checks apply as before.
        c.encounters[0].turn_index = 1;
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![]),
            &mut ok,
            "empty_path",
        );
    }

    #[test]
    fn a_hidden_turn_stops_every_player_combatant_and_reveals_nothing() {
        let mut c = world();
        // alice is listed on the hidden token, which still is not hers to move.
        let hidden = c.tokens.iter_mut().find(|t| t.token_id == "t-hidden");
        hidden.expect("t-hidden").controller_user_ids = vec!["alice".into()];
        running(&mut c, &["t-hidden", "t-alice", "t-bob"], 1);
        let mut ok = Scripted::new(&[0]);

        // The hidden combatant's turn: no player combatant moves.
        let hidden_turn = run(&mut c, "alice", step("t-alice", 105.0)).expect_err("hidden turn");
        refuse(
            &mut c,
            "alice",
            step("t-alice", 105.0),
            &mut ok,
            "not_your_turn",
        );
        refuse(
            &mut c,
            "bob",
            step("t-bob", 245.0),
            &mut ok,
            "not_your_turn",
        );
        refuse(
            &mut c,
            "alice",
            step("t-hidden", 525.0),
            &mut ok,
            "not_permitted",
        );

        // The refusal is the same as on a visible turn that is not yours,
        // and names no combatant.
        c.encounters[0].turn_index = 2;
        let visible_turn = run(&mut c, "alice", step("t-alice", 105.0)).expect_err("bob's turn");
        assert_eq!(
            (hidden_turn.code, &hidden_turn.message),
            (visible_turn.code, &visible_turn.message)
        );
        for id in ["t-hidden", "t-alice", "t-bob", "c-hidden"] {
            assert!(!hidden_turn.message.contains(id), "{id} named");
        }
        run(&mut c, "bob", step("t-bob", 245.0)).unwrap();

        c.encounters[0].turn_index = 1;
        run(&mut c, "alice", step("t-alice", 105.0)).unwrap();
        refuse(
            &mut c,
            "bob",
            step("t-bob", 315.0),
            &mut ok,
            "not_your_turn",
        );
    }

    #[test]
    fn moves_are_free_again_after_the_encounter_ends() {
        let mut c = world();
        running(&mut c, &["t-goblin", "t-alice"], 1);
        let mut ok = Scripted::new(&[0]);
        refuse(
            &mut c,
            "alice",
            step("t-alice", 105.0),
            &mut ok,
            "not_your_turn",
        );
        run(&mut c, "gm", end_enc("enc-1")).unwrap();
        run(&mut c, "alice", step("t-alice", 105.0)).unwrap();
    }

    #[test]
    fn turn_token_for_matches_the_players_copy() {
        let mut c = world();
        running(
            &mut c,
            &["t-hidden", "t-alice", "t-goblin", "t-hidden2", "t-bob"],
            1,
        );
        let (gm, alice) = (viewer(&c, "gm"), viewer(&c, "alice"));
        for hide_goblin in [false, true] {
            let goblin = c.tokens.iter_mut().find(|t| t.token_id == "t-goblin");
            goblin.expect("t-goblin").hidden = hide_goblin;
            for turn in 0..6 {
                c.encounters[0].turn_index = turn;
                let enc = &c.encounters[0];
                let from_copy = c.encounter_for_players(enc).and_then(|copy| {
                    let cur = copy.combatants.get(copy.turn_index as usize)?;
                    Some(cur.token_id.clone())
                });
                let player = c.turn_token_for(enc, &alice).map(str::to_string);
                assert_eq!(
                    player, from_copy,
                    "turn {turn}, goblin hidden {hide_goblin}"
                );
                let full = enc
                    .combatants
                    .get(turn as usize)
                    .map(|x| x.token_id.as_str());
                assert_eq!(c.turn_token_for(enc, &gm), full);
            }
        }
        // Every combatant hidden: players get no copy and no one's turn.
        c.encounters[0].combatants = vec![combatant("t-hidden", 0), combatant("t-hidden2", 1)];
        c.encounters[0].turn_index = 0;
        let enc = &c.encounters[0];
        assert!(c.encounter_for_players(enc).is_none());
        assert_eq!(c.turn_token_for(enc, &alice), None);
        assert_eq!(c.turn_token_for(enc, &gm), Some("t-hidden"));
    }
}

// ------------------------------------------------------------ creature import

mod import {
    use super::*;
    use crate::campaign::{
        GroupKind, ImportOutcome, MAX_ABILITIES, MAX_CREATURES, MAX_CREATURE_NAME_CHARS,
        MAX_RESOURCES,
    };
    use tt_contracts::v1::{
        effect_step, Ability, AttackStep, DamagePart, EffectStep, FlatStep, Provenance, Resource,
        Warning,
    };

    fn imported(name: &str, external_id: &str) -> Creature {
        Creature {
            creature_id: "client-chosen".into(),
            name: name.into(),
            owner_user_id: "alice".into(),
            hp_current: 7,
            hp_max: 9,
            provenance: Some(Provenance {
                source: "adventurers-anvil".into(),
                external_id: external_id.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn with_dice(mut c: Creature, damage: &str, healing: &str) -> Creature {
        let step = |s| EffectStep { step: Some(s) };
        c.abilities.push(Ability {
            ability_id: "a".into(),
            name: "a".into(),
            steps: vec![
                step(effect_step::Step::Attack(AttackStep {
                    to_hit_bonus: 3,
                    damage: vec![DamagePart {
                        dice: damage.into(),
                        ..Default::default()
                    }],
                })),
                step(effect_step::Step::Flat(FlatStep {
                    damage: vec![],
                    healing_dice: healing.into(),
                })),
            ],
            ..Default::default()
        });
        c
    }

    fn run_import(
        c: &mut Campaign,
        who: &str,
        creature: Creature,
        ids: &mut SequentialIds,
    ) -> Result<ImportOutcome, Rejection> {
        c.import_creature(who, creature, Vec::new(), 5_000, ids)
    }

    #[test]
    fn a_new_import_mints_an_id_clears_the_owner_and_logs_one_event() {
        let mut c = campaign();
        let mut ids = SequentialIds::new();
        let seq0 = c.seq;
        let n = c.creatures.len();
        let o = run_import(&mut c, "gm", imported("Wolf", "w1"), &mut ids).unwrap();
        assert!(!o.replaced);
        assert_ne!(o.creature.creature_id, "client-chosen");
        assert_eq!(o.creature.creature_id, SequentialIds::new().next_id(5_000));
        assert_eq!(o.creature.owner_user_id, "");
        assert_eq!(c.creatures.len(), n + 1);
        assert_eq!(c.creatures.last(), Some(&o.creature));
        let e = &o.event;
        assert_eq!((e.seq, e.at_ms), (seq0 + 1, 5_000));
        assert_eq!(c.seq, seq0 + 1);
        assert_eq!(c.log.last(), Some(e));
        assert_eq!(e.actor_user_id, "gm");
        assert_eq!(e.client_intent_id, "");
        assert_eq!(e.scene_id, "s1");
        match e.kind.as_ref() {
            Some(event::Kind::CreatureUpserted(u)) => {
                assert_eq!(u.creature.as_ref(), Some(&o.creature))
            }
            other => panic!("expected CreatureUpserted, got {other:?}"),
        }
        let g = c.groups.last().expect("a group");
        assert_eq!(g.kind, GroupKind::NotUndoable);
        assert_eq!((g.first_seq, g.last_seq), (e.seq, e.seq));
        assert_eq!(
            g.changed_creature_ids,
            std::slice::from_ref(&o.creature.creature_id)
        );
    }

    #[test]
    fn warnings_ride_on_the_event() {
        let mut c = campaign();
        let w = Warning {
            code: "kept_as_text".into(),
            message: "multiattack".into(),
        };
        let o = c
            .import_creature(
                "gm",
                imported("Wolf", "w1"),
                vec![w.clone()],
                1,
                &mut SequentialIds::new(),
            )
            .unwrap();
        assert_eq!(o.event.warnings, [w]);
    }

    #[test]
    fn a_re_import_replaces_in_place_and_keeps_the_id_and_token_hp() {
        let mut c = campaign();
        let mut ids = SequentialIds::new();
        let first = run_import(&mut c, "gm", imported("Wolf", "w1"), &mut ids).unwrap();
        let id = first.creature.creature_id.clone();
        c.tokens.push(token("t-wolf", &id, &[], false, 1.0));
        let n = c.creatures.len();
        let mut again = imported("Dire Wolf", "w1");
        again.hp_max = 30;
        again.hp_current = 30;
        let second = run_import(&mut c, "gm", again, &mut ids).unwrap();
        assert!(second.replaced);
        assert_eq!(second.creature.creature_id, id);
        assert_eq!(c.creatures.len(), n);
        let stored: Vec<_> = c.creatures.iter().filter(|x| x.creature_id == id).collect();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].name, "Dire Wolf");
        let t = c.tokens.iter().find(|t| t.token_id == "t-wolf").unwrap();
        assert_eq!((t.hp_current, t.hp_max), (Some(10), Some(12)));
        assert_eq!(c.seq, 2);
    }

    #[test]
    fn a_re_import_keeps_the_existing_owner() {
        let mut c = campaign();
        let mut ids = SequentialIds::new();
        let first = run_import(&mut c, "gm", imported("Wolf", "w1"), &mut ids).unwrap();
        assert_eq!(first.creature.owner_user_id, "");
        let i = c.creatures.len() - 1;
        c.creatures[i].owner_user_id = "bob".into();
        let second = run_import(&mut c, "gm", imported("Wolf", "w1"), &mut ids).unwrap();
        assert!(second.replaced);
        assert_eq!(second.creature.owner_user_id, "bob");
        assert_eq!(c.creatures[i].owner_user_id, "bob");
    }

    #[test]
    fn matching_needs_the_same_source_and_a_non_empty_external_id() {
        let mut c = campaign();
        let mut ids = SequentialIds::new();
        let a = run_import(&mut c, "gm", imported("A", "x"), &mut ids).unwrap();
        let mut other_source = imported("A", "x");
        other_source.provenance.as_mut().unwrap().source = "creature-cauldron".into();
        let b = run_import(&mut c, "gm", other_source, &mut ids).unwrap();
        assert!(!b.replaced);
        assert_ne!(a.creature.creature_id, b.creature.creature_id);
        let e1 = run_import(&mut c, "gm", imported("E", ""), &mut ids).unwrap();
        let e2 = run_import(&mut c, "gm", imported("E", ""), &mut ids).unwrap();
        assert!(!e1.replaced && !e2.replaced);
        assert_ne!(e1.creature.creature_id, e2.creature.creature_id);
    }

    #[test]
    fn invalid_creatures_are_refused_and_change_nothing() {
        let good = imported("Wolf", "w1");
        let mut cases: Vec<(&str, Creature)> = vec![
            ("empty name", imported("  ", "w1")),
            (
                "long name",
                imported(&"n".repeat(MAX_CREATURE_NAME_CHARS + 1), "w1"),
            ),
            ("bad attack dice", with_dice(good.clone(), "2d7", "")),
            ("empty attack dice", with_dice(good.clone(), "", "")),
            ("bad healing dice", with_dice(good.clone(), "1d6", "nope")),
        ];
        let mut c = good.clone();
        c.abilities = vec![Ability::default(); MAX_ABILITIES + 1];
        cases.push(("abilities", c));
        let mut c = good.clone();
        c.resources = vec![Resource::default(); MAX_RESOURCES + 1];
        cases.push(("resources", c));
        let mut c = good.clone();
        c.hp_max = -1;
        c.hp_current = 0;
        cases.push(("negative max", c));
        let mut c = good.clone();
        c.hp_current = 10;
        cases.push(("hp over max", c));
        let mut c = good.clone();
        c.hp_current = -1;
        cases.push(("negative hp", c));
        let mut c = good.clone();
        c.provenance = None;
        cases.push(("no provenance", c));
        let mut c = good;
        c.provenance.as_mut().unwrap().source.clear();
        cases.push(("empty source", c));
        for (what, creature) in cases {
            let mut c = campaign();
            let before = (c.seq, c.creatures.clone(), c.log.len(), c.groups.len());
            let err =
                run_import(&mut c, "gm", creature, &mut SequentialIds::new()).expect_err(what);
            assert_eq!(err.code, "bad_creature", "{what}: {}", err.message);
            assert_eq!(
                (c.seq, c.creatures.clone(), c.log.len(), c.groups.len()),
                before,
                "{what}"
            );
        }
    }

    #[test]
    fn valid_dice_pass_validation() {
        let mut c = campaign();
        let ok = with_dice(imported("Wolf", "w1"), "1d6+2", "2d4+1");
        assert!(run_import(&mut c, "gm", ok, &mut SequentialIds::new()).is_ok());
    }

    #[test]
    fn only_the_gm_may_import() {
        for who in ["alice", "spec", "stranger"] {
            let mut c = campaign();
            let err =
                run_import(&mut c, who, imported("W", "w"), &mut SequentialIds::new()).unwrap_err();
            assert_eq!(err.code, "not_permitted", "{who}");
            assert_eq!(c.seq, 0);
        }
    }

    #[test]
    fn the_cap_refuses_a_new_creature_but_allows_a_re_import() {
        let mut c = campaign();
        let mut ids = SequentialIds::new();
        let first = run_import(&mut c, "gm", imported("Wolf", "w1"), &mut ids).unwrap();
        while c.creatures.len() < MAX_CREATURES {
            let n = c.creatures.len();
            c.creatures.push(creature(&format!("filler-{n}"), ""));
        }
        let seq = c.seq;
        let err = run_import(&mut c, "gm", imported("Bear", "b1"), &mut ids).unwrap_err();
        assert_eq!(err.code, "too_many_creatures");
        assert_eq!((c.seq, c.creatures.len()), (seq, MAX_CREATURES));
        let again = run_import(&mut c, "gm", imported("Wolf 2", "w1"), &mut ids).unwrap();
        assert!(again.replaced);
        assert_eq!(again.creature.creature_id, first.creature.creature_id);
        assert_eq!(c.creatures.len(), MAX_CREATURES);
    }
}

/// Audit fixes (issue #132): target limits, undo edge cases, import checks,
/// the conditions cap.
mod audit_132 {
    use super::*;
    use crate::campaign::{
        validate_import, MAX_ARMOR_CLASS, MAX_CONDITIONS, MAX_DAMAGE_PARTS_PER_STEP,
        MAX_PASSIVE_PERCEPTION, MAX_PROFICIENCY_BONUS, MAX_STEPS_PER_ABILITY, MAX_TARGETS,
        MAX_TEMP_HP,
    };
    use tt_contracts::v1 as pb;

    fn dmg(dice: &str) -> pb::DamagePart {
        pb::DamagePart {
            dice: dice.into(),
            r#type: pb::DamageType::Slashing as i32,
        }
    }

    fn attack_step(dice: &str) -> pb::EffectStep {
        pb::EffectStep {
            step: Some(pb::effect_step::Step::Attack(pb::AttackStep {
                to_hit_bonus: 5,
                damage: vec![dmg(dice)],
            })),
        }
    }

    fn effect_step(id: &str) -> pb::EffectStep {
        pb::EffectStep {
            step: Some(pb::effect_step::Step::ApplyEffect(pb::ApplyEffectStep {
                effect_id: id.into(),
                ..Default::default()
            })),
        }
    }

    fn ability(id: &str, steps: Vec<pb::EffectStep>) -> pb::Ability {
        pb::Ability {
            ability_id: id.into(),
            name: id.into(),
            targeting: Some(pb::Targeting {
                shape: pb::TargetShape::Creatures as i32,
                range_feet: 60.0,
                ..Default::default()
            }),
            steps,
            ..Default::default()
        }
    }

    /// Alice's creature: `sword` (one attack), `flurry` (two attack steps),
    /// `curse` (40 apply-effect steps `fx0` .. `fx39`).
    fn world() -> Campaign {
        let mut c = campaign();
        let alice = c.creatures.iter_mut().find(|x| x.creature_id == "c-alice");
        alice.expect("c-alice").abilities = vec![
            ability("sword", vec![attack_step("1d8+3")]),
            ability("flurry", vec![attack_step("1d8"), attack_step("1d8")]),
            ability(
                "curse",
                (0..40).map(|n| effect_step(&format!("fx{n}"))).collect(),
            ),
        ];
        c
    }

    fn use_ab(ability: &str, targets: &[&str]) -> Intent {
        intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
            source_token_id: "t-alice".into(),
            ability_id: ability.into(),
            target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }))
    }

    fn refuse(c: &mut Campaign, actor: &str, i: Intent, expect: &str) {
        let before = state_of(c);
        let groups = c.groups.clone();
        assert_eq!(code(run(c, actor, i)), expect);
        assert_eq!(state_of(c), before, "{expect}: state changed");
        assert_eq!(c.groups, groups, "{expect}: a group changed");
    }

    fn stored<'a>(c: &'a Campaign, id: &str) -> &'a Token {
        c.tokens.iter().find(|t| t.token_id == id).expect("token")
    }

    fn warnings_of(events: &[Event]) -> &[pb::Warning] {
        let Some(event::Kind::ResolutionUpdated(u)) = events[0].kind.as_ref() else {
            panic!("{:?}", events[0].kind);
        };
        &u.resolution.as_ref().expect("resolution").warnings
    }

    // ----------------------------------------------------------- 1: targets

    #[test]
    fn a_repeated_target_is_refused_for_a_single_attack() {
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            use_ab("sword", &["t-goblin", "t-goblin"]),
            "duplicate_target",
        );
        run(&mut c, "alice", use_ab("sword", &["t-goblin"])).unwrap();
        refuse(
            &mut c,
            "alice",
            use_ab("sword", &["t-goblin", "t-alice", "t-goblin"]),
            "duplicate_target",
        );
    }

    #[test]
    fn more_than_max_targets_ids_is_refused_before_any_per_id_work() {
        let mut c = world();
        let many = vec!["t-goblin"; MAX_TARGETS + 1];
        refuse(&mut c, "alice", use_ab("sword", &many), "too_many_targets");
        // The count wins over the unknown-id check.
        let junk: Vec<String> = (0..=MAX_TARGETS).map(|n| format!("nobody-{n}")).collect();
        let junk: Vec<&str> = junk.iter().map(String::as_str).collect();
        refuse(&mut c, "alice", use_ab("flurry", &junk), "too_many_targets");
        // A multiattack with 64 listed ids passes the count (then fails on
        // the repeat, since it has only two attack steps).
        let at_limit = vec!["t-goblin"; MAX_TARGETS];
        refuse(
            &mut c,
            "alice",
            use_ab("flurry", &at_limit),
            "duplicate_target",
        );
    }

    #[test]
    fn a_multiattack_may_repeat_a_target_once_per_attack_step() {
        let mut c = world();
        let events = run(&mut c, "alice", use_ab("flurry", &["t-goblin", "t-goblin"])).unwrap();
        assert!(!events.is_empty());
        refuse(
            &mut c,
            "alice",
            use_ab("flurry", &["t-goblin", "t-goblin", "t-goblin"]),
            "duplicate_target",
        );
    }

    #[test]
    fn the_max_targets_warning_stays_a_warning() {
        // The sword is not a levelled spell: ADR 0005's warning stands. A
        // levelled spell is refused instead (mod spell_levels, ADR 0020).
        let mut c = world();
        let alice = c.creatures.iter_mut().find(|x| x.creature_id == "c-alice");
        let alice = alice.expect("c-alice");
        alice.abilities[0].targeting.as_mut().unwrap().max_targets = 1;
        let events = run(&mut c, "gm", use_ab("sword", &["t-goblin", "t-hidden"])).unwrap();
        let warnings = warnings_of(&events);
        assert!(warnings.iter().any(|w| w.code == "too_many_targets"));
    }

    // ------------------------------------------------- 2 and 3: undo edges

    fn undo(seq: u64) -> Intent {
        intent_of(intent::Kind::Undo(pb::UndoIntent { event_seq: seq }))
    }

    fn start(tokens: &[&str]) -> Intent {
        intent_of(intent::Kind::StartEncounter(pb::StartEncounterIntent {
            scene_id: "s1".into(),
            token_ids: tokens.iter().map(|s| s.to_string()).collect(),
        }))
    }

    fn end(encounter: &str) -> Intent {
        intent_of(intent::Kind::EndEncounter(pb::EndEncounterIntent {
            encounter_id: encounter.into(),
        }))
    }

    fn running(c: &mut Campaign) {
        c.encounters.push(Encounter {
            encounter_id: "enc-1".into(),
            scene_id: "s1".into(),
            round: 1,
            combatants: vec![Combatant {
                token_id: "t-alice".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
    }

    fn timed(c: &mut Campaign, token_id: &str, effect: &str) {
        let t = c.tokens.iter_mut().find(|x| x.token_id == token_id);
        let t = t.expect("token");
        t.conditions.push(effect.into());
        t.condition_timers.push(pb::ConditionTimer {
            effect_id: effect.into(),
            encounter_id: "enc-1".into(),
            source_token_id: "t-alice".into(),
            ends_round: 5,
            at_end_of_turn: false,
        });
    }

    fn clear_blinded() -> Intent {
        intent_of(intent::Kind::SetConditions(pb::SetConditionsIntent {
            token_id: "t-goblin".into(),
            add: vec![],
            remove: vec!["blinded".into()],
        }))
    }

    #[test]
    fn undoing_a_create_that_is_now_a_combatant_is_refused() {
        let mut c = world();
        let made = run(
            &mut c,
            "gm",
            intent_of(intent::Kind::CreateToken(pb::CreateTokenIntent {
                scene_id: "s1".into(),
                creature_id: "c-goblin".into(),
                position: Some(p(35.0, 35.0)),
                ..Default::default()
            })),
        )
        .unwrap();
        let Some(event::Kind::TokenUpserted(u)) = made[0].kind.as_ref() else {
            panic!("{:?}", made[0].kind);
        };
        let new_id = u.token.as_ref().unwrap().token_id.clone();
        run(&mut c, "gm", start(&[&new_id, "t-alice"])).unwrap();
        let encounters = c.encounters.clone();
        refuse(&mut c, "gm", undo(made[0].seq), "in_encounter");
        assert_eq!(c.encounters, encounters);
        assert!(c.tokens.iter().any(|t| t.token_id == new_id));
        // Once the encounter is over the undo works.
        let encounter_id = c.encounters[0].encounter_id.clone();
        run(&mut c, "gm", end(&encounter_id)).unwrap();
        run(&mut c, "gm", undo(made[0].seq)).unwrap();
        assert!(c.tokens.iter().all(|t| t.token_id != new_id));
    }

    #[test]
    fn undoing_a_remove_after_the_encounter_ended_drops_the_orphan_timer() {
        let mut c = world();
        running(&mut c);
        timed(&mut c, "t-goblin", "blinded");
        let gone = run(
            &mut c,
            "gm",
            intent_of(intent::Kind::RemoveToken(pb::RemoveTokenIntent {
                token_id: "t-goblin".into(),
            })),
        )
        .unwrap();
        run(&mut c, "gm", end("enc-1")).unwrap();
        let back = run(&mut c, "gm", undo(gone[0].seq)).unwrap();
        let goblin = stored(&c, "t-goblin");
        assert_eq!(goblin.conditions, ["blinded"]);
        assert!(goblin.condition_timers.is_empty());
        // The event the clients get shows the same token.
        let Some(event::Kind::TokenUpserted(u)) = back[0].kind.as_ref() else {
            panic!("{:?}", back[0].kind);
        };
        assert_eq!(u.token.as_ref(), Some(goblin));
    }

    #[test]
    fn undoing_set_conditions_after_the_encounter_ended_drops_the_orphan_timer() {
        let mut c = world();
        running(&mut c);
        timed(&mut c, "t-goblin", "blinded");
        let cleared = run(&mut c, "gm", clear_blinded()).unwrap();
        assert!(stored(&c, "t-goblin").conditions.is_empty());
        run(&mut c, "gm", end("enc-1")).unwrap();
        let back = run(&mut c, "gm", undo(cleared[0].seq)).unwrap();
        let goblin = stored(&c, "t-goblin");
        assert_eq!(goblin.conditions, ["blinded"]);
        assert!(goblin.condition_timers.is_empty());
        let Some(event::Kind::TokenUpserted(u)) = back[0].kind.as_ref() else {
            panic!("{:?}", back[0].kind);
        };
        assert_eq!(u.token.as_ref(), Some(goblin));
    }

    #[test]
    fn undo_keeps_a_timer_whose_encounter_is_still_running() {
        let mut c = world();
        running(&mut c);
        timed(&mut c, "t-goblin", "blinded");
        let cleared = run(&mut c, "gm", clear_blinded()).unwrap();
        run(&mut c, "gm", undo(cleared[0].seq)).unwrap();
        assert_eq!(stored(&c, "t-goblin").condition_timers.len(), 1);
    }

    // -------------------------------------------------- 4: validate_import

    fn good() -> Creature {
        Creature {
            name: "Wolf".into(),
            hp_current: 7,
            hp_max: 9,
            armor_class: 13,
            proficiency_bonus: 2,
            passive_perception: 13,
            speed_feet: 40.0,
            scores: Some(pb::AbilityScores {
                strength: 12,
                dexterity: 15,
                constitution: 12,
                intelligence: 3,
                wisdom: 12,
                charisma: 6,
            }),
            resources: vec![pb::Resource {
                key: "uses".into(),
                label: "uses".into(),
                current: 1,
                max: 2,
            }],
            abilities: vec![ability("bite", vec![attack_step("2d6+3")])],
            conditions: vec!["prone".into()],
            condition_immunities: vec!["poisoned".into()],
            provenance: Some(pb::Provenance {
                source: "adventurers-anvil".into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn hex() -> String {
        "ab".repeat(32)
    }

    fn asset_ref(url: &str, asset_id: &str) -> pb::AssetRef {
        pb::AssetRef {
            asset_id: asset_id.into(),
            url: url.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_complete_creature_passes_validation() {
        assert!(validate_import(&good()).is_ok());
        let mut c = good();
        c.portrait = Some(asset_ref(
            &format!("https://api.example.test/assets/{}.png", hex()),
            &hex(),
        ));
        c.passive_perception = 0;
        assert!(validate_import(&c).is_ok());
        c.portrait = Some(asset_ref(&format!("/assets/{}.webp", hex()), ""));
        assert!(validate_import(&c).is_ok());
        c.portrait = Some(pb::AssetRef::default());
        assert!(validate_import(&c).is_ok());
    }

    #[test]
    fn every_import_check_refuses_with_bad_creature_naming_the_field() {
        let edit = |f: &dyn Fn(&mut Creature)| {
            let mut c = good();
            f(&mut c);
            c
        };
        fn tg(c: &mut Creature) -> &mut pb::Targeting {
            c.abilities[0].targeting.as_mut().unwrap()
        }
        let many_ids = || {
            (0..=MAX_CONDITIONS)
                .map(|n| format!("c{n}"))
                .collect::<Vec<_>>()
        };
        let parts = |n: usize| {
            vec![pb::EffectStep {
                step: Some(pb::effect_step::Step::Flat(pb::FlatStep {
                    damage: (0..n).map(|_| dmg("1d4")).collect(),
                    healing_dice: String::new(),
                })),
            }]
        };
        let portrait = |url: &str, id: &str| {
            let r = asset_ref(url, id);
            edit(&move |c| c.portrait = Some(r.clone()))
        };
        // (text the message must contain, what is wrong, the creature)
        let cases: Vec<(&str, &str, Creature)> = vec![
            ("speed_feet", "NaN", edit(&|c| c.speed_feet = f32::NAN)),
            ("speed_feet", "inf", edit(&|c| c.speed_feet = f32::INFINITY)),
            ("speed_feet", "negative", edit(&|c| c.speed_feet = -5.0)),
            (
                "fly_speed_feet",
                "NaN",
                edit(&|c| c.fly_speed_feet = f32::NAN),
            ),
            (
                "fly_speed_feet",
                "negative",
                edit(&|c| c.fly_speed_feet = -1.0),
            ),
            (
                "swim_speed_feet",
                "-inf",
                edit(&|c| c.swim_speed_feet = f32::NEG_INFINITY),
            ),
            (
                "climb_speed_feet",
                "huge",
                edit(&|c| c.climb_speed_feet = 1e9),
            ),
            (
                "burrow_speed_feet",
                "NaN",
                edit(&|c| c.burrow_speed_feet = f32::NAN),
            ),
            ("range_feet", "NaN", edit(&|c| tg(c).range_feet = f32::NAN)),
            (
                "long_range_feet",
                "negative",
                edit(&|c| tg(c).long_range_feet = -1.0),
            ),
            (
                "size_feet",
                "inf",
                edit(&|c| tg(c).size_feet = f32::INFINITY),
            ),
            ("width_feet", "negative", edit(&|c| tg(c).width_feet = -1.0)),
            ("armor_class", "negative", edit(&|c| c.armor_class = -50)),
            (
                "armor_class",
                "too high",
                edit(&|c| c.armor_class = MAX_ARMOR_CLASS + 1),
            ),
            (
                "strength",
                "zero",
                edit(&|c| c.scores.as_mut().unwrap().strength = 0),
            ),
            (
                "dexterity",
                "31",
                edit(&|c| c.scores.as_mut().unwrap().dexterity = 31),
            ),
            (
                "constitution",
                "min",
                edit(&|c| c.scores.as_mut().unwrap().constitution = i32::MIN),
            ),
            (
                "intelligence",
                "max",
                edit(&|c| c.scores.as_mut().unwrap().intelligence = i32::MAX),
            ),
            (
                "wisdom",
                "negative",
                edit(&|c| c.scores.as_mut().unwrap().wisdom = -3),
            ),
            (
                "charisma",
                "zero",
                edit(&|c| c.scores.as_mut().unwrap().charisma = 0),
            ),
            (
                "proficiency_bonus",
                "negative",
                edit(&|c| c.proficiency_bonus = -1),
            ),
            (
                "proficiency_bonus",
                "max",
                edit(&|c| c.proficiency_bonus = i32::MAX),
            ),
            (
                "proficiency_bonus",
                "too high",
                edit(&|c| c.proficiency_bonus = MAX_PROFICIENCY_BONUS + 1),
            ),
            (
                "passive_perception",
                "negative",
                edit(&|c| c.passive_perception = -1),
            ),
            (
                "passive_perception",
                "too high",
                edit(&|c| c.passive_perception = MAX_PASSIVE_PERCEPTION + 1),
            ),
            ("hp_temp", "max", edit(&|c| c.hp_temp = i32::MAX)),
            (
                "hp_temp",
                "over cap",
                edit(&|c| c.hp_temp = MAX_TEMP_HP + 1),
            ),
            ("hp_temp", "negative", edit(&|c| c.hp_temp = -1)),
            (
                "min_roll",
                "1",
                edit(&|c| c.abilities[0].recharge = Some(pb::Recharge { min_roll: 1 })),
            ),
            (
                "min_roll",
                "7",
                edit(&|c| c.abilities[0].recharge = Some(pb::Recharge { min_roll: 7 })),
            ),
            (
                "min_roll",
                "0",
                edit(&|c| c.abilities[0].recharge = Some(pb::Recharge { min_roll: 0 })),
            ),
            (
                "ability_id",
                "empty",
                edit(&|c| c.abilities[0].ability_id.clear()),
            ),
            (
                "ability_id",
                "duplicate",
                edit(&|c| {
                    let again = c.abilities[0].clone();
                    c.abilities.push(again);
                }),
            ),
            (
                "resource",
                "empty key",
                edit(&|c| c.resources[0].key.clear()),
            ),
            (
                "resource",
                "duplicate key",
                edit(&|c| {
                    let again = c.resources[0].clone();
                    c.resources.push(again);
                }),
            ),
            (
                "resource",
                "current over max",
                edit(&|c| c.resources[0].current = 3),
            ),
            (
                "resource",
                "negative current",
                edit(&|c| c.resources[0].current = -1),
            ),
            (
                "resource",
                "negative max",
                edit(&|c| {
                    c.resources[0].current = 0;
                    c.resources[0].max = -1
                }),
            ),
            (
                "conditions",
                "not an id",
                edit(&|c| c.conditions = vec!["Blinded".into()]),
            ),
            (
                "conditions",
                "empty id",
                edit(&|c| c.conditions = vec![String::new()]),
            ),
            (
                "conditions",
                "too many",
                edit(&|c| c.conditions = many_ids()),
            ),
            (
                "condition_immunities",
                "not an id",
                edit(&|c| c.condition_immunities = vec!["has space".into()]),
            ),
            (
                "condition_immunities",
                "too many",
                edit(&|c| c.condition_immunities = many_ids()),
            ),
            (
                "effect_id",
                "capital",
                edit(&|c| c.abilities[0].steps.push(effect_step("Blinded"))),
            ),
            (
                "effect_id",
                "too long",
                edit(&|c| c.abilities[0].steps.push(effect_step(&"a".repeat(200)))),
            ),
            (
                "effect_id",
                "empty",
                edit(&|c| c.abilities[0].steps.push(effect_step(""))),
            ),
            (
                "steps",
                "too many",
                edit(&|c| {
                    c.abilities[0].steps = (0..=MAX_STEPS_PER_ABILITY)
                        .map(|_| attack_step("1d4"))
                        .collect()
                }),
            ),
            (
                "damage parts",
                "too many",
                edit(&|c| c.abilities[0].steps = parts(MAX_DAMAGE_PARTS_PER_STEP + 1)),
            ),
            (
                "doubled",
                "100d100",
                edit(&|c| c.abilities[0].steps = vec![attack_step("100d100")]),
            ),
            (
                "doubled",
                "51d6",
                edit(&|c| c.abilities[0].steps = vec![attack_step("51d6")]),
            ),
            (
                "portrait",
                "javascript",
                portrait("javascript:alert(1)", ""),
            ),
            (
                "portrait",
                "data url",
                portrait("data:image/png;base64,AAAA", ""),
            ),
            (
                "portrait",
                "foreign path",
                portrait("https://evil.example/x.png", ""),
            ),
            (
                "portrait",
                "short hex",
                portrait("https://h.test/assets/abc.png", ""),
            ),
            (
                "portrait",
                "bad extension",
                portrait(&format!("https://h.test/assets/{}.svg", hex()), ""),
            ),
            (
                "portrait",
                "id mismatch",
                portrait(
                    &format!("https://h.test/assets/{}.png", hex()),
                    &"cd".repeat(32),
                ),
            ),
            ("portrait", "id without url", portrait("", &hex())),
        ];
        for (field, what, creature) in cases {
            let err = validate_import(&creature).expect_err(what);
            assert_eq!(err.code, "bad_creature", "{field} / {what}");
            assert!(
                err.message.contains(field),
                "{field} / {what}: message {:?} does not name the field",
                err.message
            );
        }
    }

    #[test]
    fn a_critical_safe_attack_and_big_non_attack_dice_pass() {
        // 50d6 doubles to exactly 100 dice; a flat step is never doubled.
        let mut c = good();
        c.abilities[0].steps = vec![attack_step("50d6")];
        assert!(validate_import(&c).is_ok());
        c.abilities[0].steps = vec![pb::EffectStep {
            step: Some(pb::effect_step::Step::Flat(pb::FlatStep {
                damage: vec![dmg("100d6")],
                healing_dice: String::new(),
            })),
        }];
        assert!(validate_import(&c).is_ok());
    }

    #[test]
    fn a_bad_import_leaves_the_campaign_alone() {
        let mut c = world();
        let before = (c.seq, c.creatures.clone(), c.log.len(), c.groups.len());
        let mut creature = good();
        creature.abilities[0].steps.push(effect_step("Blinded"));
        let err = c
            .import_creature("gm", creature, Vec::new(), 5_000, &mut SequentialIds::new())
            .expect_err("bad effect id");
        assert_eq!(err.code, "bad_creature");
        assert_eq!(
            (c.seq, c.creatures.clone(), c.log.len(), c.groups.len()),
            before
        );
    }

    // ------------------------------------------------- 5: conditions cap

    #[test]
    fn forty_conditions_from_one_ability_keep_32_and_warn() {
        let mut c = world();
        let events = run(&mut c, "alice", use_ab("curse", &["t-goblin"])).unwrap();
        let capped = warnings_of(&events)
            .iter()
            .filter(|w| w.code == "too_many_conditions")
            .count();
        assert_eq!(capped, 1);
        assert_eq!(stored(&c, "t-goblin").conditions.len(), MAX_CONDITIONS);
    }

    // ----------------------------------------- 6: set_conditions lengths

    #[test]
    fn set_conditions_checks_the_list_lengths_first() {
        let mut c = world();
        let ids = |n: usize| (0..n).map(|i| format!("c{i}")).collect::<Vec<_>>();
        let set = |token: &str, add: Vec<String>, remove: Vec<String>| {
            intent_of(intent::Kind::SetConditions(pb::SetConditionsIntent {
                token_id: token.into(),
                add,
                remove,
            }))
        };
        refuse(
            &mut c,
            "gm",
            set("t-goblin", ids(100), vec![]),
            "too_many_conditions",
        );
        // Before the per-entry checks: junk ids and a missing token are not
        // looked at once the lists are too long.
        refuse(
            &mut c,
            "gm",
            set(
                "t-nobody",
                vec!["Bad Id".into(); 2 * MAX_CONDITIONS],
                vec!["x".into()],
            ),
            "too_many_conditions",
        );
        refuse(
            &mut c,
            "gm",
            set("t-goblin", ids(40), ids(2 * MAX_CONDITIONS)),
            "too_many_conditions",
        );
        // A player still gets not_permitted first.
        refuse(
            &mut c,
            "alice",
            set("t-goblin", ids(100), vec![]),
            "not_permitted",
        );
        // At the limit the old checks decide: 32 adds fit.
        run(&mut c, "gm", set("t-goblin", ids(MAX_CONDITIONS), vec![])).unwrap();
    }
}

// ------------------------------------------- per-token state (#134, ADR 0016)

/// The Creature is the template; each token holds its own resources and its
/// own spent recharge abilities.
mod per_token_state {
    use super::*;
    use tt_contracts::v1 as pb;
    use tt_contracts::v1::{Ability, EffectStep, Provenance, Recharge, Resource, Snapshot};

    fn attack_ability(id: &str, resource: Option<(&str, i32)>, recharge: Option<u32>) -> Ability {
        Ability {
            ability_id: id.into(),
            name: id.into(),
            targeting: Some(pb::Targeting {
                shape: pb::TargetShape::Creatures as i32,
                range_feet: 30.0,
                max_targets: 1,
                ..Default::default()
            }),
            steps: vec![EffectStep {
                step: Some(pb::effect_step::Step::Attack(pb::AttackStep {
                    to_hit_bonus: 5,
                    damage: vec![pb::DamagePart {
                        dice: "1d8+3".into(),
                        r#type: pb::DamageType::Slashing as i32,
                    }],
                })),
            }],
            resource_key: resource.map_or(String::new(), |r| r.0.into()),
            resource_amount: resource.map_or(0, |r| r.1),
            recharge: recharge.map(|min_roll| Recharge { min_roll }),
            ..Default::default()
        }
    }

    fn pool(key: &str, current: i32, max: i32) -> Resource {
        Resource {
            key: key.into(),
            label: key.into(),
            current,
            max,
        }
    }

    /// The test campaign with a "c-gob" sheet (recharge `breath`, 5+) and a
    /// "c-caster" sheet (two slots, `bolt` spends one), plus a shared id
    /// source so several tokens can be created.
    fn world() -> (Campaign, SequentialIds) {
        let mut c = campaign();
        let mut gob = creature("c-gob", "");
        gob.abilities = vec![attack_ability("breath", None, Some(5))];
        let mut caster = creature("c-caster", "alice");
        caster.resources = vec![pool("slots", 2, 2)];
        caster.abilities = vec![attack_ability("bolt", Some(("slots", 1)), None)];
        c.creatures.push(gob);
        c.creatures.push(caster);
        (c, SequentialIds::new())
    }

    fn step(
        c: &mut Campaign,
        who: &str,
        i: Intent,
        ids: &mut SequentialIds,
    ) -> Result<Vec<Event>, Rejection> {
        c.apply(who, i, 1_000, &mut Scripted::new(&[14, 3]), ids)
    }

    /// A token of `creature` made with CreateTokenIntent; returns its id.
    fn place(
        c: &mut Campaign,
        ids: &mut SequentialIds,
        creature: &str,
        controllers: &[&str],
        x: f32,
    ) -> String {
        let i = intent_of(intent::Kind::CreateToken(pb::CreateTokenIntent {
            scene_id: "s1".into(),
            creature_id: creature.into(),
            position: Some(p(x, 105.0)),
            controller_user_ids: controllers.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }));
        let events = step(c, "gm", i, ids).unwrap();
        match events[0].kind.as_ref() {
            Some(event::Kind::TokenUpserted(u)) => u.token.as_ref().unwrap().token_id.clone(),
            other => panic!("{other:?}"),
        }
    }

    fn use_ab(source: &str, ability: &str, target: &str) -> Intent {
        intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
            source_token_id: source.into(),
            ability_id: ability.into(),
            target_token_ids: vec![target.into()],
            ..Default::default()
        }))
    }

    fn tok<'a>(c: &'a Campaign, id: &str) -> &'a Token {
        c.tokens.iter().find(|t| t.token_id == id).expect("token")
    }

    fn warning_codes(events: &[Event]) -> Vec<String> {
        match events[0].kind.as_ref() {
            Some(event::Kind::ResolutionUpdated(u)) => u
                .resolution
                .as_ref()
                .unwrap()
                .warnings
                .iter()
                .map(|w| w.code.clone())
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    fn sheet<'a>(c: &'a Campaign, id: &str) -> &'a Creature {
        c.creatures.iter().find(|x| x.creature_id == id).unwrap()
    }

    fn undo_of(seq: u64) -> Intent {
        intent_of(intent::Kind::Undo(pb::UndoIntent { event_seq: seq }))
    }

    fn has_creature_event(events: &[Event]) -> bool {
        events
            .iter()
            .any(|e| matches!(e.kind, Some(event::Kind::CreatureUpserted(_))))
    }

    #[test]
    fn three_goblins_from_one_sheet_recharge_on_their_own() {
        let (mut c, mut ids) = world();
        let g: Vec<String> = [175.0, 245.0, 315.0]
            .iter()
            .map(|x| place(&mut c, &mut ids, "c-gob", &[], *x))
            .collect();
        let template = sheet(&c, "c-gob").clone();
        assert!(g
            .iter()
            .all(|id| tok(&c, id).recharge_spent_ability_ids.is_empty()));

        let first = step(&mut c, "gm", use_ab(&g[0], "breath", "t-alice"), &mut ids).unwrap();
        assert!(!warning_codes(&first).contains(&"ability_recharging".to_string()));
        assert_eq!(tok(&c, &g[0]).recharge_spent_ability_ids, ["breath"]);
        assert!(tok(&c, &g[1]).recharge_spent_ability_ids.is_empty());
        assert_eq!(sheet(&c, "c-gob"), &template, "the creature is not changed");
        assert!(!has_creature_event(&first));

        // Only the spent token reports ability_recharging.
        let again = step(&mut c, "gm", use_ab(&g[0], "breath", "t-alice"), &mut ids).unwrap();
        assert!(warning_codes(&again).contains(&"ability_recharging".to_string()));
        for other in &g[1..] {
            let ok = step(&mut c, "gm", use_ab(other, "breath", "t-alice"), &mut ids).unwrap();
            assert!(!warning_codes(&ok).contains(&"ability_recharging".to_string()));
        }
        assert_eq!(sheet(&c, "c-gob"), &template);
    }

    #[test]
    fn the_recharge_roll_happens_only_at_the_spent_tokens_own_turn() {
        let (mut c, mut ids) = world();
        let g: Vec<String> = [175.0, 245.0, 315.0]
            .iter()
            .map(|x| place(&mut c, &mut ids, "c-gob", &[], *x))
            .collect();
        step(&mut c, "gm", use_ab(&g[1], "breath", "t-alice"), &mut ids).unwrap();
        c.encounters.push(Encounter {
            encounter_id: "enc-1".into(),
            scene_id: "s1".into(),
            round: 1,
            turn_index: 0,
            combatants: g
                .iter()
                .enumerate()
                .map(|(i, t)| Combatant {
                    token_id: t.clone(),
                    initiative: 20 - i as i32,
                    order: i as u32,
                    ..Default::default()
                })
                .collect(),
        });
        let end = |c: &mut Campaign, ids: &mut SequentialIds, die: u64| {
            let i = intent_of(intent::Kind::EndTurn(pb::EndTurnIntent {
                encounter_id: "enc-1".into(),
            }));
            c.apply("gm", i, 1_000, &mut Scripted::new(&[die]), ids)
                .unwrap()
        };
        let rolls = |events: &[Event]| {
            events
                .iter()
                .filter(|e| matches!(e.kind, Some(event::Kind::DiceRolled(_))))
                .count()
        };
        // Goblin 0 ends: goblin 1's turn starts. Its breath is spent; the die
        // shows 3 against 5, so it stays spent.
        let events = end(&mut c, &mut ids, 2);
        assert_eq!(rolls(&events), 1);
        assert_eq!(tok(&c, &g[1]).recharge_spent_ability_ids, ["breath"]);
        // Goblin 2's turn: nothing spent there, no roll.
        let events = end(&mut c, &mut ids, 5);
        assert_eq!(rolls(&events), 0);
        // Goblin 0's turn (round 2): no roll either.
        let events = end(&mut c, &mut ids, 5);
        assert_eq!(rolls(&events), 0);
        // Goblin 1 again: the die shows 6, it recharges, and only that token
        // changes.
        let events = end(&mut c, &mut ids, 5);
        assert_eq!(rolls(&events), 1);
        assert!(tok(&c, &g[1]).recharge_spent_ability_ids.is_empty());
        let upserts: Vec<&Token> = events
            .iter()
            .filter_map(|e| match e.kind.as_ref() {
                Some(event::Kind::TokenUpserted(u)) => u.token.as_ref(),
                _ => None,
            })
            .collect();
        assert_eq!(upserts.len(), 1);
        assert_eq!(upserts[0].token_id, g[1]);
        assert!(!has_creature_event(&events));
    }

    #[test]
    fn spell_slots_are_spent_per_token() {
        let (mut c, mut ids) = world();
        let a = place(&mut c, &mut ids, "c-caster", &["alice"], 175.0);
        let b = place(&mut c, &mut ids, "c-caster", &["bob"], 245.0);
        assert_eq!(tok(&c, &a).resources, tok(&c, &b).resources);
        assert_eq!(tok(&c, &a).resources[0].current, 2);
        step(&mut c, "alice", use_ab(&a, "bolt", "t-goblin"), &mut ids).unwrap();
        assert_eq!(tok(&c, &a).resources[0].current, 1);
        assert_eq!(tok(&c, &b).resources[0].current, 2, "the other caster");
        assert_eq!(sheet(&c, "c-caster").resources[0].current, 2, "template");
        // Bob's token has its own two slots; running dry warns only for it.
        step(&mut c, "bob", use_ab(&b, "bolt", "t-goblin"), &mut ids).unwrap();
        step(&mut c, "bob", use_ab(&b, "bolt", "t-goblin"), &mut ids).unwrap();
        let dry = step(&mut c, "bob", use_ab(&b, "bolt", "t-goblin"), &mut ids).unwrap();
        assert!(warning_codes(&dry).contains(&"not_enough_resource".to_string()));
        assert_eq!(tok(&c, &b).resources[0].current, 0);
        assert_eq!(tok(&c, &a).resources[0].current, 1);
    }

    #[test]
    fn undo_restores_that_tokens_state_only() {
        let (mut c, mut ids) = world();
        let g: Vec<String> = [175.0, 245.0]
            .iter()
            .map(|x| place(&mut c, &mut ids, "c-gob", &[], *x))
            .collect();
        let template = sheet(&c, "c-gob").clone();
        let first = step(&mut c, "gm", use_ab(&g[0], "breath", "t-alice"), &mut ids).unwrap();
        // The second goblin hits another target, so the later group shares
        // nothing with the first.
        step(&mut c, "gm", use_ab(&g[1], "breath", "t-goblin"), &mut ids).unwrap();
        let g1_after = tok(&c, &g[1]).clone();
        let undone = step(&mut c, "gm", undo_of(first[0].seq), &mut ids).unwrap();
        assert!(tok(&c, &g[0]).recharge_spent_ability_ids.is_empty());
        assert_eq!(tok(&c, &g[1]), &g1_after, "the other goblin stays spent");
        assert_eq!(g1_after.recharge_spent_ability_ids, ["breath"]);
        assert_eq!(sheet(&c, "c-gob"), &template, "nothing on the creature");
        assert!(!has_creature_event(&undone));

        // A later use that spends the same token's slot blocks undoing the
        // earlier one.
        let (mut c, mut ids) = world();
        let a = place(&mut c, &mut ids, "c-caster", &["alice"], 175.0);
        let first = step(&mut c, "alice", use_ab(&a, "bolt", "t-alice"), &mut ids).unwrap();
        step(&mut c, "alice", use_ab(&a, "bolt", "t-goblin"), &mut ids).unwrap();
        let r = step(&mut c, "gm", undo_of(first[0].seq), &mut ids);
        assert_eq!(code(r), "undo_blocked");
    }

    #[test]
    fn players_see_a_tokens_pools_only_if_they_control_it() {
        let (mut c, mut ids) = world();
        let a = place(&mut c, &mut ids, "c-caster", &["alice"], 175.0);
        let b = place(&mut c, &mut ids, "c-caster", &["bob"], 245.0);
        let g = place(&mut c, &mut ids, "c-gob", &[], 315.0);
        step(&mut c, "gm", use_ab(&g, "breath", "t-alice"), &mut ids).unwrap();
        let seen = |who: &str| -> Vec<(String, usize, usize)> {
            c.snapshot_for(&viewer(&c, who))
                .tokens
                .iter()
                .filter(|t| [&a, &b, &g].contains(&&t.token_id))
                .map(|t| {
                    (
                        t.token_id.clone(),
                        t.resources.len(),
                        t.recharge_spent_ability_ids.len(),
                    )
                })
                .collect()
        };
        let row = |id: &String, pools: usize, spent: usize| (id.clone(), pools, spent);
        assert_eq!(seen("gm"), [row(&a, 1, 0), row(&b, 1, 0), row(&g, 0, 1)]);
        assert_eq!(seen("alice"), [row(&a, 1, 0), row(&b, 0, 0), row(&g, 0, 0)]);
        assert_eq!(seen("bob"), [row(&a, 0, 0), row(&b, 1, 0), row(&g, 0, 0)]);
        assert!(seen("spec").iter().all(|t| t.1 == 0 && t.2 == 0));
        // The same rule on an event.
        let used = step(&mut c, "alice", use_ab(&a, "bolt", "t-goblin"), &mut ids).unwrap();
        let ev = used
            .iter()
            .find(|e| match e.kind.as_ref() {
                Some(event::Kind::TokenUpserted(u)) => {
                    u.token.as_ref().is_some_and(|t| t.token_id == a)
                }
                _ => false,
            })
            .unwrap();
        let pools = |who: &str| match c.event_for(ev, &viewer(&c, who)).unwrap().kind {
            Some(event::Kind::TokenUpserted(u)) => u.token.unwrap().resources.len(),
            other => panic!("{other:?}"),
        };
        assert_eq!((pools("gm"), pools("alice"), pools("bob")), (1, 1, 0));
    }

    #[test]
    fn re_import_reconciles_live_state_with_the_new_sheet() {
        let mut c = campaign();
        let mut ids = SequentialIds::new();
        let sheet_v1 = {
            let mut s = creature("x", "");
            s.provenance = Some(Provenance {
                source: "adventurers-anvil".into(),
                external_id: "monk".into(),
                ..Default::default()
            });
            s.resources = vec![pool("slots", 4, 4), pool("ki", 3, 3)];
            s.abilities = vec![
                attack_ability("flurry", None, Some(5)),
                attack_ability("gone", None, Some(6)),
            ];
            s
        };
        let out = c
            .import_creature("gm", sheet_v1.clone(), Vec::new(), 5_000, &mut ids)
            .unwrap();
        assert!(out.token_events.is_empty());
        let id = out.creature.creature_id.clone();
        let t = place(&mut c, &mut ids, &id, &[], 175.0);
        assert_eq!(tok(&c, &t).resources.len(), 2);
        // Spend: slots 4 -> 3, ki 3 -> 1; both abilities spent.
        {
            let token = c.tokens.iter_mut().find(|x| x.token_id == t).unwrap();
            token.resources[0].current = 3;
            token.resources[1].current = 1;
            token.recharge_spent_ability_ids = vec!["flurry".into(), "gone".into()];
        }
        let untouched = place(&mut c, &mut ids, "c-goblin", &[], 245.0);
        let untouched_before = tok(&c, &untouched).clone();

        let mut sheet_v2 = sheet_v1;
        sheet_v2.resources = vec![pool("slots", 2, 2), pool("rage", 3, 3)];
        sheet_v2.abilities = vec![attack_ability("flurry", None, Some(5))];
        let out = c
            .import_creature("gm", sheet_v2, Vec::new(), 6_000, &mut ids)
            .unwrap();
        assert!(out.replaced);
        assert_eq!(out.token_events.len(), 1);
        let ev = &out.token_events[0];
        assert_eq!(ev.seq, out.event.seq + 1);
        let token = tok(&c, &t);
        let Some(event::Kind::TokenUpserted(u)) = ev.kind.as_ref() else {
            panic!("expected TokenUpserted, got {:?}", ev.kind);
        };
        assert_eq!(u.token.as_ref(), Some(token));
        let pools: Vec<(&str, i32, i32)> = token
            .resources
            .iter()
            .map(|r| (r.key.as_str(), r.current, r.max))
            .collect();
        // slots: clamped 3 -> 2; ki dropped; rage is new and starts full.
        assert_eq!(pools, [("slots", 2, 2), ("rage", 3, 3)]);
        assert_eq!(token.recharge_spent_ability_ids, ["flurry"]);
        assert_eq!(tok(&c, &untouched), &untouched_before);
        let g = c.groups.last().unwrap();
        assert_eq!(g.changed_token_ids, std::slice::from_ref(&t));
        assert_eq!((g.first_seq, g.last_seq), (out.event.seq, ev.seq));
        // Importing the same sheet again changes no token.
        let same = sheet(&c, &id).clone();
        let again = c
            .import_creature("gm", same, Vec::new(), 7_000, &mut ids)
            .unwrap();
        assert!(again.token_events.is_empty());
    }

    #[test]
    fn seed_tokens_get_their_state_filled_at_load() {
        let mut caster = creature("c-caster", "");
        caster.resources = vec![pool("slots", 3, 3)];
        caster.abilities = vec![attack_ability("bolt", Some(("slots", 1)), Some(5))];
        let mut linked = token("t-1", "c-caster", &[], false, 105.0);
        linked.recharge_spent_ability_ids = vec!["bolt".into(), "nope".into()];
        let props = token("t-prop", "", &[], false, 175.0);
        let c = Campaign::from_snapshot(Snapshot {
            scenes: vec![scene("s1", 70.0, 5.0)],
            tokens: vec![linked, props.clone()],
            creatures: vec![caster],
            ..Default::default()
        });
        let t = tok(&c, "t-1");
        assert_eq!(t.resources.len(), 1);
        assert_eq!((t.resources[0].current, t.resources[0].max), (3, 3));
        assert_eq!(t.recharge_spent_ability_ids, ["bolt"]);
        assert!(tok(&c, "t-prop").resources.is_empty());
        assert_eq!(tok(&c, "t-prop").hp_max, props.hp_max);
    }
}

// ------------------------------------------------- history and replay (#126)

/// seq 1 chat, 2 public roll, 3 GM_ONLY roll, 4 chat.
fn campaign_with_chat_log() -> Campaign {
    let mut c = campaign();
    run(&mut c, "gm", chat("one")).unwrap();
    run(
        &mut c,
        "gm",
        roll("1d20", RollMode::Normal, RollVisibility::Public, "a"),
    )
    .unwrap();
    run(
        &mut c,
        "gm",
        roll("1d20", RollMode::Normal, RollVisibility::GmOnly, "b"),
    )
    .unwrap();
    run(&mut c, "gm", chat("two")).unwrap();
    c
}

fn seqs(events: &[Event]) -> Vec<u64> {
    events.iter().map(|e| e.seq).collect()
}

#[test]
fn history_is_filtered_like_live_events_and_capped() {
    let c = campaign_with_chat_log();
    assert_eq!(seqs(&c.history_for(&viewer(&c, "gm"))), [1, 2, 3, 4]);
    assert_eq!(seqs(&c.history_for(&viewer(&c, "alice"))), [1, 2, 4]);
    assert_eq!(c.snapshot_for(&viewer(&c, "spec")).history.len(), 3);

    let mut big = campaign();
    for n in 0..(crate::view::HISTORY_LIMIT + 25) {
        run(&mut big, "gm", chat(&format!("m{n}"))).unwrap();
    }
    let h = big.history_for(&viewer(&big, "alice"));
    assert_eq!(h.len(), crate::view::HISTORY_LIMIT);
    assert_eq!(h[0].seq, 26);
    assert_eq!(h.last().unwrap().seq, big.seq);
}

#[test]
fn replay_since_gives_the_missed_events_for_that_viewer() {
    let c = campaign_with_chat_log();
    let gm = viewer(&c, "gm");
    let alice = viewer(&c, "alice");
    assert_eq!(seqs(&c.replay_since(1, &gm).unwrap()), [2, 3, 4]);
    assert_eq!(seqs(&c.replay_since(1, &alice).unwrap()), [2, 4]);
    // Caught up: nothing to send, and a resume is still right.
    assert_eq!(c.replay_since(4, &alice), Some(vec![]));
}

#[test]
fn replay_since_refuses_what_it_cannot_prove() {
    let c = campaign_with_chat_log();
    let gm = viewer(&c, "gm");
    assert_eq!(c.replay_since(0, &gm), None, "a fresh join");
    assert_eq!(c.replay_since(5, &gm), None, "ahead of the server");

    // A log that no longer holds the start (a future bounded log).
    let mut trimmed = c.clone();
    trimmed.log.drain(..2);
    assert_eq!(trimmed.replay_since(1, &gm), None);
    assert_eq!(seqs(&trimmed.replay_since(2, &gm).unwrap()), [3, 4]);

    // A seeded campaign starts above 0 with an empty log.
    let mut seeded = campaign();
    seeded.seq = 10;
    assert_eq!(seeded.replay_since(5, &gm), None);
    assert_eq!(seeded.replay_since(10, &gm), Some(vec![]));
}

// ------------------------------------------- spell levels (#210, ADR 0020)

mod spell_levels {
    use super::*;
    use tt_contracts::v1 as pb;
    use tt_contracts::v1::{Ability, EffectStep, Resource};

    fn save_spell(id: &str, spell_level: u32, key: &str, max: u32, extra: u32) -> Ability {
        Ability {
            ability_id: id.into(),
            name: id.into(),
            targeting: Some(pb::Targeting {
                shape: pb::TargetShape::Creatures as i32,
                range_feet: 60.0,
                max_targets: max,
                extra_targets_per_slot_level: extra,
                ..Default::default()
            }),
            steps: vec![EffectStep {
                step: Some(pb::effect_step::Step::Save(pb::SaveStep {
                    ability: pb::AbilityScore::Wisdom as i32,
                    dc: 13,
                    damage: Vec::new(),
                    half_on_success: false,
                })),
            }],
            resource_key: key.into(),
            resource_amount: 1,
            spell_level,
            ..Default::default()
        }
    }

    fn attack(bonus: i32) -> EffectStep {
        EffectStep {
            step: Some(pb::effect_step::Step::Attack(pb::AttackStep {
                to_hit_bonus: bonus,
                damage: vec![pb::DamagePart {
                    dice: "1d6".into(),
                    r#type: pb::DamageType::Fire as i32,
                }],
            })),
        }
    }

    fn pool(key: &str, current: i32) -> Resource {
        Resource {
            key: key.into(),
            label: key.into(),
            current,
            max: 1,
        }
    }

    /// Alice's sheet: `hold` (level 2 from pact_slot_2, 1 target +1 per
    /// level), `charm` (level 1 from pact_slot_2, the same), `boost` (level
    /// 1 from spell_slot_1, 1 target +1 per level), `rays` (a level 2
    /// multiattack), `mm` (a slot spell with no spell level, 1 target) and
    /// one of each pool. t-bob is a second visible target.
    fn world() -> Campaign {
        let mut c = campaign();
        c.tokens
            .push(token("t-bob", "c-bob", &["bob"], false, 245.0));
        let alice = c
            .creatures
            .iter_mut()
            .find(|x| x.creature_id == "c-alice")
            .expect("c-alice");
        let mut rays = save_spell("rays", 2, "spell_slot_2", 3, 0);
        rays.steps = vec![attack(5), attack(5)];
        alice.abilities = vec![
            save_spell("hold", 2, "pact_slot_2", 1, 1),
            save_spell("charm", 1, "pact_slot_2", 1, 1),
            save_spell("boost", 1, "spell_slot_1", 1, 1),
            rays,
            save_spell("mm", 0, "spell_slot_1", 1, 0),
        ];
        alice.resources = vec![
            pool("spell_slot_1", 1),
            pool("spell_slot_2", 1),
            pool("pact_slot_2", 1),
        ];
        live(&mut c);
        c
    }

    fn cast(ability: &str, targets: &[&str], slot_level: u32) -> Intent {
        intent_of(intent::Kind::UseAbility(pb::UseAbilityIntent {
            source_token_id: "t-alice".into(),
            ability_id: ability.into(),
            target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
            slot_level,
            ..Default::default()
        }))
    }

    fn slot(c: &Campaign, key: &str) -> i32 {
        let t = c.tokens.iter().find(|t| t.token_id == "t-alice").unwrap();
        t.resources.iter().find(|r| r.key == key).unwrap().current
    }

    fn set_slot(c: &mut Campaign, key: &str, current: i32) {
        let t = c.tokens.iter_mut().find(|t| t.token_id == "t-alice");
        let t = t.unwrap();
        t.resources
            .iter_mut()
            .find(|r| r.key == key)
            .unwrap()
            .current = current;
    }

    /// Refused with `expect`, with nothing rolled, logged or changed.
    fn refuse(c: &mut Campaign, actor: &str, i: Intent, expect: &str) {
        let (seq, log, tokens) = (c.seq, c.log.len(), c.tokens.clone());
        let mut rng = Scripted::new(&[10]);
        let r = run_with(c, actor, i, &mut rng);
        assert_eq!(code(r), expect);
        assert_eq!(rng.i, 0, "nothing rolled");
        assert_untouched(c, seq, log, &tokens);
    }

    fn warnings(events: &[Event]) -> Vec<String> {
        match events[0].kind.as_ref() {
            Some(event::Kind::ResolutionUpdated(u)) => u
                .resolution
                .as_ref()
                .unwrap()
                .warnings
                .iter()
                .map(|w| w.code.clone())
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    fn outcomes(events: &[Event]) -> usize {
        match events[0].kind.as_ref() {
            Some(event::Kind::ResolutionUpdated(u)) => {
                u.resolution.as_ref().unwrap().outcomes.len()
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn hold_person_with_two_targets_is_refused_and_one_target_resolves() {
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            cast("hold", &["t-goblin", "t-bob"], 0),
            "over_target_limit",
        );
        let events = run(&mut c, "alice", cast("hold", &["t-goblin"], 0)).unwrap();
        assert!(warnings(&events).is_empty());
        assert_eq!(slot(&c, "pact_slot_2"), 0);
    }

    #[test]
    fn the_gm_is_refused_like_a_player() {
        let mut c = world();
        refuse(
            &mut c,
            "gm",
            cast("hold", &["t-goblin", "t-hidden"], 0),
            "over_target_limit",
        );
    }

    #[test]
    fn the_limit_is_checked_before_the_targets_are_looked_up() {
        // A player naming a hidden token learns nothing: the count alone
        // refuses it, as it would any other id.
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            cast("hold", &["t-goblin", "nobody"], 0),
            "over_target_limit",
        );
        // Within the limit, an unknown id is still unknown_target.
        refuse(
            &mut c,
            "alice",
            cast("hold", &["nobody"], 0),
            "unknown_target",
        );
    }

    #[test]
    fn charm_person_from_a_2nd_level_pact_slot_takes_two_targets() {
        let mut c = world();
        let events = run(&mut c, "alice", cast("charm", &["t-goblin", "t-bob"], 0)).unwrap();
        assert_eq!(outcomes(&events), 2);
        assert_eq!(slot(&c, "pact_slot_2"), 0);
        assert_eq!(slot(&c, "spell_slot_2"), 1, "the family's slot paid");
    }

    #[test]
    fn casting_at_level_2_raises_the_limit_and_spends_a_2nd_level_slot() {
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            cast("boost", &["t-goblin", "t-bob"], 0),
            "over_target_limit",
        );
        let events = run(&mut c, "alice", cast("boost", &["t-goblin", "t-bob"], 2)).unwrap();
        assert_eq!(outcomes(&events), 2);
        assert_eq!(slot(&c, "spell_slot_1"), 1, "not the 1st-level slot");
        assert_eq!(slot(&c, "spell_slot_2"), 0);
        assert_eq!(slot(&c, "pact_slot_2"), 1);
        // The source token's upsert carries the spent slot.
        assert!(events.iter().any(|e| matches!(
            e.kind.as_ref(),
            Some(event::Kind::TokenUpserted(u))
                if u.token.as_ref().is_some_and(|t| t.token_id == "t-alice")
        )));
    }

    #[test]
    fn a_slot_level_with_no_slot_left_is_refused() {
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            cast("boost", &["t-goblin"], 3),
            "bad_slot_level",
        );
        // At the spell's own level with that slot used up.
        set_slot(&mut c, "spell_slot_1", 0);
        refuse(
            &mut c,
            "alice",
            cast("boost", &["t-goblin"], 0),
            "bad_slot_level",
        );
        refuse(
            &mut c,
            "gm",
            cast("boost", &["t-goblin"], 1),
            "bad_slot_level",
        );
    }

    #[test]
    fn slot_levels_below_the_spell_above_9_or_on_a_non_spell_are_refused() {
        let mut c = world();
        for level in [1, 10] {
            refuse(
                &mut c,
                "alice",
                cast("hold", &["t-goblin"], level),
                "bad_slot_level",
            );
        }
        refuse(
            &mut c,
            "alice",
            cast("mm", &["t-goblin"], 1),
            "bad_slot_level",
        );
    }

    #[test]
    fn a_slot_level_refusal_comes_before_the_target_limit() {
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            cast("boost", &["t-goblin", "t-bob", "t-alice"], 3),
            "bad_slot_level",
        );
    }

    #[test]
    fn a_levelled_multiattack_keeps_extra_targets_ignored() {
        let mut c = world();
        let events = run(
            &mut c,
            "alice",
            cast("rays", &["t-goblin", "t-bob", "t-goblin"], 0),
        )
        .unwrap();
        assert_eq!(warnings(&events), ["extra_targets_ignored"]);
        assert_eq!(slot(&c, "spell_slot_2"), 0);
    }

    #[test]
    fn a_slot_spell_without_a_spell_level_keeps_its_warnings() {
        let mut c = world();
        set_slot(&mut c, "spell_slot_1", 0);
        let events = run(&mut c, "alice", cast("mm", &["t-goblin", "t-bob"], 0)).unwrap();
        assert_eq!(
            warnings(&events),
            ["not_enough_resource", "too_many_targets"]
        );
        assert_eq!(outcomes(&events), 2);
    }
}

// ------------------------------------------------------------ rate limit (#136)

mod rate {
    use crate::net::{
        RateLimiter, RateVerdict, RATE_BURST, RATE_FLOOD_REJECTIONS, RATE_FLOOD_WINDOW,
        RATE_PER_SEC,
    };
    use std::time::Duration;
    use tokio::time::Instant;

    #[test]
    fn a_burst_is_allowed_then_refused() {
        let t0 = Instant::now();
        let mut l = RateLimiter::new(t0);
        for i in 0..RATE_BURST {
            assert_eq!(l.check(t0), RateVerdict::Allow, "intent {i}");
        }
        assert_eq!(l.check(t0), RateVerdict::Reject);
    }

    #[test]
    fn tokens_refill_at_the_set_rate_and_never_beyond_the_burst() {
        let t0 = Instant::now();
        let mut l = RateLimiter::new(t0);
        for _ in 0..RATE_BURST {
            l.check(t0);
        }
        assert_eq!(l.check(t0), RateVerdict::Reject);
        // One second gives RATE_PER_SEC more, then it is empty again.
        let t1 = t0 + Duration::from_secs(1);
        for i in 0..RATE_PER_SEC {
            assert_eq!(l.check(t1), RateVerdict::Allow, "refilled {i}");
        }
        assert_eq!(l.check(t1), RateVerdict::Reject);
        // A long idle spell refills only up to the burst.
        let t2 = t1 + Duration::from_secs(3600);
        for _ in 0..RATE_BURST {
            assert_eq!(l.check(t2), RateVerdict::Allow);
        }
        assert_eq!(l.check(t2), RateVerdict::Reject);
    }

    #[test]
    fn a_steady_flood_closes_the_connection_but_a_slow_one_does_not() {
        let t0 = Instant::now();
        let mut l = RateLimiter::new(t0);
        for _ in 0..RATE_BURST {
            l.check(t0);
        }
        let mut closed_at = None;
        for i in 0..(RATE_FLOOD_REJECTIONS + 5) {
            if l.check(t0) == RateVerdict::Close {
                closed_at = Some(i);
                break;
            }
        }
        assert_eq!(closed_at, Some(RATE_FLOOD_REJECTIONS));

        // Refusals older than the window are forgotten.
        let mut l = RateLimiter::new(t0);
        for _ in 0..RATE_BURST {
            l.check(t0);
        }
        for _ in 0..RATE_FLOOD_REJECTIONS {
            assert_eq!(l.check(t0), RateVerdict::Reject);
        }
        let later = t0 + RATE_FLOOD_WINDOW + Duration::from_secs(1);
        // Drain the refilled bucket, then one more refusal is just a refusal.
        for _ in 0..RATE_BURST {
            assert_eq!(l.check(later), RateVerdict::Allow);
        }
        assert_eq!(l.check(later), RateVerdict::Reject);
    }
}

// ------------------------------------------------------------ log bound (#136)

fn undo_seq(seq: u64) -> Intent {
    intent_of(intent::Kind::Undo(tt_contracts::v1::UndoIntent {
        event_seq: seq,
    }))
}

#[test]
fn the_log_and_groups_are_bounded_and_old_undo_groups_are_unknown() {
    use crate::campaign::MAX_LOG_EVENTS;
    let mut c = campaign();
    // seq 1: an undoable move that will fall out of the log.
    run(&mut c, "gm", mv("t-alice", vec![p(200.0, 105.0)])).unwrap();
    for n in 0..MAX_LOG_EVENTS {
        run(&mut c, "gm", chat(&format!("m{n}"))).unwrap();
    }
    // The newest move is still undoable.
    let last_move = run(&mut c, "gm", mv("t-alice", vec![p(300.0, 105.0)])).unwrap()[0].seq;

    assert_eq!(c.log.len(), MAX_LOG_EVENTS, "log is capped");
    assert_eq!(c.groups.len(), MAX_LOG_EVENTS, "groups follow the log");
    assert_eq!(c.log.last().unwrap().seq, c.seq);
    assert_eq!(c.log[0].seq, c.seq - MAX_LOG_EVENTS as u64 + 1);
    assert!(
        c.groups.iter().all(|g| g.first_seq >= c.log[0].seq),
        "no group refers to a dropped event"
    );

    // Undo of the dropped group: the existing unknown_event.
    assert_eq!(code(run(&mut c, "gm", undo_seq(1))), "unknown_event");
    // Undo of a recent group still works (and the undo itself is logged).
    assert!(!run(&mut c, "gm", undo_seq(last_move)).unwrap().is_empty());
    assert_eq!(c.log.len(), MAX_LOG_EVENTS);
    assert_eq!(token_pos(&c, "t-alice").unwrap().x, 200.0);
}

#[test]
fn a_resume_older_than_the_bounded_log_gets_a_snapshot_and_history_still_works() {
    use crate::campaign::MAX_LOG_EVENTS;
    let mut c = campaign();
    for n in 0..(MAX_LOG_EVENTS + 50) {
        run(&mut c, "gm", chat(&format!("m{n}"))).unwrap();
    }
    let gm = viewer(&c, "gm");
    let oldest = c.log[0].seq;
    // Needs events the log dropped: no resume.
    assert_eq!(c.replay_since(1, &gm), None);
    assert_eq!(c.replay_since(oldest - 2, &gm), None);
    // Needs only what it holds: a resume (the event just before the first
    // kept one is covered).
    let ok = c.replay_since(oldest - 1, &gm).unwrap();
    assert_eq!(ok.len(), MAX_LOG_EVENTS);
    // History is the newest 200 chat events, oldest first.
    let h = c.history_for(&gm);
    assert_eq!(h.len(), crate::view::HISTORY_LIMIT);
    assert_eq!(h.last().unwrap().seq, c.seq);
    assert!(h.windows(2).all(|w| w[0].seq < w[1].seq));
    assert_eq!(
        c.snapshot_for(&gm).history.len(),
        crate::view::HISTORY_LIMIT
    );
}

// ------------------------------------------------- cost of an intent (#136)

fn copies() -> usize {
    crate::campaign::BEFORE_STATE_COPIES.with(|n| n.get())
}

#[test]
fn intents_that_never_touch_tokens_or_creatures_do_not_copy_them() {
    let mut c = campaign();
    for i in 0..500 {
        c.creatures.push(creature(&format!("extra-{i}"), ""));
    }
    let gm = "gm";
    let before = copies();
    run(&mut c, gm, chat("hello")).unwrap();
    run(
        &mut c,
        gm,
        roll("1d20", RollMode::Normal, RollVisibility::Public, "x"),
    )
    .unwrap();
    // A rejected chat copies nothing either.
    assert_eq!(code(run(&mut c, gm, chat("  "))), "empty_chat");
    assert_eq!(copies(), before, "chat, roll and rejected chat: no copy");
    // They still record a group with no changed ids.
    let g = c.groups.last().unwrap();
    assert!(g.changed_token_ids.is_empty() && g.changed_creature_ids.is_empty());

    // An intent that can change tokens still copies, and undo still works.
    run(&mut c, gm, mv("t-alice", vec![p(200.0, 105.0)])).unwrap();
    assert_eq!(copies(), before + 1, "a move copies once");
    let first = c.groups.last().unwrap().first_seq;
    run(&mut c, gm, undo_seq(first)).unwrap();
    assert_eq!(token_pos(&c, "t-alice"), Some(p(105.0, 105.0)));
}

#[test]
fn creatures_over_the_byte_budget_are_refused_with_campaign_full() {
    use crate::campaign::MAX_CREATURE_BYTES_TOTAL;
    use prost::Message as _;
    use tt_contracts::v1::Provenance;
    let sheet = |ext: &str, pad: usize| Creature {
        name: "Big".into(),
        summary: "x".repeat(pad),
        hp_current: 1,
        hp_max: 1,
        provenance: Some(Provenance {
            source: "adventurers-anvil".into(),
            external_id: ext.into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut c = campaign();
    let mut ids = SequentialIds::new();
    let used: usize = c.creatures.iter().map(|x| x.encoded_len()).sum();
    // Fill to just under the budget with one stored sheet.
    let filler = MAX_CREATURE_BYTES_TOTAL - used - 1000;
    c.import_creature("gm", sheet("fill", filler), Vec::new(), 1, &mut ids)
        .unwrap();
    // A new one that does not fit is refused and changes nothing.
    let (seq, n, log) = (c.seq, c.creatures.len(), c.log.len());
    let r = c.import_creature("gm", sheet("two", 5000), Vec::new(), 2, &mut ids);
    assert_eq!(r.unwrap_err().code, "campaign_full");
    assert_eq!((c.seq, c.creatures.len(), c.log.len()), (seq, n, log));
    // A small one still fits.
    c.import_creature("gm", sheet("three", 100), Vec::new(), 3, &mut ids)
        .unwrap();
    // Replacing the big sheet with a smaller one frees room (only the other
    // creatures count against the new size).
    c.import_creature("gm", sheet("fill", 10), Vec::new(), 4, &mut ids)
        .unwrap();
    c.import_creature("gm", sheet("two", 5000), Vec::new(), 5, &mut ids)
        .unwrap();
}

// ------------------------------------------------------------- pings (#218)

fn ping(level: &str, at: Option<Vec2>) -> Intent {
    intent_of(intent::Kind::Ping(tt_contracts::v1::PingIntent {
        level_id: level.into(),
        position: at,
    }))
}

/// Apply at `now_ms`, for the throttle.
fn run_at(c: &mut Campaign, actor: &str, i: Intent, now_ms: i64) -> Result<Vec<Event>, Rejection> {
    c.apply(
        actor,
        i,
        now_ms,
        &mut Scripted::new(&[0]),
        &mut SequentialIds::new(),
    )
}

#[test]
fn a_ping_is_logged_on_its_level_scene_and_sent_to_every_viewer() {
    let mut c = campaign();
    let before = copies();
    let events = run(&mut c, "alice", ping("l-s2", Some(p(12.5, -3.0)))).unwrap();
    assert_eq!(copies(), before, "a ping copies no tokens or creatures");
    assert_eq!(events.len(), 1);
    let e = &events[0];
    assert_eq!(
        (e.seq, e.scene_id.as_str(), e.actor_user_id.as_str()),
        (1, "s2", "alice")
    );
    assert_eq!(e.client_intent_id, "ci-1");
    match e.kind.as_ref() {
        Some(event::Kind::Pinged(pg)) => {
            assert_eq!(pg.level_id, "l-s2");
            assert_eq!(pg.position, Some(p(12.5, -3.0)));
        }
        other => panic!("not a ping: {other:?}"),
    }
    assert_eq!(c.log.last(), Some(e), "a ping is in the log, for resume");
    for who in ["gm", "alice", "bob", "spec"] {
        assert_eq!(c.event_for(e, &viewer(&c, who)).as_ref(), Some(e), "{who}");
    }
    // Not part of the chat history.
    assert!(c.history_for(&viewer(&c, "gm")).is_empty());
    assert!(c.snapshot_for(&viewer(&c, "bob")).history.is_empty());
    // The GM may ping too.
    run(&mut c, "gm", ping("l1", Some(p(0.0, 0.0)))).unwrap();
}

#[test]
fn a_ping_is_not_an_undo_target() {
    let mut c = campaign();
    let events = run(&mut c, "alice", ping("l1", Some(p(1.0, 2.0)))).unwrap();
    let g = c.groups.last().unwrap();
    assert!(g.changed_token_ids.is_empty() && g.changed_creature_ids.is_empty());
    assert!(g.before_tokens.is_empty() && g.before_creatures.is_empty());
    assert_eq!(
        code(run(&mut c, "gm", undo_seq(events[0].seq))),
        "not_undoable"
    );
}

#[test]
fn ping_refusals_in_order_change_nothing() {
    let mut c = campaign();
    let (seq, log) = (c.seq, c.log.len());
    // A spectator or a non-member before anything else, even a bad level.
    assert_eq!(
        code(run(&mut c, "spec", ping("nope", None))),
        "not_permitted"
    );
    assert_eq!(
        code(run(&mut c, "stranger", ping("l1", Some(p(0.0, 0.0))))),
        "not_permitted"
    );
    // unknown_level before bad_coordinate.
    assert_eq!(
        code(run(&mut c, "alice", ping("nope", None))),
        "unknown_level"
    );
    assert_eq!(
        code(run(&mut c, "alice", ping("", Some(p(0.0, 0.0))))),
        "unknown_level"
    );
    for bad in [
        None,
        Some(p(f32::NAN, 0.0)),
        Some(p(0.0, f32::INFINITY)),
        Some(p(crate::campaign::MAX_COORDINATE * 2.0, 0.0)),
    ] {
        assert_eq!(
            code(run(&mut c, "alice", ping("l1", bad))),
            "bad_coordinate"
        );
    }
    assert_eq!((c.seq, c.log.len()), (seq, log));
    assert!(c.recent_pings.is_empty(), "refusals do not count");
}

#[test]
fn rapid_pings_are_throttled_per_member() {
    use crate::campaign::{PING_BURST, PING_WINDOW_MS};
    let mut c = campaign();
    let at = Some(p(5.0, 5.0));
    for _ in 0..PING_BURST {
        run_at(&mut c, "alice", ping("l1", at), 10_000).unwrap();
    }
    let seq = c.seq;
    assert_eq!(
        code(run_at(&mut c, "alice", ping("l1", at), 10_500)),
        "ping_throttled"
    );
    assert_eq!(c.seq, seq, "a throttled ping is not logged");
    // Another member has their own allowance.
    run_at(&mut c, "bob", ping("l1", at), 10_500).unwrap();
    // A throttled ping does not count: once the window has passed, alice may
    // ping again, and the old stamps are dropped.
    run_at(&mut c, "alice", ping("l1", at), 10_000 + PING_WINDOW_MS).unwrap();
    assert_eq!(c.recent_pings["alice"], [10_000 + PING_WINDOW_MS]);
    // A clock that steps back still counts the later stamps.
    for _ in 1..PING_BURST {
        run_at(&mut c, "alice", ping("l1", at), 11_000).unwrap();
    }
    assert_eq!(
        code(run_at(&mut c, "alice", ping("l1", at), 9_000)),
        "ping_throttled"
    );
}

// ------------------------------------------------------------------- walls

/// Walls block a player's moves (#220, ADR 0021). The rule itself is pinned
/// by the shared vectors in `tt_rules::walls`; these tests cover the
/// server's use of it and the two wall intents.
mod walls {
    use super::*;
    use tt_contracts::v1 as pb;
    use tt_contracts::v1::{Wall, WallKind};

    pub(super) fn wall(id: &str, a: (f32, f32), b: (f32, f32), kind: WallKind) -> Wall {
        Wall {
            wall_id: id.into(),
            level_id: String::new(),
            a: Some(p(a.0, a.1)),
            b: Some(p(b.0, b.1)),
            kind: kind as i32,
            open: false,
        }
    }

    /// A line at x = 140 on s1 from y = 0 to y = 280, between t-alice at
    /// (105, 105) and the rest of the map: wall "north" (140,0)-(140,70),
    /// the closed door "door" (140,70)-(140,140), wall "south"
    /// (140,140)-(140,280). An empty level id: the first level, l1.
    pub(super) fn walled(c: &mut Campaign) {
        c.scenes[0].walls = vec![
            wall("north", (140.0, 0.0), (140.0, 70.0), WallKind::Wall),
            wall("door", (140.0, 70.0), (140.0, 140.0), WallKind::Door),
            wall("south", (140.0, 140.0), (140.0, 280.0), WallKind::Wall),
        ];
    }

    fn world() -> Campaign {
        let mut c = campaign();
        walled(&mut c);
        c
    }

    fn mv_to(token_id: &str, path: Vec<Vec2>, level_id: &str) -> Intent {
        intent_of(intent::Kind::MoveToken(MoveTokenIntent {
            token_id: token_id.into(),
            path,
            level_id: level_id.into(),
        }))
    }

    fn set_walls(scene: &str, walls: Vec<Wall>) -> Intent {
        intent_of(intent::Kind::SetWalls(pb::SetWallsIntent {
            scene_id: scene.into(),
            walls,
        }))
    }

    fn set_door(scene: &str, wall_id: &str, open: bool) -> Intent {
        intent_of(intent::Kind::SetDoor(pb::SetDoorIntent {
            scene_id: scene.into(),
            wall_id: wall_id.into(),
            open,
        }))
    }

    fn undo(seq: u64) -> Intent {
        intent_of(intent::Kind::Undo(pb::UndoIntent { event_seq: seq }))
    }

    fn place(c: &mut Campaign, token_id: &str, at: Vec2) {
        let t = c.tokens.iter_mut().find(|t| t.token_id == token_id);
        t.expect("token").position = Some(at);
    }

    /// Refused with `expect`; state, log, scenes and groups untouched.
    fn refuse(c: &mut Campaign, actor: &str, i: Intent, expect: &str) -> Rejection {
        let (before, scenes) = (state_of(c), c.scenes.clone());
        let r = run(c, actor, i).expect_err("expected a rejection");
        assert_eq!(r.code, expect, "{}", r.message);
        assert_eq!(state_of(c), before, "{expect}: state changed");
        assert_eq!(c.scenes, scenes, "{expect}: scenes changed");
        r
    }

    fn scene_of(e: &Event) -> &pb::Scene {
        match e.kind.as_ref() {
            Some(event::Kind::SceneUpserted(u)) => u.scene.as_ref().expect("a scene"),
            other => panic!("not a scene event: {other:?}"),
        }
    }

    fn moved(e: &Event) -> &pb::TokenMoved {
        match e.kind.as_ref() {
            Some(event::Kind::TokenMoved(m)) => m,
            other => panic!("not a move: {other:?}"),
        }
    }

    #[test]
    fn a_player_cannot_move_through_a_closed_door() {
        let mut c = world();
        let r = refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(175.0, 105.0)]),
            "blocked_by_wall",
        );
        assert!(r.message.contains("\"door\""), "{}", r.message);
        assert!(r.message.contains("leg 0"), "{}", r.message);
        assert_eq!(token_pos(&c, "t-alice"), Some(p(105.0, 105.0)));
        // Stopping on the door is refused too.
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(140.0, 105.0)]),
            "blocked_by_wall",
        );
    }

    #[test]
    fn the_gm_moves_through_a_closed_door() {
        let mut c = world();
        run(&mut c, "gm", mv("t-alice", vec![p(175.0, 105.0)])).unwrap();
        assert_eq!(token_pos(&c, "t-alice"), Some(p(175.0, 105.0)));
        // Even onto a wall.
        run(&mut c, "gm", mv("t-alice", vec![p(140.0, 210.0)])).unwrap();
    }

    #[test]
    fn an_open_door_lets_a_player_through() {
        let mut c = world();
        let events = run(&mut c, "gm", set_door("s1", "door", true)).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].scene_id, "s1");
        assert!(scene_of(&events[0]).walls[1].open);
        run(&mut c, "alice", mv("t-alice", vec![p(175.0, 105.0)])).unwrap();
        assert_eq!(token_pos(&c, "t-alice"), Some(p(175.0, 105.0)));
        // The walls beside it still block.
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(105.0, 210.0)]),
            "blocked_by_wall",
        );
    }

    #[test]
    fn a_route_around_a_corner_is_accepted_and_echoed_with_its_distance() {
        let mut c = world();
        let route = vec![p(105.0, -35.0), p(175.0, -35.0), p(175.0, 105.0)];
        let events = run(&mut c, "alice", mv("t-alice", route.clone())).unwrap();
        let m = moved(&events[0]);
        assert_eq!(m.path, route);
        // 140 + 70 + 140 units at 70 units and 5 ft per cell.
        assert_eq!(m.distance_feet, 25.0);
        assert_eq!(token_pos(&c, "t-alice"), Some(p(175.0, 105.0)));
    }

    #[test]
    fn a_diagonal_past_a_wall_end_is_refused() {
        let mut c = world();
        place(&mut c, "t-alice", p(105.0, 35.0));
        // Through the north wall's end (140, 0).
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(175.0, -35.0)]),
            "blocked_by_wall",
        );
        // Two straight steps around it.
        run(
            &mut c,
            "alice",
            mv("t-alice", vec![p(105.0, -35.0), p(175.0, -35.0)]),
        )
        .unwrap();
    }

    #[test]
    fn a_token_on_a_wall_steps_off_but_not_along() {
        let mut c = world();
        place(&mut c, "t-alice", p(140.0, 210.0));
        for along in [p(140.0, 245.0), p(140.0, 175.0)] {
            refuse(
                &mut c,
                "alice",
                mv("t-alice", vec![along]),
                "blocked_by_wall",
            );
        }
        // A chained keyboard step repeats the start: still the opening leg.
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(140.0, 210.0), p(140.0, 245.0)]),
            "blocked_by_wall",
        );
        run(
            &mut c,
            "alice",
            mv("t-alice", vec![p(140.0, 210.0), p(175.0, 210.0)]),
        )
        .unwrap();
        place(&mut c, "t-alice", p(140.0, 210.0));
        run(&mut c, "alice", mv("t-alice", vec![p(105.0, 210.0)])).unwrap();
        // From the line's far end (140, 280), straight on away from it.
        place(&mut c, "t-alice", p(140.0, 280.0));
        run(&mut c, "alice", mv("t-alice", vec![p(140.0, 315.0)])).unwrap();
    }

    #[test]
    fn naming_another_level_does_not_skip_this_levels_walls() {
        let mut c = world();
        c.scenes[0].levels.push(Level {
            level_id: "l2".into(),
            ..Default::default()
        });
        refuse(
            &mut c,
            "alice",
            mv_to("t-alice", vec![p(175.0, 105.0)], "l2"),
            "blocked_by_wall",
        );
        // The named level's walls apply too.
        let mut upper = wall("upper", (70.0, 0.0), (70.0, 280.0), WallKind::Wall);
        upper.level_id = "l2".into();
        c.scenes[0].walls.push(upper);
        refuse(
            &mut c,
            "alice",
            mv_to("t-alice", vec![p(35.0, 105.0)], "l2"),
            "blocked_by_wall",
        );
        // Without naming l2, the upper wall is not in the way.
        run(&mut c, "alice", mv("t-alice", vec![p(35.0, 105.0)])).unwrap();
    }

    #[test]
    fn a_chained_two_point_step_is_refused_after_a_refused_step() {
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(175.0, 105.0)]),
            "blocked_by_wall",
        );
        // The next held-key step names the square the player saw it leave.
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(175.0, 105.0), p(245.0, 105.0)]),
            "blocked_by_wall",
        );
        // After an accepted step the first leg has zero length.
        run(&mut c, "alice", mv("t-alice", vec![p(105.0, 175.0)])).unwrap();
        let events = run(
            &mut c,
            "alice",
            mv("t-alice", vec![p(105.0, 175.0), p(105.0, 245.0)]),
        )
        .unwrap();
        assert_eq!(moved(&events[0]).distance_feet, 5.0);
    }

    #[test]
    fn refusal_order_puts_blocked_by_wall_last() {
        let mut c = world();
        let through = || vec![p(175.0, 105.0)];
        refuse(&mut c, "bob", mv("t-alice", through()), "not_permitted");
        refuse(&mut c, "alice", mv("t-alice", vec![]), "empty_path");
        let long = vec![p(175.0, 105.0); MAX_PATH_POINTS + 1];
        refuse(&mut c, "alice", mv("t-alice", long), "path_too_long");
        refuse(
            &mut c,
            "alice",
            mv("t-alice", vec![p(175.0, 105.0), p(f32::NAN, 0.0)]),
            "bad_coordinate",
        );
        refuse(
            &mut c,
            "alice",
            mv_to("t-alice", through(), "nope"),
            "unknown_level",
        );
        refuse(&mut c, "alice", mv("t-alice", through()), "blocked_by_wall");
    }

    #[test]
    fn set_walls_mints_and_keeps_ids() {
        let mut c = campaign();
        let mut ids = SequentialIds::new();
        let mut rng = Scripted::new(&[0]);
        let first = vec![
            wall("", (0.0, 0.0), (70.0, 0.0), WallKind::Wall),
            wall("", (70.0, 0.0), (140.0, 0.0), WallKind::Door),
        ];
        let events = c
            .apply("gm", set_walls("s1", first), 1_000, &mut rng, &mut ids)
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].scene_id, "s1");
        let minted: Vec<String> = scene_of(&events[0])
            .walls
            .iter()
            .map(|w| w.wall_id.clone())
            .collect();
        assert_eq!(minted.len(), 2);
        assert!(minted.iter().all(|id| !id.is_empty()));
        assert_ne!(minted[0], minted[1]);
        assert_eq!(c.scenes[0].walls, scene_of(&events[0]).walls);

        // Keep the door (now open), drop the wall, add a window.
        let mut door = c.scenes[0].walls[1].clone();
        door.open = true;
        let second = vec![
            wall("", (0.0, 70.0), (70.0, 70.0), WallKind::Window),
            door.clone(),
        ];
        let events = c
            .apply("gm", set_walls("s1", second), 1_000, &mut rng, &mut ids)
            .unwrap();
        let walls = &scene_of(&events[0]).walls;
        assert_eq!(walls.len(), 2);
        assert!(!minted.contains(&walls[0].wall_id));
        assert_eq!(walls[1], door);
        assert_eq!(&c.scenes[0].walls, walls);

        // An empty list removes them all.
        run(&mut c, "gm", set_walls("s1", vec![])).unwrap();
        assert!(c.scenes[0].walls.is_empty());
    }

    #[test]
    fn set_walls_refusals_in_order() {
        let mut c = world();
        let good = || wall("", (0.0, 0.0), (70.0, 0.0), WallKind::Wall);
        refuse(
            &mut c,
            "alice",
            set_walls("s1", vec![good()]),
            "not_permitted",
        );
        refuse(
            &mut c,
            "gm",
            set_walls("nope", vec![good()]),
            "unknown_scene",
        );
        // Over the cap, even with every other problem present.
        let mut many = vec![wall("ghost", (0.0, 0.0), (0.0, 0.0), WallKind::Unspecified); 501];
        refuse(
            &mut c,
            "gm",
            set_walls("nope", many.clone()),
            "unknown_scene",
        );
        refuse(
            &mut c,
            "gm",
            set_walls("s1", many.clone()),
            "too_many_walls",
        );
        many.truncate(500);
        many.iter_mut().for_each(|w| *w = good());
        run(&mut c, "gm", set_walls("s1", many)).unwrap();
        walled(&mut c);

        // One list with a problem of each later kind, fixed one at a time.
        let mut list = vec![
            wall("", (f32::INFINITY, 0.0), (70.0, 0.0), WallKind::Wall),
            wall("", (0.0, 0.0), (0.0, 0.0), WallKind::Wall),
            wall("ghost", (0.0, 0.0), (70.0, 0.0), WallKind::Wall),
            wall("door", (140.0, 70.0), (140.0, 140.0), WallKind::Door),
        ];
        list[3].level_id = "nope".into();
        let r = refuse(&mut c, "gm", set_walls("s1", list.clone()), "unknown_wall");
        assert!(r.message.contains("walls[2]"), "{}", r.message);
        list[2].wall_id = "door".into();
        let r = refuse(&mut c, "gm", set_walls("s1", list.clone()), "unknown_wall");
        assert!(r.message.contains("walls[3]"), "{}", r.message);
        list[2].wall_id = "north".into();
        let r = refuse(
            &mut c,
            "gm",
            set_walls("s1", list.clone()),
            "bad_coordinate",
        );
        assert!(r.message.contains("walls[0]"), "{}", r.message);
        list[0].a = Some(p(-1_000_000.0, 0.0));
        let r = refuse(&mut c, "gm", set_walls("s1", list.clone()), "bad_wall");
        assert!(r.message.contains("walls[1]"), "{}", r.message);
        list[1].b = Some(p(0.001, 0.0));
        refuse(&mut c, "gm", set_walls("s1", list.clone()), "bad_wall");
        list[1].b = Some(p(0.004, 0.0));
        let r = refuse(&mut c, "gm", set_walls("s1", list.clone()), "unknown_level");
        assert!(r.message.contains("walls[3]"), "{}", r.message);
        list[3].level_id = "l1".into();
        run(&mut c, "gm", set_walls("s1", list.clone())).unwrap();

        // Each bad_wall case alone.
        let mut missing = good();
        missing.b = None;
        let mut unspecified = good();
        unspecified.kind = WallKind::Unspecified as i32;
        let mut unknown = good();
        unknown.kind = 99;
        let mut open_wall = good();
        open_wall.open = true;
        for bad in [missing, unspecified, unknown, open_wall] {
            refuse(&mut c, "gm", set_walls("s1", vec![good(), bad]), "bad_wall");
        }
        // Every kind but UNSPECIFIED, and an open door, are accepted.
        let mut open_door = good();
        open_door.kind = WallKind::Door as i32;
        open_door.open = true;
        let kinds = [WallKind::Wall, WallKind::Window, WallKind::Terrain];
        let mut list: Vec<Wall> = kinds
            .iter()
            .map(|k| wall("", (0.0, 0.0), (70.0, 0.0), *k))
            .collect();
        list.push(open_door);
        run(&mut c, "gm", set_walls("s1", list)).unwrap();
    }

    #[test]
    fn set_door_refuses_a_plain_wall_with_not_a_door() {
        let mut c = world();
        refuse(
            &mut c,
            "alice",
            set_door("s1", "door", true),
            "not_permitted",
        );
        refuse(
            &mut c,
            "gm",
            set_door("nope", "door", true),
            "unknown_scene",
        );
        refuse(&mut c, "gm", set_door("s2", "door", true), "unknown_wall");
        refuse(&mut c, "gm", set_door("s1", "ghost", true), "unknown_wall");
        refuse(&mut c, "gm", set_door("s1", "north", true), "not_a_door");
        // The state it already has is accepted.
        run(&mut c, "gm", set_door("s1", "door", false)).unwrap();
        run(&mut c, "gm", set_door("s1", "door", true)).unwrap();
        assert!(c.scenes[0].walls[1].open);
        run(&mut c, "gm", set_door("s1", "door", false)).unwrap();
        assert!(!c.scenes[0].walls[1].open);
    }

    #[test]
    fn wall_edits_are_not_undoable() {
        let mut c = world();
        let events = run(&mut c, "gm", set_door("s1", "door", true)).unwrap();
        refuse(&mut c, "gm", undo(events[0].seq), "not_undoable");
        let list = c.scenes[0].walls.clone();
        let events = run(&mut c, "gm", set_walls("s1", list)).unwrap();
        refuse(&mut c, "gm", undo(events[0].seq), "not_undoable");
    }

    #[test]
    fn undo_of_a_move_returns_through_a_wall() {
        let mut c = world();
        run(&mut c, "gm", set_door("s1", "door", true)).unwrap();
        let events = run(&mut c, "alice", mv("t-alice", vec![p(175.0, 105.0)])).unwrap();
        run(&mut c, "gm", set_door("s1", "door", false)).unwrap();
        // Walls never move tokens.
        assert_eq!(token_pos(&c, "t-alice"), Some(p(175.0, 105.0)));
        run(&mut c, "gm", undo(events[0].seq)).unwrap();
        assert_eq!(token_pos(&c, "t-alice"), Some(p(105.0, 105.0)));
    }
}
