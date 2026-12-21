//! Mock and real server parity (#135).
//!
//! The web app is built against `tt-mock-server`, so every difference from the
//! real server is a web bug waiting to happen. This test runs the same
//! scripted intents, from the pregen seed with fixed dice, through the mock
//! (its game logic, without a socket: `tt_mock_server::parity`) and through
//! the real `Campaign`, and compares what each does:
//!
//! * for every intent: accepted or the rejection code, and for each event its
//!   `seq`, actor, intent id, scene, warning codes and body, as the GM and as
//!   the player receive it (or "hidden" when the filter withholds it);
//! * at the end: the GM's and the player's Snapshot of tokens, encounters
//!   and each scene's walls.
//!
//! Ids the two servers mint differently (roll ids, resolution ids, token,
//! encounter and wall ids, `at_ms`) are left out or named `$NEW`, `$ENC` and
//! `$WALL0`, `$WALL1`, ... (walls in the order `SetWalls` minted them). What the
//! mock does not do on purpose is listed in [`UNMOCKED_WARNINGS`] and the
//! scenarios avoid it (no resistances, no condition timers, no recharge
//! rolls). A scenario table in this file covers every item of #135; a
//! socket-level test at the end covers `media_token_request` and an intent
//! with no kind, which only exist on the wire.

use std::net::SocketAddr;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use tokio::net::TcpListener;
use tokio::time::timeout;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;
use tt_contracts::v1::{
    client_message, effect_step, event, intent, server_message, Ability, AbilityScore, ChatIntent,
    ClientMessage, CreateTokenIntent, Creature, EffectStep, EndEncounterIntent, EndTurnIntent,
    Event, FlatStep, Hello, Intent, MediaTokenRequest, MoveTokenIntent, PingIntent,
    RemoveTokenIntent, Role, RollDiceIntent, RollMode, RollResult, RollVisibility, SaveStep,
    SetConditionsIntent, SetDoorIntent, SetHitPointsIntent, SetInitiativeIntent, SetWallsIntent,
    StartEncounterIntent, TargetShape, Targeting, Token, UndoIntent, UseAbilityIntent, Vec2, Wall,
    WallKind, Warning,
};
use tt_mock_server::parity::ParityGame;
use tt_server::auth::AuthMode;
use tt_server::campaign::Campaign;
use tt_server::ids::SequentialIds;
use tt_server::rng::RollSource;
use tt_server::view::Viewer;

const GM: &str = "mock-gm";
const PL: &str = "mock-player";

/// Warnings the mock never sends (range, conditions' immunities and timers);
/// both sides' lists are compared without them.
const UNMOCKED_WARNINGS: [&str; 4] = [
    "out_of_range",
    "duration_not_tracked",
    "condition_immune",
    "too_many_conditions",
];

// ------------------------------------------------------------------- dice

/// The same dice for both servers: a constant, or a script that repeats.
#[derive(Clone)]
enum Dice {
    /// Every die shows `value % sides + 1`: 0 is all ones, 19 is a natural 20.
    Const(u64),
    Script(Vec<u64>),
}

struct TestRng {
    dice: Dice,
    i: usize,
}

impl TestRng {
    fn new(dice: &Dice) -> Self {
        Self {
            dice: dice.clone(),
            i: 0,
        }
    }

    fn next(&mut self) -> u64 {
        match &self.dice {
            Dice::Const(v) => *v,
            Dice::Script(vs) => {
                let v = vs[self.i % vs.len()];
                self.i += 1;
                v
            }
        }
    }
}

impl tt_rules::dice::Rng for TestRng {
    fn next_u64(&mut self) -> u64 {
        self.next()
    }
}

impl tt_mock_server::dice::Rng for TestRng {
    fn next_u64(&mut self) -> u64 {
        self.next()
    }
}

impl RollSource for TestRng {
    fn take_failure(&mut self) -> bool {
        false
    }
}

// ---------------------------------------------------------------- scenarios

type Setup = fn(&mut Vec<Creature>, &mut Vec<Token>);

struct Scenario {
    name: &'static str,
    dice: Dice,
    setup: Setup,
    steps: Vec<(&'static str, Option<intent::Kind>)>,
}

fn none(_: &mut Vec<Creature>, _: &mut Vec<Token>) {}

fn ability_mut<'a>(cs: &'a mut [Creature], creature: &str, ability: &str) -> &'a mut Ability {
    cs.iter_mut()
        .find(|c| c.creature_id == creature)
        .and_then(|c| c.abilities.iter_mut().find(|a| a.ability_id == ability))
        .expect("the seed has that ability")
}

fn token_mut<'a>(ts: &'a mut [Token], id: &str) -> &'a mut Token {
    ts.iter_mut()
        .find(|t| t.token_id == id)
        .expect("the seed has that token")
}

fn hide(ts: &mut [Token], id: &str) {
    token_mut(ts, id).hidden = true;
}

fn push_step(cs: &mut [Creature], creature: &str, ability: &str, step: effect_step::Step) {
    ability_mut(cs, creature, ability)
        .steps
        .push(EffectStep { step: Some(step) });
}

fn ua(src: &str, ab: &str, targets: &[&str]) -> Option<intent::Kind> {
    Some(intent::Kind::UseAbility(UseAbilityIntent {
        source_token_id: src.into(),
        ability_id: ab.into(),
        target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
        ..Default::default()
    }))
}

fn ua_at(src: &str, ab: &str, targets: &[&str], slot_level: u32) -> Option<intent::Kind> {
    Some(intent::Kind::UseAbility(UseAbilityIntent {
        source_token_id: src.into(),
        ability_id: ab.into(),
        target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
        slot_level,
        ..Default::default()
    }))
}

/// Four party tokens, one more than bless and magic missile allow.
const FOUR: [&str; 4] = [
    "token-brannoch",
    "token-tamsin",
    "token-korvath",
    "token-ilvaren",
];

/// Spell levels on the seed's spells (#210; the seed has none yet): bless
/// 1st (+1 target per level), cure wounds 1st (Maribel and Korvath), cure
/// wounds at 2nd 2nd, magic missile 1st, scorching ray 2nd.
fn levelled(cs: &mut [Creature]) {
    for (creature, ability, level, extra) in [
        ("creature-maribel", "bless", 1, 1),
        ("creature-maribel", "cure-wounds", 1, 0),
        ("creature-maribel", "cure-wounds-2", 2, 0),
        ("creature-korvath", "cure-wounds", 1, 0),
        ("creature-ilvaren", "magic-missile", 1, 0),
        ("creature-ilvaren", "scorching-ray", 2, 0),
    ] {
        let a = ability_mut(cs, creature, ability);
        a.spell_level = level;
        a.targeting
            .as_mut()
            .expect("targeting")
            .extra_targets_per_slot_level = extra;
    }
}

fn ua_mode(src: &str, ab: &str, targets: &[&str], mode: RollMode) -> Option<intent::Kind> {
    Some(intent::Kind::UseAbility(UseAbilityIntent {
        source_token_id: src.into(),
        ability_id: ab.into(),
        target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
        mode: mode as i32,
        ..Default::default()
    }))
}

fn mv(tok: &str, path: Vec<(f32, f32)>, level: &str) -> Option<intent::Kind> {
    Some(intent::Kind::MoveToken(MoveTokenIntent {
        token_id: tok.into(),
        path: path.into_iter().map(|(x, y)| Vec2 { x, y }).collect(),
        level_id: level.into(),
    }))
}

fn roll(n: &str, vis: RollVisibility, mode: RollMode, label: &str) -> Option<intent::Kind> {
    Some(intent::Kind::RollDice(RollDiceIntent {
        notation: n.into(),
        mode: mode as i32,
        visibility: vis as i32,
        label: label.into(),
    }))
}

fn pub_roll(n: &str) -> Option<intent::Kind> {
    roll(n, RollVisibility::Public, RollMode::Normal, "")
}

fn start(ids: &[&str]) -> Option<intent::Kind> {
    Some(intent::Kind::StartEncounter(StartEncounterIntent {
        scene_id: "scene-mock".into(),
        token_ids: ids.iter().map(|s| s.to_string()).collect(),
    }))
}

fn end_turn(e: &str) -> Option<intent::Kind> {
    Some(intent::Kind::EndTurn(EndTurnIntent {
        encounter_id: e.into(),
    }))
}

fn end_enc(e: &str) -> Option<intent::Kind> {
    Some(intent::Kind::EndEncounter(EndEncounterIntent {
        encounter_id: e.into(),
    }))
}

fn set_init(t: &str, i: i32, o: u32) -> Option<intent::Kind> {
    Some(intent::Kind::SetInitiative(SetInitiativeIntent {
        encounter_id: "$ENC".into(),
        token_id: t.into(),
        initiative: i,
        order: o,
    }))
}

fn undo(seq: u64) -> Option<intent::Kind> {
    Some(intent::Kind::Undo(UndoIntent { event_seq: seq }))
}

fn ping(level: &str, at: Option<(f32, f32)>) -> Option<intent::Kind> {
    Some(intent::Kind::Ping(PingIntent {
        level_id: level.into(),
        position: at.map(|(x, y)| Vec2 { x, y }),
    }))
}

fn create(c: &str, ctrl: &[&str], pos: Option<(f32, f32)>) -> Option<intent::Kind> {
    create_with(c, ctrl, pos, false)
}

fn create_with(
    c: &str,
    ctrl: &[&str],
    pos: Option<(f32, f32)>,
    hidden: bool,
) -> Option<intent::Kind> {
    Some(intent::Kind::CreateToken(CreateTokenIntent {
        scene_id: "scene-mock".into(),
        creature_id: c.into(),
        position: pos.map(|(x, y)| Vec2 { x, y }),
        controller_user_ids: ctrl.iter().map(|s| s.to_string()).collect(),
        hidden,
        ..Default::default()
    }))
}

fn remove(t: &str) -> Option<intent::Kind> {
    Some(intent::Kind::RemoveToken(RemoveTokenIntent {
        token_id: t.into(),
    }))
}

fn conds(t: &str, add: &[&str], rm: &[&str]) -> Option<intent::Kind> {
    Some(intent::Kind::SetConditions(SetConditionsIntent {
        token_id: t.into(),
        add: add.iter().map(|s| s.to_string()).collect(),
        remove: rm.iter().map(|s| s.to_string()).collect(),
    }))
}

fn hp(t: &str, c: i32, tmp: i32) -> Option<intent::Kind> {
    Some(intent::Kind::SetHitPoints(SetHitPointsIntent {
        token_id: t.into(),
        hp_current: c,
        hp_temp: tmp,
    }))
}

fn chat(text: &str) -> Option<intent::Kind> {
    Some(intent::Kind::Chat(ChatIntent { text: text.into() }))
}

/// A wall on the seed's first level (an empty `level_id`).
fn wall(id: &str, a: (f32, f32), b: (f32, f32), kind: WallKind, open: bool) -> Wall {
    Wall {
        wall_id: id.into(),
        level_id: String::new(),
        a: Some(Vec2 { x: a.0, y: a.1 }),
        b: Some(Vec2 { x: b.0, y: b.1 }),
        kind: kind as i32,
        open,
    }
}

/// A line at x = 140 from y = 0 to 280, between Aria at (105, 105) and the
/// rest of the cellar: a wall (minted `$WALL0`), a closed door from y = 70
/// to 140 (`$WALL1`), and a wall (`$WALL2`).
fn crypt() -> Vec<Wall> {
    vec![
        wall("", (140.0, 0.0), (140.0, 70.0), WallKind::Wall, false),
        wall("", (140.0, 70.0), (140.0, 140.0), WallKind::Door, false),
        wall("", (140.0, 140.0), (140.0, 280.0), WallKind::Wall, false),
    ]
}

fn set_walls_on(scene: &str, walls: Vec<Wall>) -> Option<intent::Kind> {
    Some(intent::Kind::SetWalls(SetWallsIntent {
        scene_id: scene.into(),
        walls,
    }))
}

fn set_walls(walls: Vec<Wall>) -> Option<intent::Kind> {
    set_walls_on("scene-mock", walls)
}

fn set_door_on(scene: &str, wall_id: &str, open: bool) -> Option<intent::Kind> {
    Some(intent::Kind::SetDoor(SetDoorIntent {
        scene_id: scene.into(),
        wall_id: wall_id.into(),
        open,
    }))
}

fn set_door(wall_id: &str, open: bool) -> Option<intent::Kind> {
    set_door_on("scene-mock", wall_id, open)
}

fn plugin(cs: &mut [Creature], c: &str, a: &str) {
    push_step(cs, c, a, effect_step::Step::Plugin(Default::default()));
}

fn flat(cs: &mut [Creature], c: &str, a: &str) {
    push_step(cs, c, a, effect_step::Step::Flat(Default::default()));
}

/// A flat healing step for the goblin, a monster whose sheet a player cannot
/// see, so the healing roll is redacted for the player.
#[allow(clippy::ptr_arg)] // the signature of `Setup`
fn goblin_mends(cs: &mut Vec<Creature>, _: &mut Vec<Token>) {
    let goblin = cs.iter_mut().find(|c| c.creature_id == "creature-goblin");
    goblin.expect("goblin").abilities.push(Ability {
        ability_id: "mend".into(),
        name: "Mend".into(),
        targeting: Some(Targeting {
            shape: TargetShape::Creatures as i32,
            range_feet: 30.0,
            max_targets: 1,
            ..Default::default()
        }),
        steps: vec![EffectStep {
            step: Some(effect_step::Step::Flat(FlatStep {
                damage: Vec::new(),
                healing_dice: "1d6+2".into(),
            })),
        }],
        ..Default::default()
    });
}

fn scenarios() -> Vec<Scenario> {
    let c0 = Dice::Const(0);
    let c19 = Dice::Const(19);
    let s = |name, dice: &Dice, setup: Setup, steps| Scenario {
        name,
        dice: dice.clone(),
        setup,
        steps,
    };
    vec![
        // ---- UseAbility: order of refusals
        s(
            "U01 gm missing source + missing target",
            &c0,
            none,
            vec![(GM, ua("nope", "x", &["nope2"]))],
        ),
        s(
            "U02 player uncontrolled source + missing target",
            &c0,
            none,
            vec![(PL, ua("token-goblin", "rusty-blade", &["nope"]))],
        ),
        s(
            "U03 player missing source",
            &c0,
            none,
            vec![(PL, ua("nope", "x", &[]))],
        ),
        s(
            "U04 gm source with no creature, bad ability",
            &c0,
            none,
            vec![(GM, ua("token-aria", "x", &["nope"]))],
        ),
        s(
            "U05 gm bad ability + missing target",
            &c0,
            none,
            vec![(GM, ua("token-brannoch", "x", &["nope"]))],
        ),
        s(
            "U06 creatures shape, no targets",
            &c0,
            none,
            vec![(GM, ua("token-brannoch", "longsword", &[]))],
        ),
        s(
            "U07 creatures shape, missing target",
            &c0,
            none,
            vec![(GM, ua("token-brannoch", "longsword", &["nope"]))],
        ),
        s(
            "U08 creatures shape, target has no creature",
            &c0,
            none,
            vec![(GM, ua("token-brannoch", "longsword", &["token-aria"]))],
        ),
        s(
            "U11 plugin step + missing target",
            &c0,
            |c, _| plugin(c, "creature-brannoch", "longsword"),
            vec![(GM, ua("token-brannoch", "longsword", &["nope"]))],
        ),
        s(
            "U12 plugin step + no targets",
            &c0,
            |c, _| plugin(c, "creature-brannoch", "longsword"),
            vec![(GM, ua("token-brannoch", "longsword", &[]))],
        ),
        s(
            "U13 plugin step, valid target",
            &c0,
            |c, _| plugin(c, "creature-brannoch", "longsword"),
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "U14 multiattack + flat",
            &c0,
            |c, _| flat(c, "creature-ilvaren", "scorching-ray"),
            vec![(GM, ua("token-ilvaren", "scorching-ray", &["token-goblin"]))],
        ),
        s(
            "U15 multiattack + flat + plugin",
            &c0,
            |c, _| {
                flat(c, "creature-ilvaren", "scorching-ray");
                plugin(c, "creature-ilvaren", "scorching-ray");
            },
            vec![(GM, ua("token-ilvaren", "scorching-ray", &["token-goblin"]))],
        ),
        s(
            "U16 multiattack + flat + missing target",
            &c0,
            |c, _| flat(c, "creature-ilvaren", "scorching-ray"),
            vec![(GM, ua("token-ilvaren", "scorching-ray", &["nope"]))],
        ),
        s(
            "U17 SELF + plugin + missing target",
            &c0,
            |c, _| plugin(c, "creature-ilvaren", "shield"),
            vec![(GM, ua("token-ilvaren", "shield", &["nope"]))],
        ),
        s(
            "U17b SELF + plugin, valid",
            &c0,
            |c, _| plugin(c, "creature-ilvaren", "shield"),
            vec![(GM, ua("token-ilvaren", "shield", &[]))],
        ),
        s(
            "U18 multiattack + rich dice in damage",
            &c0,
            |c, _| {
                flat(c, "creature-ilvaren", "scorching-ray");
                if let Some(effect_step::Step::Attack(a)) =
                    ability_mut(c, "creature-ilvaren", "scorching-ray").steps[0]
                        .step
                        .as_mut()
                {
                    a.damage[0].dice = "2d6+1d4".into();
                }
            },
            vec![(GM, ua("token-ilvaren", "scorching-ray", &["token-goblin"]))],
        ),
        s(
            "U19 rich dice 2d6+1d4 in a single attack",
            &c19,
            |c, _| {
                if let Some(effect_step::Step::Attack(a)) =
                    ability_mut(c, "creature-brannoch", "longsword").steps[0]
                        .step
                        .as_mut()
                {
                    a.damage[0].dice = "2d6+1d4".into();
                }
            },
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "U19b keep dice 4d6kh3 in a critical",
            &c19,
            |c, _| {
                if let Some(effect_step::Step::Attack(a)) =
                    ability_mut(c, "creature-brannoch", "longsword").steps[0]
                        .step
                        .as_mut()
                {
                    a.damage[0].dice = "4d6kh3+1".into();
                }
            },
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "U19c bad ability dice",
            &c19,
            |c, _| {
                if let Some(effect_step::Step::Attack(a)) =
                    ability_mut(c, "creature-brannoch", "longsword").steps[0]
                        .step
                        .as_mut()
                {
                    a.damage[0].dice = "banana".into();
                }
            },
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "U20 save with unspecified ability",
            &c0,
            |c, _| {
                if let Some(effect_step::Step::Save(sv)) =
                    ability_mut(c, "creature-maribel", "cantrip-sacred-flame").steps[0]
                        .step
                        .as_mut()
                {
                    sv.ability = AbilityScore::Unspecified as i32;
                }
            },
            vec![(
                GM,
                ua("token-maribel", "cantrip-sacred-flame", &["token-goblin"]),
            )],
        ),
        s(
            "U20b save + flat in one ability",
            &c0,
            |c, _| {
                push_step(
                    c,
                    "creature-maribel",
                    "cantrip-sacred-flame",
                    effect_step::Step::Save(SaveStep {
                        ability: AbilityScore::Wisdom as i32,
                        dc: 10,
                        ..Default::default()
                    }),
                );
                flat(c, "creature-maribel", "cantrip-sacred-flame");
            },
            vec![(
                GM,
                ua("token-maribel", "cantrip-sacred-flame", &["token-goblin"]),
            )],
        ),
        s(
            "U21 SELF shape with an attack step attacks the listed target",
            &c19,
            |c, _| {
                ability_mut(c, "creature-brannoch", "longsword")
                    .targeting
                    .as_mut()
                    .unwrap()
                    .shape = TargetShape::Self_ as i32;
            },
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "U21b SELF shape with an attack step and no listed target",
            &c19,
            |c, _| {
                ability_mut(c, "creature-brannoch", "longsword")
                    .targeting
                    .as_mut()
                    .unwrap()
                    .shape = TargetShape::Self_ as i32;
            },
            vec![(GM, ua("token-brannoch", "longsword", &[]))],
        ),
        s(
            "U22 no targeting + flat heal, a target listed: the user is healed",
            &c19,
            |c, _| {
                ability_mut(c, "creature-maribel", "cure-wounds").targeting = None;
            },
            vec![
                (GM, hp("token-maribel", 1, 0)),
                (GM, ua("token-maribel", "cure-wounds", &["token-goblin"])),
            ],
        ),
        s(
            "U22b no targeting + save step, the user saves",
            &c0,
            |c, _| {
                ability_mut(c, "creature-maribel", "cantrip-sacred-flame").targeting = None;
            },
            vec![(
                GM,
                ua("token-maribel", "cantrip-sacred-flame", &["token-goblin"]),
            )],
        ),
        s(
            "U23 out of turn + missing target",
            &c0,
            none,
            vec![
                (GM, start(&["token-brannoch", "token-goblin"])),
                (GM, end_turn("$ENC")),
                (GM, ua("token-goblin", "rusty-blade", &["nope"])),
            ],
        ),
        s(
            "U24 out of turn valid (player acts on the goblin's turn)",
            &c0,
            none,
            vec![
                (GM, start(&["token-goblin", "token-brannoch"])),
                (PL, ua("token-brannoch", "longsword", &["token-goblin"])),
            ],
        ),
        s(
            "U25 SELF ability, missing target listed",
            &c0,
            none,
            vec![(GM, ua("token-brannoch", "second-wind", &["nope"]))],
        ),
        s(
            "U26 SELF ability, a creatureless token listed",
            &c0,
            none,
            vec![(GM, ua("token-brannoch", "second-wind", &["token-aria"]))],
        ),
        s(
            "U27 SELF ability, a valid other target listed: the user is healed",
            &c19,
            none,
            vec![
                (GM, hp("token-brannoch", 1, 0)),
                (GM, ua("token-brannoch", "second-wind", &["token-goblin"])),
            ],
        ),
        // ---- UseAbility: results
        s(
            "R01 longsword hit (natural 20s)",
            &c19,
            none,
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "R02 longsword miss (natural 1s)",
            &c0,
            none,
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "R03 cure wounds: the healing roll is in healing_rolls",
            &c19,
            none,
            vec![
                (GM, hp("token-goblin", 1, 0)),
                (GM, ua("token-maribel", "cure-wounds", &["token-goblin"])),
            ],
        ),
        s(
            "R04 sacred flame, save succeeds: damage still rolled and listed, no crit",
            &c19,
            none,
            vec![(
                GM,
                ua("token-maribel", "cantrip-sacred-flame", &["token-goblin"]),
            )],
        ),
        s(
            "R05 sacred flame, save fails: a natural 1 is no fumble",
            &c0,
            none,
            vec![(
                GM,
                ua("token-maribel", "cantrip-sacred-flame", &["token-goblin"]),
            )],
        ),
        s(
            "R06 choking ash: constitution save and an effect",
            &c0,
            none,
            vec![(GM, ua("token-ember-wisp", "choking-ash", &["token-goblin"]))],
        ),
        s(
            "R07 burning hands: dexterity saves, proficiency named",
            &c0,
            none,
            vec![(
                GM,
                ua(
                    "token-ilvaren",
                    "burning-hands",
                    &["token-goblin", "token-tamsin"],
                ),
            )],
        ),
        s(
            "R08 scorching ray: four targets for three attack steps",
            &c19,
            none,
            vec![(
                GM,
                ua(
                    "token-ilvaren",
                    "scorching-ray",
                    &[
                        "token-goblin",
                        "token-goblin",
                        "token-tamsin",
                        "token-brannoch",
                    ],
                ),
            )],
        ),
        s(
            "R09 second wind heals the user",
            &c19,
            none,
            vec![
                (GM, hp("token-brannoch", 1, 0)),
                (GM, ua("token-brannoch", "second-wind", &[])),
            ],
        ),
        s(
            "R10 shield: an effect on the user",
            &c0,
            none,
            vec![(GM, ua("token-ilvaren", "shield", &[]))],
        ),
        s(
            "R11 longsword at two targets (max 1)",
            &c0,
            none,
            vec![(
                GM,
                ua(
                    "token-brannoch",
                    "longsword",
                    &["token-goblin", "token-tamsin"],
                ),
            )],
        ),
        s(
            "R12 cure wounds three times: slots spent on the token",
            &c19,
            none,
            vec![
                (GM, ua("token-maribel", "cure-wounds", &["token-goblin"])),
                (GM, ua("token-maribel", "cure-wounds", &["token-goblin"])),
                (GM, ua("token-maribel", "cure-wounds", &["token-goblin"])),
            ],
        ),
        s(
            "R14 hunter's mark: an effect with no roll",
            &c0,
            none,
            vec![(GM, ua("token-korvath", "hunters-mark", &["token-goblin"]))],
        ),
        s(
            "R15 magic missile: flat damage, two targets",
            &c19,
            none,
            vec![(
                GM,
                ua(
                    "token-ilvaren",
                    "magic-missile",
                    &["token-goblin", "token-tamsin"],
                ),
            )],
        ),
        s(
            "R16 bless outside an encounter",
            &c0,
            none,
            vec![(GM, ua("token-maribel", "bless", &["token-brannoch"]))],
        ),
        s(
            "R17 advantage on an attack",
            &c0,
            none,
            vec![(
                GM,
                ua_mode(
                    "token-brannoch",
                    "longsword",
                    &["token-goblin"],
                    RollMode::Advantage,
                ),
            )],
        ),
        s(
            "R18 cure wounds on a token with no hit points",
            &c19,
            |_, t| {
                let g = token_mut(t, "token-goblin");
                g.hp_current = None;
                g.hp_max = None;
                g.hp_temp = None;
            },
            vec![(GM, ua("token-maribel", "cure-wounds", &["token-goblin"]))],
        ),
        s(
            "R19 player casts cure wounds on an ally",
            &c19,
            none,
            vec![
                (GM, hp("token-tamsin", 1, 0)),
                (PL, ua("token-maribel", "cure-wounds", &["token-tamsin"])),
            ],
        ),
        s(
            "R20 player attacks a goblin",
            &c19,
            none,
            vec![(PL, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "H01 a monster heals: the player gets the total, not the dice",
            &c19,
            goblin_mends,
            vec![
                (GM, hp("token-goblin", 1, 0)),
                (GM, ua("token-goblin", "mend", &["token-goblin"])),
            ],
        ),
        s(
            "H02 a monster heals an unseen ally: redacted healing roll",
            &c19,
            goblin_mends,
            vec![(GM, ua("token-goblin", "mend", &["token-aria"]))],
        ),
        // ---- too_many_targets
        s(
            "Z01 bless, four targets (max 3): effect-only ability",
            &c0,
            none,
            vec![(
                GM,
                ua(
                    "token-maribel",
                    "bless",
                    &[
                        "token-brannoch",
                        "token-tamsin",
                        "token-korvath",
                        "token-ilvaren",
                    ],
                ),
            )],
        ),
        s(
            "Z02 sacred flame, two targets (max 1): a save ability",
            &c0,
            none,
            vec![(
                GM,
                ua(
                    "token-maribel",
                    "cantrip-sacred-flame",
                    &["token-goblin", "token-tamsin"],
                ),
            )],
        ),
        s(
            "Z03 cure wounds, three targets (max 1): a flat ability",
            &c0,
            none,
            vec![(
                GM,
                ua(
                    "token-maribel",
                    "cure-wounds",
                    &["token-brannoch", "token-tamsin", "token-korvath"],
                ),
            )],
        ),
        s(
            "Z04 shield (SELF), a listed target: no warning",
            &c0,
            none,
            vec![(
                GM,
                ua("token-ilvaren", "shield", &["token-goblin", "token-tamsin"]),
            )],
        ),
        s(
            "Z05 burning hands (area), many targets: area warning only",
            &c0,
            none,
            vec![(
                GM,
                ua(
                    "token-ilvaren",
                    "burning-hands",
                    &[
                        "token-goblin",
                        "token-tamsin",
                        "token-korvath",
                        "token-brannoch",
                    ],
                ),
            )],
        ),
        // ---- hidden information, as a player sees it
        s(
            "Q01 hidden goblin: the GM moves it",
            &c0,
            |_, t| hide(t, "token-goblin"),
            vec![(GM, mv("token-goblin", vec![(70.0, 70.0)], ""))],
        ),
        s(
            "Q02 hidden goblin: a player moves it, as if it were missing",
            &c0,
            |_, t| hide(t, "token-goblin"),
            vec![(PL, mv("token-goblin", vec![(70.0, 70.0)], ""))],
        ),
        s(
            "Q03 hidden goblin: the GM attacks it",
            &c19,
            |_, t| hide(t, "token-goblin"),
            vec![(GM, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "Q04 hidden goblin: a player attacks it",
            &c19,
            |_, t| hide(t, "token-goblin"),
            vec![(PL, ua("token-brannoch", "longsword", &["token-goblin"]))],
        ),
        s(
            "Q05 hidden goblin: the GM removes it, then undoes",
            &c0,
            |_, t| hide(t, "token-goblin"),
            vec![(GM, remove("token-goblin")), (GM, undo(1))],
        ),
        s(
            "Q06 hidden goblin: its conditions and hit points change",
            &c0,
            |_, t| hide(t, "token-goblin"),
            vec![
                (GM, conds("token-goblin", &["prone"], &[])),
                (GM, hp("token-goblin", 3, 0)),
            ],
        ),
        s(
            "Q07 hidden goblin: players see the encounter without it",
            &c0,
            |_, t| hide(t, "token-goblin"),
            vec![
                (GM, start(&["token-brannoch", "token-goblin"])),
                (GM, end_turn("$ENC")),
                (PL, end_turn("$ENC")),
                (GM, end_enc("$ENC")),
            ],
        ),
        s(
            "Q08 a visible encounter, then it ends",
            &c0,
            none,
            vec![
                (GM, start(&["token-brannoch", "token-goblin"])),
                (PL, end_turn("$ENC")),
                (GM, end_turn("$ENC")),
                (GM, end_enc("$ENC")),
            ],
        ),
        s(
            "Q09 the GM creates a hidden token, moves and removes it",
            &c0,
            none,
            vec![
                (
                    GM,
                    create_with("creature-goblin", &[], Some((0.0, 0.0)), true),
                ),
                (GM, mv("$NEW", vec![(70.0, 0.0)], "")),
                (GM, remove("$NEW")),
            ],
        ),
        s(
            "Q10 the GM hides a roll",
            &c19,
            none,
            vec![(
                GM,
                roll("1d20", RollVisibility::GmOnly, RollMode::Normal, "secret"),
            )],
        ),
        s(
            "Q11 hidden brannoch: its player cannot act or end its turn",
            &c0,
            |_, t| hide(t, "token-brannoch"),
            vec![
                (GM, start(&["token-brannoch"])),
                (PL, end_turn("$ENC")),
                (PL, ua("token-brannoch", "longsword", &["token-goblin"])),
                (PL, mv("token-brannoch", vec![(0.0, 0.0)], "")),
            ],
        ),
        s(
            "Q12 hidden goblin and aria: the fight stops on a hidden turn",
            &c0,
            |_, t| {
                hide(t, "token-goblin");
                hide(t, "token-aria");
            },
            vec![
                // All roll 1: brannoch 3, goblin 3 (after brannoch by list
                // order), aria 1. The player has brannoch alone.
                (GM, start(&["token-brannoch", "token-goblin", "token-aria"])),
                // To the goblin: the player's turn index is one past the end.
                (PL, end_turn("$ENC")),
                // The goblin keeps its place and the turn: nothing for the player.
                (GM, set_init("token-goblin", 2, 0)),
                // Goblin to aria, both hidden: nothing for the player.
                (GM, end_turn("$ENC")),
                // The player controls aria but cannot end its hidden turn.
                (PL, end_turn("$ENC")),
            ],
        ),
        s(
            "Q13 hidden goblin first: the players' copy is renumbered",
            &c0,
            |_, t| hide(t, "token-goblin"),
            vec![
                // All roll 1: goblin 3 (before brannoch by list order),
                // brannoch 3, aria 1. Full order goblin 0, brannoch 1, aria 2;
                // the player's copy is brannoch 0, aria 1, turn past the end.
                (GM, start(&["token-goblin", "token-brannoch", "token-aria"])),
                // Goblin to brannoch: full turn 1, the player's turn 0.
                (GM, end_turn("$ENC")),
                // Brannoch to aria: full turn 2, the player's turn 1.
                (GM, end_turn("$ENC")),
            ],
        ),
        // ---- MoveTokenIntent
        s(
            "M01 player moves an uncontrolled token",
            &c0,
            none,
            vec![(PL, mv("token-goblin", vec![(70.0, 70.0)], ""))],
        ),
        s(
            "M02 gm: missing token and empty path",
            &c0,
            none,
            vec![(GM, mv("nope", vec![], ""))],
        ),
        s(
            "M03 player: missing token",
            &c0,
            none,
            vec![(PL, mv("nope", vec![(1.0, 1.0)], ""))],
        ),
        s(
            "M04 gm: unknown level",
            &c0,
            none,
            vec![(GM, mv("token-goblin", vec![(70.0, 70.0)], "nope"))],
        ),
        s(
            "M05 gm: NaN coordinate",
            &c0,
            none,
            vec![(GM, mv("token-goblin", vec![(f32::NAN, 0.0)], ""))],
        ),
        s(
            "M05b gm: infinite coordinate",
            &c0,
            none,
            vec![(GM, mv("token-goblin", vec![(0.0, f32::INFINITY)], ""))],
        ),
        s(
            "M05c gm: coordinate out of range",
            &c0,
            none,
            vec![(GM, mv("token-goblin", vec![(1.5e6, 0.0)], ""))],
        ),
        s(
            "M06 gm: 300 waypoints",
            &c0,
            none,
            vec![(
                GM,
                mv(
                    "token-goblin",
                    (0..300).map(|i| (i as f32, 0.0)).collect(),
                    "",
                ),
            )],
        ),
        s(
            "M06b gm: 256 waypoints",
            &c0,
            none,
            vec![(
                GM,
                mv(
                    "token-goblin",
                    (0..256).map(|i| (i as f32, 0.0)).collect(),
                    "",
                ),
            )],
        ),
        s(
            "M07 gm: a valid move",
            &c0,
            none,
            vec![(GM, mv("token-goblin", vec![(0.0, 0.0), (140.0, 0.0)], ""))],
        ),
        s(
            "M08 player: moves a controlled token",
            &c0,
            none,
            vec![(
                PL,
                mv(
                    "token-aria",
                    vec![(105.0, 175.0), (245.0, 175.0)],
                    "level-ground",
                ),
            )],
        ),
        s(
            "M09 player: path problems on a controlled token",
            &c0,
            none,
            vec![
                (PL, mv("token-aria", vec![], "")),
                (PL, mv("token-aria", vec![(f32::NAN, 1.0)], "")),
                (PL, mv("token-aria", vec![(1.0, 1.0)], "nope")),
            ],
        ),
        // #208 (ADR 0018): a player moves a combatant only on its turn.
        s(
            "M10 player: combatants move only on their turn",
            &c0,
            none,
            vec![
                // All roll 1: goblin 3, brannoch 3 (after the goblin by list
                // order), aria 1. The player has brannoch, aria and tamsin.
                (GM, start(&["token-goblin", "token-brannoch", "token-aria"])),
                (PL, mv("token-brannoch", vec![(315.0, 315.0)], "")),
                (PL, mv("token-aria", vec![(105.0, 175.0)], "")),
                // Tamsin is not in the fight.
                (PL, mv("token-tamsin", vec![(175.0, 245.0)], "")),
                (GM, mv("token-brannoch", vec![(315.0, 175.0)], "")),
                (GM, end_turn("$ENC")),
                (PL, mv("token-brannoch", vec![(315.0, 245.0)], "")),
                (PL, mv("token-aria", vec![(105.0, 175.0)], "")),
                (GM, end_enc("$ENC")),
                (PL, mv("token-aria", vec![(105.0, 175.0)], "")),
            ],
        ),
        s(
            "M11 player: permission, then the turn, then the path",
            &c0,
            none,
            vec![
                (GM, start(&["token-goblin", "token-brannoch"])),
                (PL, mv("token-goblin", vec![(385.0, 315.0)], "")),
                (PL, mv("token-brannoch", vec![], "")),
            ],
        ),
        s(
            "M12 hidden goblin's turn: no player combatant moves",
            &c0,
            |_, t| hide(t, "token-goblin"),
            vec![
                (GM, start(&["token-goblin", "token-brannoch", "token-aria"])),
                (PL, mv("token-brannoch", vec![(315.0, 315.0)], "")),
                (PL, mv("token-aria", vec![(105.0, 175.0)], "")),
                (GM, end_turn("$ENC")),
                (PL, mv("token-brannoch", vec![(315.0, 315.0)], "")),
                (PL, mv("token-aria", vec![(105.0, 175.0)], "")),
            ],
        ),
        // ---- Walls (#220, ADR 0021). Added by a GM SetWalls step; the seed
        // has none.
        s(
            "W01 gm sets walls: minted, kept and removed",
            &c0,
            none,
            vec![
                (GM, set_walls(crypt())),
                // Keep the first wall, open the door, drop the last, add a window.
                (
                    GM,
                    set_walls(vec![
                        wall("$WALL0", (140.0, 0.0), (140.0, 70.0), WallKind::Wall, false),
                        wall(
                            "$WALL1",
                            (140.0, 70.0),
                            (140.0, 140.0),
                            WallKind::Door,
                            true,
                        ),
                        wall("", (0.0, 280.0), (140.0, 280.0), WallKind::Window, false),
                    ]),
                ),
            ],
        ),
        s(
            "W02 player: a straight move through the closed door is refused",
            &c0,
            none,
            vec![
                (GM, set_walls(crypt())),
                (PL, mv("token-aria", vec![(175.0, 105.0)], "")),
                // Stopping on the door, and a chained step from the same start.
                (PL, mv("token-aria", vec![(140.0, 105.0)], "")),
                (
                    PL,
                    mv("token-aria", vec![(105.0, 105.0), (175.0, 105.0)], ""),
                ),
                // Naming the level does not skip its walls.
                (PL, mv("token-aria", vec![(175.0, 105.0)], "level-ground")),
                // A diagonal through the wall end (140, 0).
                (PL, mv("token-aria", vec![(105.0, 35.0)], "")),
                (PL, mv("token-aria", vec![(175.0, -35.0)], "")),
            ],
        ),
        s(
            "W03 player: a route around the corner is accepted",
            &c0,
            none,
            vec![
                (GM, set_walls(crypt())),
                (
                    PL,
                    mv(
                        "token-aria",
                        vec![(105.0, -35.0), (175.0, -35.0), (175.0, 105.0)],
                        "",
                    ),
                ),
                // A chained keyboard step: the first leg has zero length.
                (
                    PL,
                    mv("token-aria", vec![(175.0, 105.0), (245.0, 105.0)], ""),
                ),
            ],
        ),
        s(
            "W04 an open door lets the player through; the GM passes a closed one",
            &c0,
            none,
            vec![
                (GM, set_walls(crypt())),
                (GM, set_door("$WALL1", true)),
                (PL, mv("token-aria", vec![(175.0, 105.0)], "")),
                (GM, set_door("$WALL1", false)),
                // Walls never move tokens; undo puts Aria back through it.
                (GM, undo(3)),
                (GM, mv("token-aria", vec![(175.0, 105.0)], "")),
                (PL, mv("token-aria", vec![(105.0, 105.0)], "")),
                (GM, set_door("$WALL1", false)),
            ],
        ),
        s(
            "W05 wall intents: permission and refusals in order",
            &c0,
            none,
            vec![
                (GM, set_walls(crypt())),
                (PL, set_walls(crypt())),
                (PL, set_door("$WALL1", true)),
                (GM, undo(1)),
                (GM, set_walls_on("nope", crypt())),
                (
                    GM,
                    set_walls(vec![
                        wall(
                            "ghost",
                            (0.0, 0.0),
                            (0.0, 0.0),
                            WallKind::Unspecified,
                            true
                        );
                        501
                    ]),
                ),
                (
                    GM,
                    set_walls(vec![
                        wall("", (f32::NAN, 0.0), (0.0, 0.0), WallKind::Wall, false),
                        wall("ghost", (0.0, 0.0), (70.0, 0.0), WallKind::Wall, false),
                    ]),
                ),
                (
                    GM,
                    set_walls(vec![
                        wall("$WALL0", (0.0, 0.0), (70.0, 0.0), WallKind::Wall, false),
                        wall("$WALL0", (0.0, 0.0), (70.0, 0.0), WallKind::Wall, false),
                    ]),
                ),
                (
                    GM,
                    set_walls(vec![
                        wall("", (0.0, 0.0), (0.001, 0.0), WallKind::Wall, false),
                        wall("", (0.0, 0.0), (2.0e6, 0.0), WallKind::Wall, false),
                    ]),
                ),
                (
                    GM,
                    set_walls(vec![wall(
                        "",
                        (0.0, 0.0),
                        (0.0, 0.0),
                        WallKind::Wall,
                        false,
                    )]),
                ),
                (
                    GM,
                    set_walls(vec![wall(
                        "",
                        (0.0, 0.0),
                        (70.0, 0.0),
                        WallKind::Unspecified,
                        false,
                    )]),
                ),
                (
                    GM,
                    set_walls(vec![wall(
                        "",
                        (0.0, 0.0),
                        (70.0, 0.0),
                        WallKind::Wall,
                        true,
                    )]),
                ),
                (GM, {
                    let mut w = wall("", (0.0, 0.0), (70.0, 0.0), WallKind::Wall, false);
                    w.level_id = "nope".into();
                    set_walls(vec![w])
                }),
                (GM, set_door_on("nope", "$WALL1", true)),
                (GM, set_door("ghost", true)),
                (GM, set_door("$WALL0", true)),
            ],
        ),
        s(
            "W06 not_your_turn wins over a wall",
            &c0,
            none,
            vec![
                (GM, set_walls(crypt())),
                // All roll 1: the goblin acts first, then Aria.
                (GM, start(&["token-goblin", "token-aria"])),
                (PL, mv("token-aria", vec![(175.0, 105.0)], "")),
                (GM, end_turn("$ENC")),
                (PL, mv("token-aria", vec![(175.0, 105.0)], "")),
                (PL, mv("token-aria", vec![(105.0, 175.0)], "")),
            ],
        ),
        // ---- CreateTokenIntent
        s(
            "T01 create, the GM as a controller",
            &c0,
            none,
            vec![(GM, create("creature-goblin", &[GM], Some((0.0, 0.0))))],
        ),
        s(
            "T02 create, duplicate controllers",
            &c0,
            none,
            vec![(GM, create("creature-goblin", &[PL, PL], Some((0.0, 0.0))))],
        ),
        s(
            "T03 create, coordinate out of range",
            &c0,
            none,
            vec![(GM, create("", &[], Some((2.0e6, 0.0))))],
        ),
        s(
            "T04 create a prop: its health state is unspecified",
            &c0,
            none,
            vec![(GM, create("", &[], Some((0.0, 0.0))))],
        ),
        s(
            "T05 create, unknown creature and no position",
            &c0,
            none,
            vec![(GM, create("nope", &[], None)), (GM, create("", &[], None))],
        ),
        s(
            "T06 create, a player",
            &c0,
            none,
            vec![(PL, create("", &[], Some((0.0, 0.0))))],
        ),
        s(
            "T07 remove in an encounter",
            &c0,
            none,
            vec![(GM, start(&["token-goblin"])), (GM, remove("token-goblin"))],
        ),
        s(
            "T08 conditions: immune creature",
            &c0,
            none,
            vec![(
                GM,
                conds(
                    "token-ember-wisp",
                    &["poisoned", "poisoned", "blinded"],
                    &[],
                ),
            )],
        ),
        s(
            "T09 conditions: bad id and conflict",
            &c0,
            none,
            vec![(GM, conds("token-goblin", &["Bad", "x"], &["x"]))],
        ),
        s(
            "T10 conditions: a player",
            &c0,
            none,
            vec![(PL, conds("nope", &[], &[]))],
        ),
        s(
            "T11 hit points: a player, uncontrolled",
            &c0,
            none,
            vec![(PL, hp("token-goblin", 1, 0))],
        ),
        s(
            "T12 hit points: a prop and bad values",
            &c0,
            none,
            vec![
                (GM, create("", &[], Some((0.0, 0.0)))),
                (GM, hp("$NEW", 999, -1)),
            ],
        ),
        s(
            "T13 hit points: bad values",
            &c0,
            none,
            vec![(GM, hp("token-goblin", 10, 0))],
        ),
        s(
            "T14 create, unknown user as controller",
            &c0,
            none,
            vec![(GM, create("creature-goblin", &["nobody"], Some((0.0, 0.0))))],
        ),
        // ---- Chat
        s(
            "C01 chat: whitespace only",
            &c0,
            none,
            vec![(PL, chat("   "))],
        ),
        s(
            "C02 chat: padded text is trimmed",
            &c0,
            none,
            vec![(PL, chat("  hi  "))],
        ),
        s(
            "C03 chat: too long",
            &c0,
            none,
            vec![(PL, chat(&"x".repeat(2001))), (PL, chat(&"x".repeat(2000)))],
        ),
        // ---- Dice
        s(
            "D01 d20+5 (no count)",
            &c19,
            none,
            vec![(PL, pub_roll("d20+5"))],
        ),
        s(
            "D02 1d20+5 with a label",
            &c19,
            none,
            vec![(
                PL,
                roll("1d20+5", RollVisibility::Public, RollMode::Normal, "x"),
            )],
        ),
        s(
            "D03 4d6kh3 (keep highest)",
            &c19,
            none,
            vec![(PL, pub_roll("4d6kh3"))],
        ),
        s(
            "D03b 4d6kl3 and 2d20kh1+5",
            &Dice::Script(vec![5, 1, 4, 2, 0, 19]),
            none,
            vec![(PL, pub_roll("4d6kl3")), (PL, pub_roll("2d20kh1+5"))],
        ),
        s(
            "D04 1d20+1d4+2 (mixed dice)",
            &c19,
            none,
            vec![(PL, pub_roll("1d20+1d4+2"))],
        ),
        s(
            "D04b 1d10-1d4, -3 and 7",
            &Dice::Script(vec![9, 3]),
            none,
            vec![
                (PL, pub_roll("1d10-1d4")),
                (PL, pub_roll("-3")),
                (PL, pub_roll("7")),
            ],
        ),
        s(
            "D05 gm hides a roll",
            &c19,
            none,
            vec![(
                GM,
                roll("1d20", RollVisibility::GmOnly, RollMode::Normal, ""),
            )],
        ),
        s(
            "D06 a player asks for a hidden roll: it is public",
            &c19,
            none,
            vec![(
                PL,
                roll("1d20", RollVisibility::GmOnly, RollMode::Normal, ""),
            )],
        ),
        s(
            "D07 advantage on 2d6 is ignored",
            &c19,
            none,
            vec![(
                PL,
                roll("2d6", RollVisibility::Public, RollMode::Advantage, ""),
            )],
        ),
        s(
            "D08 advantage on 1d20+3",
            &c0,
            none,
            vec![(
                PL,
                roll("1d20+3", RollVisibility::Public, RollMode::Advantage, ""),
            )],
        ),
        s(
            "D08b disadvantage on a tie",
            &Dice::Script(vec![5, 5]),
            none,
            vec![(
                PL,
                roll("d20", RollVisibility::Public, RollMode::Disadvantage, ""),
            )],
        ),
        s(
            "D09 label too long",
            &c0,
            none,
            vec![
                (
                    PL,
                    roll(
                        "1d20",
                        RollVisibility::Public,
                        RollMode::Normal,
                        &"x".repeat(200),
                    ),
                ),
                (
                    PL,
                    roll(
                        "1d20",
                        RollVisibility::Public,
                        RollMode::Normal,
                        &"x".repeat(120),
                    ),
                ),
            ],
        ),
        s(
            "D10 bad sides, count, keep, syntax and size",
            &c0,
            none,
            vec![
                (PL, pub_roll("1d7")),
                (PL, pub_roll("0d6")),
                (PL, pub_roll("101d6")),
                (PL, pub_roll("4d6kh5")),
                (PL, pub_roll("banana")),
                (PL, pub_roll("1d20+999999")),
                (PL, pub_roll("1d20*2")),
            ],
        ),
        s(
            "D11 empty notation",
            &c0,
            none,
            vec![(PL, pub_roll("")), (PL, pub_roll("   "))],
        ),
        s(
            "D12 1D20 upper case, whitespace",
            &c19,
            none,
            vec![(PL, pub_roll("1D20")), (PL, pub_roll(" 2 d 6 + 3 "))],
        ),
        s("D13 d2 and d3", &c19, none, vec![(PL, pub_roll("1d2+1d3"))]),
        // ---- Encounters
        s(
            "E01 start: ties on initiative break on the bonus, then list order",
            &Dice::Script(vec![5, 3, 0, 3]),
            none,
            vec![(
                GM,
                start(&[
                    "token-aria",
                    "token-goblin",
                    "token-tamsin",
                    "token-brannoch",
                    "token-goblin",
                ]),
            )],
        ),
        s(
            "E01b start: a creatureless token has bonus 0",
            &c0,
            none,
            vec![(
                GM,
                start(&["token-aria", "token-goblin", "token-tamsin", "token-goblin"]),
            )],
        ),
        s(
            "E02 end_turn: a player names an unknown encounter",
            &c0,
            none,
            vec![(PL, end_turn("nope"))],
        ),
        s(
            "E03 end_turn: the GM names an unknown encounter",
            &c0,
            none,
            vec![(GM, end_turn("nope"))],
        ),
        s(
            "E04 end_turn: a player when it is not their turn",
            &c0,
            none,
            vec![
                (GM, start(&["token-goblin", "token-brannoch"])),
                (PL, end_turn("$ENC")),
            ],
        ),
        s(
            "E05 end_turn: a player on their turn, the round wraps",
            &c0,
            none,
            vec![
                (GM, start(&["token-brannoch"])),
                (PL, end_turn("$ENC")),
                (PL, end_turn("$ENC")),
            ],
        ),
        s(
            "E06 set_initiative renumbers order to list positions",
            &c0,
            none,
            vec![
                (GM, start(&["token-aria", "token-brannoch", "token-tamsin"])),
                (GM, set_init("token-aria", 15, 0)),
                (GM, set_init("token-brannoch", 12, 1)),
                (GM, set_init("token-tamsin", 12, 2)),
                (GM, set_init("token-tamsin", 12, 0)),
                (GM, set_init("token-aria", 12, 1)),
            ],
        ),
        s(
            "E06b set_initiative mid round keeps the turn on the same combatant",
            &c0,
            none,
            vec![
                (GM, start(&["token-aria", "token-brannoch", "token-tamsin"])),
                (GM, end_turn("$ENC")),
                (GM, set_init("token-tamsin", 99, 7)),
                (GM, set_init("token-aria", 3, 0)),
                (GM, set_init("nope", 3, 0)),
                (PL, set_init("token-aria", 3, 0)),
            ],
        ),
        s(
            "E07 start twice, and with an unknown token",
            &c0,
            none,
            vec![(GM, start(&["token-goblin"])), (GM, start(&["nope"]))],
        ),
        s(
            "E07b start: nobody, unknown token, a player",
            &c0,
            none,
            vec![
                (GM, start(&[])),
                (GM, start(&["nope"])),
                (PL, start(&["token-goblin"])),
            ],
        ),
        s(
            "E08 end encounter: a player, an unknown id",
            &c0,
            none,
            vec![(PL, end_enc("nope")), (GM, end_enc("nope"))],
        ),
        // ---- Levelled spells (#210, ADR 0020)
        s(
            "L01 bless on four targets at its own level: over_target_limit, GM too",
            &c0,
            |cs, _| levelled(cs),
            vec![
                (PL, ua("token-maribel", "bless", &FOUR)),
                (GM, ua("token-maribel", "bless", &FOUR)),
                (PL, ua("token-maribel", "bless", &["a", "b", "c", "d"])),
                (PL, ua("token-maribel", "bless", &FOUR[..3])),
            ],
        ),
        s(
            "L02 bless at slot level 2: four targets, a 2nd-level slot spent",
            &c0,
            |cs, _| levelled(cs),
            vec![(PL, ua_at("token-maribel", "bless", &FOUR, 2))],
        ),
        s(
            "L03 slot level 3 with no 3rd-level slot: bad_slot_level",
            &c0,
            |cs, _| levelled(cs),
            vec![(PL, ua_at("token-maribel", "bless", &FOUR[..1], 3))],
        ),
        s(
            "L04 cure wounds with the 1st-level slots used up: refused",
            &c19,
            |cs, _| levelled(cs),
            vec![
                (PL, ua("token-korvath", "cure-wounds", &["token-tamsin"])),
                (PL, ua("token-korvath", "cure-wounds", &["token-tamsin"])),
                (PL, ua("token-korvath", "cure-wounds", &["token-tamsin"])),
                (PL, ua("token-korvath", "cure-wounds", &["token-tamsin"])),
            ],
        ),
        s(
            "L05 slot levels below the spell, above 9, on a non-spell",
            &c0,
            |cs, _| levelled(cs),
            vec![
                (
                    PL,
                    ua_at("token-maribel", "cure-wounds-2", &["token-tamsin"], 1),
                ),
                (
                    PL,
                    ua_at("token-maribel", "cure-wounds", &["token-tamsin"], 10),
                ),
                (
                    GM,
                    ua_at(
                        "token-maribel",
                        "cantrip-sacred-flame",
                        &["token-goblin"],
                        1,
                    ),
                ),
            ],
        ),
        s(
            "L06 magic missile on four targets refused; scorching ray ignores extras",
            &c0,
            |cs, _| levelled(cs),
            vec![
                (PL, ua("token-ilvaren", "magic-missile", &FOUR)),
                (PL, ua("token-ilvaren", "scorching-ray", &FOUR)),
            ],
        ),
        // ---- Undo
        // Not here: undoing an older group. The mock undoes only the latest
        // group (and has no dependency check); see its README.
        s(
            "X03 undo a move (compensation)",
            &c0,
            none,
            vec![
                (GM, mv("token-goblin", vec![(700.0, 0.0)], "")),
                (GM, undo(1)),
            ],
        ),
        s(
            "X04 undo an ability that spent a resource",
            &c19,
            none,
            vec![
                (GM, ua("token-maribel", "cure-wounds", &["token-brannoch"])),
                (GM, undo(1)),
            ],
        ),
        s(
            "X05 undo chat, a bad seq, a create",
            &c0,
            none,
            vec![
                (GM, chat("a")),
                (GM, undo(1)),
                (GM, undo(9)),
                (GM, create("creature-goblin", &[PL], Some((0.0, 0.0)))),
                (GM, undo(3)),
            ],
        ),
        s(
            "X06 undo the removal of a controlled token",
            &c0,
            none,
            vec![(GM, remove("token-brannoch")), (GM, undo(1))],
        ),
        s(
            "X08 undo a multi-target ability",
            &c0,
            none,
            vec![
                (
                    GM,
                    ua(
                        "token-ilvaren",
                        "burning-hands",
                        &["token-tamsin", "token-goblin"],
                    ),
                ),
                (GM, undo(1)),
            ],
        ),
        s("X09 a player undoes", &c0, none, vec![(PL, undo(1))]),
        // ---- Pings (#218). The four player pings run well inside one
        // PING_WINDOW_MS on the mock's clock; the real side's is fixed.
        s(
            "P01 pings reach both viewers; refusals; not undoable",
            &c0,
            none,
            vec![
                (PL, ping("level-ground", Some((140.0, -35.5)))),
                (GM, ping("level-ground", Some((0.0, 0.0)))),
                (GM, ping("nope", Some((0.0, 0.0)))),
                (PL, ping("level-ground", None)),
                (PL, ping("level-ground", Some((f32::NAN, 0.0)))),
                (PL, ping("level-ground", Some((0.0, 2_000_000.0)))),
                (GM, undo(1)),
            ],
        ),
        s(
            "P02 rapid pings are throttled per member",
            &c0,
            none,
            vec![
                (PL, ping("level-ground", Some((1.0, 1.0)))),
                (PL, ping("level-ground", Some((2.0, 2.0)))),
                (PL, ping("level-ground", Some((3.0, 3.0)))),
                (PL, ping("level-ground", Some((4.0, 4.0)))),
                (GM, ping("level-ground", Some((5.0, 5.0)))),
            ],
        ),
        // ---- Intents with no kind
        s(
            "N01 an intent with no kind",
            &c0,
            none,
            vec![(GM, None), (PL, None)],
        ),
    ]
}

// ------------------------------------------------------------------ drivers

/// What one intent did, in the form both sides are compared in.
struct Applied {
    /// `Ok(events)`, or the rejection code.
    result: Result<Vec<Event>, String>,
}

trait Side {
    fn apply(&mut self, user: &str, intent: Intent) -> Applied;
    /// `user`'s copy of `event`, or `None` if the filter withholds it.
    fn view(&self, user: &str, event: &Event) -> Option<Event>;
    fn snapshot(&self, user: &str) -> tt_contracts::v1::Snapshot;
}

struct Real {
    campaign: Campaign,
    rng: TestRng,
    ids: SequentialIds,
}

impl Real {
    fn new(dice: &Dice, setup: Setup) -> Self {
        let mut snapshot = tt_mock_server::fixture_snapshot();
        setup(&mut snapshot.creatures, &mut snapshot.tokens);
        Self {
            campaign: Campaign::from_snapshot(snapshot),
            rng: TestRng::new(dice),
            ids: SequentialIds::new(),
        }
    }

    fn viewer(user: &str) -> Viewer {
        Viewer {
            user_id: user.to_string(),
            role: if user == GM { Role::Gm } else { Role::Player },
        }
    }
}

impl Side for Real {
    fn apply(&mut self, user: &str, intent: Intent) -> Applied {
        let result = self
            .campaign
            .apply(user, intent, 1_000, &mut self.rng, &mut self.ids)
            .map_err(|r| r.code.to_string());
        Applied { result }
    }

    fn view(&self, user: &str, event: &Event) -> Option<Event> {
        self.campaign.event_for(event, &Self::viewer(user))
    }

    fn snapshot(&self, user: &str) -> tt_contracts::v1::Snapshot {
        self.campaign.snapshot_for(&Self::viewer(user))
    }
}

struct Mock {
    game: ParityGame,
}

impl Mock {
    fn new(dice: &Dice, setup: Setup) -> Self {
        Self {
            game: ParityGame::new(Box::new(TestRng::new(dice)), setup),
        }
    }
}

impl Side for Mock {
    fn apply(&mut self, user: &str, intent: Intent) -> Applied {
        Applied {
            result: self
                .game
                .apply(user, intent)
                .map_err(|(code, _message)| code),
        }
    }

    fn view(&self, user: &str, event: &Event) -> Option<Event> {
        self.game.event_for(user, event)
    }

    fn snapshot(&self, user: &str) -> tt_contracts::v1::Snapshot {
        self.game.snapshot(user)
    }
}

// ---------------------------------------------------------------- summaries

fn roll_line(r: &RollResult) -> String {
    format!(
        "{{{} '{}' purpose{} mode{} vis{} mods{:?} dice{:?} total{} crit{} fumble{} by'{}'/'{}'}}",
        r.notation,
        r.label,
        r.purpose,
        r.mode,
        r.visibility,
        r.modifiers
            .iter()
            .map(|m| format!("{}:{}", m.source, m.value))
            .collect::<Vec<_>>(),
        r.dice
            .iter()
            .map(|d| format!(
                "d{}={}{}",
                d.sides,
                d.value,
                if d.dropped { "x" } else { "" }
            ))
            .collect::<Vec<_>>(),
        r.total,
        u8::from(r.critical),
        u8::from(r.fumble),
        r.roller_user_id,
        r.roller_creature_id,
    )
}

fn rolls_line(rolls: &[RollResult]) -> String {
    rolls.iter().map(roll_line).collect::<Vec<_>>().join(" ")
}

/// Warning codes, without the ones the mock never sends.
fn codes(warnings: &[Warning]) -> Vec<&str> {
    warnings
        .iter()
        .map(|w| w.code.as_str())
        .filter(|c| !UNMOCKED_WARNINGS.contains(c))
        .collect()
}

fn token_line(t: &Token) -> String {
    format!(
        "token {} '{}' hp={:?}/{:?}/{:?} state{} conds{:?} ctrl{:?} pos{:?} level'{}' size{} hidden{} res{:?} spent{:?}",
        t.token_id,
        t.name,
        t.hp_current,
        t.hp_max,
        t.hp_temp,
        t.health_state,
        t.conditions,
        t.controller_user_ids,
        t.position.map(|p| (p.x, p.y)),
        t.level_id,
        t.size,
        u8::from(t.hidden),
        t.resources
            .iter()
            .map(|r| (r.key.as_str(), r.current, r.max))
            .collect::<Vec<_>>(),
        t.recharge_spent_ability_ids,
    )
}

fn encounter_line(e: &tt_contracts::v1::Encounter) -> String {
    format!(
        "encounter {} scene{} round{} turn{} {:?}",
        e.encounter_id,
        e.scene_id,
        e.round,
        e.turn_index,
        e.combatants
            .iter()
            .map(|c| (c.token_id.as_str(), c.initiative, c.order))
            .collect::<Vec<_>>()
    )
}

fn wall_line(w: &Wall) -> String {
    format!(
        "{} level'{}' a{:?} b{:?} kind{} open{}",
        w.wall_id,
        w.level_id,
        w.a.map(|p| (p.x, p.y)),
        w.b.map(|p| (p.x, p.y)),
        w.kind,
        u8::from(w.open),
    )
}

fn body_line(e: &Event) -> String {
    use event::Kind as K;
    let Some(kind) = e.kind.as_ref() else {
        return "no kind".into();
    };
    let body = match kind {
        K::ResolutionUpdated(u) => {
            let r = u.resolution.as_ref().expect("a resolution");
            let outcomes: Vec<String> = r
                .outcomes
                .iter()
                .map(|o| {
                    format!(
                        "\n        [{} outcome{} step{} roll={} damage_rolls=[{}] healing_rolls=[{}] damage={:?} healing{} effects{:?} dropped{}]",
                        o.token_id,
                        o.outcome,
                        o.step_index,
                        o.roll.as_ref().map_or("-".into(), roll_line),
                        rolls_line(&o.damage_rolls),
                        rolls_line(&o.healing_rolls),
                        o.damage
                            .iter()
                            .map(|d| (d.r#type, d.rolled, d.applied))
                            .collect::<Vec<_>>(),
                        o.healing,
                        o.effects_applied,
                        u8::from(o.dropped_to_zero),
                    )
                })
                .collect();
            format!(
                "resolution src={} ability={} '{}' state{} warnings{:?}{}",
                r.source_token_id,
                r.ability_id,
                r.ability_name,
                r.state,
                codes(&r.warnings),
                outcomes.join("")
            )
        }
        K::TokenUpserted(u) => token_line(u.token.as_ref().expect("a token")),
        K::TokenMoved(m) => format!(
            "token_moved {} path{:?} level'{}' feet{:.3}",
            m.token_id,
            m.path
                .iter()
                .take(3)
                .map(|p| (p.x, p.y))
                .collect::<Vec<_>>(),
            m.level_id,
            m.distance_feet
        ),
        K::TokenRemoved(r) => format!("token_removed {}", r.token_id),
        K::ChatPosted(c) => format!("chat '{}' by {}", c.text, c.user_id),
        K::DiceRolled(d) => format!("dice {}", roll_line(d.roll.as_ref().expect("a roll"))),
        K::EncounterUpdated(u) => encounter_line(u.encounter.as_ref().expect("an encounter")),
        K::EncounterEnded(e) => format!("encounter_ended {}", e.encounter_id),
        K::CreatureUpserted(c) => {
            let c = c.creature.as_ref().expect("a creature");
            format!(
                "creature_upserted {} resources{:?}",
                c.creature_id,
                c.resources
                    .iter()
                    .map(|r| (r.key.as_str(), r.current, r.max))
                    .collect::<Vec<_>>()
            )
        }
        K::SceneUpserted(u) => {
            let scene = u.scene.as_ref().expect("a scene");
            format!(
                "scene_upserted {} walls{:?}",
                scene.scene_id,
                scene.walls.iter().map(wall_line).collect::<Vec<_>>()
            )
        }
        K::EventUndone(u) => format!("event_undone {}", u.undone_seq),
        K::Pinged(p) => format!("pinged {} {:?}", p.level_id, p.position),
    };
    format!(
        "seq{} by {} intent'{}' scene'{}' W{:?} | {}",
        e.seq,
        e.actor_user_id,
        e.client_intent_id,
        e.scene_id,
        codes(&e.warnings),
        body
    )
}

/// The ids each side minted, named `$ENC`, `$NEW` and `$WALL<n>` in the
/// output and in the intents.
#[derive(Default)]
struct Names {
    encounter: String,
    token: String,
    /// Wall ids in the order `SetWalls` minted them: `$WALL0`, `$WALL1`, ...
    walls: Vec<String>,
}

impl Names {
    fn fill(&self, s: &mut String) {
        if s == "$ENC" {
            s.clone_from(&self.encounter);
        } else if s == "$NEW" {
            s.clone_from(&self.token);
        } else if let Some(id) = s
            .strip_prefix("$WALL")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| self.walls.get(n))
        {
            s.clone_from(id);
        }
    }

    fn fill_intent(&self, kind: &mut intent::Kind) {
        use intent::Kind as K;
        match kind {
            K::MoveToken(m) => self.fill(&mut m.token_id),
            K::SetHitPoints(h) => self.fill(&mut h.token_id),
            K::SetConditions(c) => self.fill(&mut c.token_id),
            K::RemoveToken(r) => self.fill(&mut r.token_id),
            K::UseAbility(u) => {
                self.fill(&mut u.source_token_id);
                u.target_token_ids.iter_mut().for_each(|t| self.fill(t));
            }
            K::EndTurn(e) => self.fill(&mut e.encounter_id),
            K::EndEncounter(e) => self.fill(&mut e.encounter_id),
            K::SetInitiative(s) => {
                self.fill(&mut s.encounter_id);
                self.fill(&mut s.token_id);
            }
            K::SetWalls(s) => s.walls.iter_mut().for_each(|w| self.fill(&mut w.wall_id)),
            K::SetDoor(d) => self.fill(&mut d.wall_id),
            _ => {}
        }
    }

    /// Learn the ids an accepted intent made.
    fn learn(&mut self, kind: &intent::Kind, events: &[Event]) {
        for e in events {
            match (kind, e.kind.as_ref()) {
                (_, Some(event::Kind::EncounterUpdated(u))) => {
                    if let Some(enc) = &u.encounter {
                        self.encounter.clone_from(&enc.encounter_id);
                    }
                }
                (intent::Kind::CreateToken(_), Some(event::Kind::TokenUpserted(u))) => {
                    if let Some(t) = &u.token {
                        self.token.clone_from(&t.token_id);
                    }
                }
                (intent::Kind::SetWalls(_), Some(event::Kind::SceneUpserted(u))) => {
                    for w in u.scene.iter().flat_map(|s| &s.walls) {
                        if !self.walls.contains(&w.wall_id) {
                            self.walls.push(w.wall_id.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Replace this side's own ids with the placeholders.
    fn mask(&self, line: &str) -> String {
        let mut out = line.to_string();
        if !self.encounter.is_empty() {
            out = out.replace(&self.encounter, "$ENC");
        }
        if !self.token.is_empty() {
            out = out.replace(&self.token, "$NEW");
        }
        // Longest first, so `wall-1` never eats into `wall-10`.
        let mut walls: Vec<(usize, &String)> = self.walls.iter().enumerate().collect();
        walls.sort_by_key(|(_, id)| std::cmp::Reverse(id.len()));
        for (n, id) in walls {
            out = out.replace(id.as_str(), &format!("$WALL{n}"));
        }
        out
    }
}

/// Run `scenario` on one side and describe everything it did.
fn transcript(side: &mut dyn Side, scenario: &Scenario) -> Vec<String> {
    let mut out = Vec::new();
    let mut names = Names::default();
    for (n, (user, kind)) in scenario.steps.iter().enumerate() {
        let mut kind = kind.clone();
        if let Some(k) = kind.as_mut() {
            names.fill_intent(k);
        }
        let label = format!("step{}", n + 1);
        let intent = Intent {
            client_intent_id: label.clone(),
            kind: kind.clone(),
        };
        match side.apply(user, intent).result {
            Err(code) => out.push(format!("{label} {user}: REJECTED {code}")),
            Ok(events) => {
                if let Some(k) = kind.as_ref() {
                    names.learn(k, &events);
                }
                out.push(format!("{label} {user}: ok, {} events", events.len()));
                for e in &events {
                    let gm = side.view(GM, e).map(|e| body_line(&e));
                    let pl = side.view(PL, e).map(|e| body_line(&e));
                    out.push(format!(
                        "  GM {}",
                        gm.clone().unwrap_or_else(|| "hidden".into())
                    ));
                    out.push(match (&gm, pl) {
                        (_, None) => "  PL hidden".to_string(),
                        (Some(g), Some(p)) if *g == p => "  PL same".to_string(),
                        (_, Some(p)) => format!("  PL {p}"),
                    });
                }
            }
        }
    }
    for user in [GM, PL] {
        let snapshot = side.snapshot(user);
        out.push(format!("final snapshot for {user}: seq{}", snapshot.seq));
        for t in &snapshot.tokens {
            out.push(format!("  {}", token_line(t)));
        }
        for e in &snapshot.encounters {
            out.push(format!("  {}", encounter_line(e)));
        }
        for scene in &snapshot.scenes {
            for w in &scene.walls {
                out.push(format!("  wall on {}: {}", scene.scene_id, wall_line(w)));
            }
        }
    }
    out.iter().map(|l| names.mask(l)).collect()
}

/// The first lines that differ, for a readable failure.
fn diff(mock: &[String], real: &[String]) -> String {
    let mut out = String::new();
    let n = mock.len().max(real.len());
    let mut shown = 0;
    for i in 0..n {
        let (m, r) = (mock.get(i), real.get(i));
        if m != r {
            out.push_str(&format!(
                "    line {i}\n      mock: {}\n      real: {}\n",
                m.map_or("(none)", |s| s.as_str()),
                r.map_or("(none)", |s| s.as_str())
            ));
            shown += 1;
            if shown == 4 {
                out.push_str("    ...\n");
                break;
            }
        }
    }
    out
}

#[test]
fn the_mock_and_the_real_server_agree_on_every_scenario() {
    let mut failures = String::new();
    let all = scenarios();
    for scenario in &all {
        let mut mock = Mock::new(&scenario.dice, scenario.setup);
        let mut real = Real::new(&scenario.dice, scenario.setup);
        let m = transcript(&mut mock, scenario);
        let r = transcript(&mut real, scenario);
        // `PARITY_SHOW=H01 cargo test -p tt-server --test parity -- --nocapture`
        // prints what the real server did in the scenarios whose name starts so.
        if std::env::var("PARITY_SHOW").is_ok_and(|p| scenario.name.starts_with(&p)) {
            println!(
                "== {}
{}",
                scenario.name,
                r.join(
                    "
"
                )
            );
        }
        if m != r {
            failures.push_str(&format!("\n{}\n{}", scenario.name, diff(&m, &r)));
        }
    }
    assert!(
        failures.is_empty(),
        "{} scenarios differ:\n{failures}",
        failures.matches("\n    line ").count().min(all.len())
    );
}

/// The table above must keep exercising what it says it does: if the real
/// server stops rejecting or accepting these, the scenarios are stale.
#[test]
fn the_scenarios_cover_the_items_of_the_issue() {
    let find = |name: &str| {
        scenarios()
            .into_iter()
            .find(|s| s.name.starts_with(name))
            .unwrap_or_else(|| panic!("no scenario {name}"))
    };
    let run = |name: &str| {
        let s = find(name);
        transcript(&mut Real::new(&s.dice, s.setup), &s).join("\n")
    };
    // Item 1: the healing roll is in healing_rolls and not in damage_rolls.
    let t = run("R03 ");
    assert!(
        t.contains("damage_rolls=[] healing_rolls=[{2d8+6 'Cure Wounds healing'"),
        "{t}"
    );
    // Item 2: too_many_targets for a save and a flat ability.
    assert!(run("Z02 ").contains("W[\"too_many_targets\"]"));
    assert!(run("Z03 ").contains("W[\"too_many_targets\"]"));
    assert!(!run("Z04 ").contains("too_many_targets"));
    // Item 3: order is renumbered to list positions.
    let t = run("E06 ");
    assert!(
        t.contains(
            "[(\"token-aria\", 12, 0), (\"token-tamsin\", 12, 1), (\"token-brannoch\", 12, 2)]"
        ),
        "{t}"
    );
    // Item 4: ties break on initiative_bonus: tamsin (+5) first, then the
    // goblin (+2) before brannoch (+2) by list order, then aria (0).
    let t = run("E01 ");
    assert!(
        t.contains("[(\"token-tamsin\", 6, 0), (\"token-goblin\", 6, 1), (\"token-brannoch\", 6, 2), (\"token-aria\", 6, 3)]"),
        "{t}"
    );
    // Item 5: a few of the codes.
    assert!(run("U25 ").contains("REJECTED unknown_target"));
    assert!(run("U14 ").contains("REJECTED not_implemented"));
    assert!(run("M01 ").contains("REJECTED not_permitted"));
    assert!(run("M02 ").contains("REJECTED unknown_token"));
    assert!(run("M06 ").contains("REJECTED path_too_long"));
    assert!(run("M05c").contains("REJECTED bad_coordinate"));
    assert!(run("M04 ").contains("REJECTED unknown_level"));
    // #208: out-of-turn moves, the refusal order, and a hidden turn.
    let t = run("M10 ");
    for (step, result) in [
        ("step2 ", "REJECTED not_your_turn"),
        ("step3 ", "REJECTED not_your_turn"),
        ("step4 ", "ok, 1 events"),
        ("step5 ", "ok, 1 events"),
        ("step7 ", "ok, 1 events"),
        ("step8 ", "REJECTED not_your_turn"),
        ("step10 ", "ok, 1 events"),
    ] {
        let line = t.lines().find(|l| l.starts_with(step)).expect("step");
        assert!(
            line.contains(result),
            "{step}: {line}
{t}"
        );
    }
    let t = run("M11 ");
    assert!(
        t.contains("step2 mock-player: REJECTED not_permitted"),
        "{t}"
    );
    assert!(
        t.contains("step3 mock-player: REJECTED not_your_turn"),
        "{t}"
    );
    let t = run("M12 ");
    assert!(
        t.contains("step2 mock-player: REJECTED not_your_turn"),
        "{t}"
    );
    assert!(
        t.contains("step3 mock-player: REJECTED not_your_turn"),
        "{t}"
    );
    assert!(!t.contains("step5 mock-player: REJECTED"), "{t}");
    assert!(
        t.contains("step6 mock-player: REJECTED not_your_turn"),
        "{t}"
    );
    // #220 (ADR 0021): walls block a player's moves, in the last place.
    let expect = |name: &str, steps: &[(&str, &str)]| {
        let t = run(name);
        for (step, result) in steps {
            let line = t.lines().find(|l| l.starts_with(step)).expect("step");
            assert!(
                line.contains(result),
                "{name}{step}: {line}
{t}"
            );
        }
    };
    expect(
        "W01 ",
        &[("step1 ", "ok, 1 events"), ("step2 ", "ok, 1 events")],
    );
    let t = run("W01 ");
    assert!(t.contains("wall on scene-mock: $WALL3 "), "{t}");
    assert!(!t.contains("wall on scene-mock: $WALL2 "), "{t}");
    let blocked = "REJECTED blocked_by_wall";
    expect(
        "W02 ",
        &[
            ("step2 ", blocked),
            ("step3 ", blocked),
            ("step4 ", blocked),
            ("step5 ", blocked),
            ("step6 ", "ok, 1 events"),
            ("step7 ", blocked),
        ],
    );
    expect(
        "W03 ",
        &[("step2 ", "ok, 1 events"), ("step3 ", "ok, 1 events")],
    );
    expect(
        "W04 ",
        &[
            ("step3 ", "ok, 1 events"),
            ("step5 ", "ok, 2 events"),
            ("step6 ", "ok, 1 events"),
            ("step7 ", blocked),
            ("step8 ", "ok, 1 events"),
        ],
    );
    expect(
        "W05 ",
        &[
            ("step2 ", "REJECTED not_permitted"),
            ("step3 ", "REJECTED not_permitted"),
            ("step4 ", "REJECTED not_undoable"),
            ("step5 ", "REJECTED unknown_scene"),
            ("step6 ", "REJECTED too_many_walls"),
            ("step7 ", "REJECTED unknown_wall"),
            ("step8 ", "REJECTED unknown_wall"),
            ("step9 ", "REJECTED bad_coordinate"),
            ("step10 ", "REJECTED bad_wall"),
            ("step11 ", "REJECTED bad_wall"),
            ("step12 ", "REJECTED bad_wall"),
            ("step13 ", "REJECTED unknown_level"),
            ("step14 ", "REJECTED unknown_scene"),
            ("step15 ", "REJECTED unknown_wall"),
            ("step16 ", "REJECTED not_a_door"),
        ],
    );
    expect(
        "W06 ",
        &[
            ("step3 ", "REJECTED not_your_turn"),
            ("step5 ", blocked),
            ("step6 ", "ok, 1 events"),
        ],
    );
    // #210: levelled spells, refusals before anything is rolled.
    let t = run("L01 ");
    for step in ["step1 mock-player", "step2 mock-gm", "step3 mock-player"] {
        assert!(
            t.contains(&format!("{step}: REJECTED over_target_limit")),
            "{step}: {t}"
        );
    }
    assert!(t.contains("step4 mock-player: ok"), "{t}");
    // Maribel's slots: 1st untouched (4), 2nd down from 2 to 1.
    assert!(
        run("L02 ").contains("res[(\"spell_slot_1\", 4, 4), (\"spell_slot_2\", 1, 2)]"),
        "{}",
        run("L02 ")
    );
    assert!(run("L03 ").contains("step1 mock-player: REJECTED bad_slot_level"));
    let t = run("L04 ");
    assert!(t.contains("step3 mock-player: ok"), "{t}");
    assert!(
        t.contains("step4 mock-player: REJECTED bad_slot_level"),
        "{t}"
    );
    let t = run("L05 ");
    assert!(
        t.contains("step1 mock-player: REJECTED bad_slot_level"),
        "{t}"
    );
    assert!(
        t.contains("step2 mock-player: REJECTED bad_slot_level"),
        "{t}"
    );
    assert!(t.contains("step3 mock-gm: REJECTED bad_slot_level"), "{t}");
    let t = run("L06 ");
    assert!(
        t.contains("step1 mock-player: REJECTED over_target_limit"),
        "{t}"
    );
    assert!(t.contains("W[\"extra_targets_ignored\"]"), "{t}");
    // #218: a ping goes to both viewers, its refusals, not undoable, and
    // the fourth quick ping of one member is throttled.
    let t = run("P01 ");
    assert!(t.contains("step1 mock-player: ok, 1 events"), "{t}");
    assert!(t.contains("| pinged level-ground"), "{t}");
    assert!(t.contains("step3 mock-gm: REJECTED unknown_level"), "{t}");
    assert!(
        t.contains("step4 mock-player: REJECTED bad_coordinate"),
        "{t}"
    );
    assert!(t.contains("step7 mock-gm: REJECTED not_undoable"), "{t}");
    assert!(!t.contains("PL hidden"), "{t}");
    let t = run("P02 ");
    assert!(t.contains("step3 mock-player: ok"), "{t}");
    assert!(
        t.contains("step4 mock-player: REJECTED ping_throttled"),
        "{t}"
    );
    assert!(t.contains("step5 mock-gm: ok"), "{t}");
    assert!(run("C01 ").contains("REJECTED empty_chat"));
    assert!(run("E02 ").contains("REJECTED not_permitted"));
    assert!(run("N01 ").contains("REJECTED malformed_intent"));
    assert!(run("D01 ").contains("dice {1d20+5 ''"));
    assert!(run("D03 ").contains("d6=2x"));
    // Hidden information: the player sees nothing of the hidden goblin.
    let t = run("Q01 ");
    assert!(t.contains("PL hidden"), "{t}");
    // #207: the player's copy leaves the hidden goblin out.
    let t = run("Q07 ");
    assert!(
        t.contains("PL seq3 by mock-gm intent'step1' scene'scene-mock' W[] | encounter $ENC scenescene-mock round1 turn0 [(\"token-brannoch\", 3, 0)]"),
        "{t}"
    );
    // #207: a hidden turn points past the end of the player's copy, and the
    // updates that leave it unchanged are withheld.
    let t = run("Q12 ");
    let lines: Vec<&str> = t.lines().collect();
    let after = |step: &str| {
        let i = lines
            .iter()
            .position(|l| l.starts_with(step))
            .unwrap_or_else(|| panic!("no {step} in {t}"));
        lines[i + 2]
    };
    assert_eq!(after("step3 "), "  PL hidden", "{t}");
    assert_eq!(after("step4 "), "  PL hidden", "{t}");
    assert!(
        t.contains("step5 mock-player: REJECTED not_permitted"),
        "{t}"
    );
    let player = t
        .split("final snapshot for mock-player")
        .nth(1)
        .expect("the player's snapshot");
    assert!(
        player.contains("encounter $ENC scenescene-mock round1 turn1 [(\"token-brannoch\", 3, 0)]"),
        "{t}"
    );
    // #207: a visible combatant after a hidden one is renumbered in the
    // player's copy, and the turn index is remapped to its place there.
    let t = run("Q13 ");
    let gm_enc = |turn: u32| {
        format!("GM seq{} by mock-gm intent'step{}' scene'scene-mock' W[] | encounter $ENC scenescene-mock round1 turn{turn} [(\"token-goblin\", 3, 0), (\"token-brannoch\", 3, 1), (\"token-aria\", 1, 2)]", turn + 4, turn + 1)
    };
    let pl_enc = |seq: u32, turn: u32| {
        format!("PL seq{seq} by mock-gm intent'step{}' scene'scene-mock' W[] | encounter $ENC scenescene-mock round1 turn{turn} [(\"token-brannoch\", 3, 0), (\"token-aria\", 1, 1)]", seq - 3)
    };
    // The goblin's turn: past the end of the player's copy.
    assert!(t.contains(&gm_enc(0)), "{t}");
    assert!(t.contains(&pl_enc(4, 2)), "{t}");
    // Brannoch's turn: full order 1 and turn 1, the player's order 0 and turn 0.
    assert!(t.contains(&gm_enc(1)), "{t}");
    assert!(t.contains(&pl_enc(5, 0)), "{t}");
    // Aria's turn: full turn 2, the player's turn 1.
    assert!(t.contains(&gm_enc(2)), "{t}");
    assert!(t.contains(&pl_enc(6, 1)), "{t}");
}

// ------------------------------------------------------- the wire, both sides

const WAIT: Duration = Duration::from_secs(5);

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn send(ws: &mut Ws, kind: client_message::Kind) {
    let bytes = ClientMessage { kind: Some(kind) }.encode_to_vec();
    ws.send(Message::Binary(bytes.into()))
        .await
        .expect("send failed");
}

/// A server's replies to two messages that only exist on the wire: a
/// `media_token_request` and an intent with no kind.
async fn wire_replies(addr: SocketAddr, token: &str) -> Vec<(String, String)> {
    let (mut ws, _) = timeout(WAIT, connect_async(format!("ws://{addr}/ws")))
        .await
        .expect("connect timed out")
        .expect("connect failed");
    send(
        &mut ws,
        client_message::Kind::Hello(Hello {
            campaign_id: String::new(),
            session_token: token.into(),
            last_seq: 0,
            server_instance: String::new(),
        }),
    )
    .await;
    send(
        &mut ws,
        client_message::Kind::MediaTokenRequest(MediaTokenRequest {}),
    )
    .await;
    send(
        &mut ws,
        client_message::Kind::Intent(Intent {
            client_intent_id: "kindless".into(),
            kind: None,
        }),
    )
    .await;
    let mut replies = Vec::new();
    let mut snapshot_seen = false;
    while replies.len() < 2 {
        let frame = timeout(WAIT, ws.next())
            .await
            .expect("timed out waiting for a reply")
            .expect("socket closed")
            .expect("socket error");
        let Message::Binary(bytes) = frame else {
            continue;
        };
        let message = tt_contracts::v1::ServerMessage::decode(&bytes[..])
            .expect("a server message")
            .kind
            .expect("a kind");
        match message {
            server_message::Kind::Snapshot(_) => snapshot_seen = true,
            server_message::Kind::IntentRejected(r) => replies.push((r.code, r.client_intent_id)),
            // Both servers send these on a joined connection (#209).
            server_message::Kind::Heartbeat(_) => {}
            other => panic!("unexpected message {other:?}"),
        }
    }
    assert!(snapshot_seen, "the Snapshot comes first");
    replies
}

#[tokio::test]
async fn media_requests_and_kindless_intents_get_the_same_refusals_on_the_wire() {
    // The mock.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let mock_addr = listener.local_addr().expect("addr");
    let mock = tokio::spawn(async move {
        let _ = tt_mock_server::serve(listener).await;
    });
    // The real server on the same seed, media off, dev login.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let real_addr = listener.local_addr().expect("addr");
    let real = tokio::spawn(tt_server::serve(
        listener,
        tt_server::Config {
            seed: tt_mock_server::fixture_snapshot(),
            auth: AuthMode::Dev,
            media: None,
            assets: None,
            rolls: None,
        },
    ));
    let from_mock = wire_replies(mock_addr, "gm").await;
    let from_real = wire_replies(real_addr, "dev:mock-gm").await;
    mock.abort();
    real.abort();
    assert_eq!(from_mock, from_real);
    assert_eq!(
        from_mock,
        [
            ("media_not_configured".to_string(), String::new()),
            ("malformed_intent".to_string(), "kindless".to_string()),
        ]
    );
}
