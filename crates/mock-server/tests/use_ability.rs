//! Integration tests for the pregen seed and `use_ability`: a real server on
//! 127.0.0.1 port 0, real WebSocket clients and a fixed dice roller.

use std::collections::{HashSet, VecDeque};
use std::net::SocketAddr;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use tt_contracts::v1::{
    client_message, event, intent, server_message, ChatIntent, ClientMessage, Event, HealthState,
    Hello, HitOutcome, Intent, IntentRejected, Resolution, ResolutionState, Role, RollMode,
    RollPurpose, RollVisibility, ServerMessage, Snapshot, UseAbilityIntent,
};
use tt_mock_server::dice::Rng;

const WAIT: Duration = Duration::from_secs(5);

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Hands out queued values; once empty it returns 0 (every die shows 1).
/// A die of `s` sides shows `value % s + 1`, so queue `face - 1`.
struct Fixed(VecDeque<u64>);

impl Rng for Fixed {
    fn next_u64(&mut self) -> u64 {
        self.0.pop_front().unwrap_or(0)
    }
}

/// Queue die faces in the order the mock draws them.
fn faces(list: &[u64]) -> Fixed {
    Fixed(list.iter().map(|f| f - 1).collect())
}

async fn start(rng: Fixed) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = tt_mock_server::serve_with_rng(listener, Box::new(rng)).await;
    });
    addr
}

async fn send(ws: &mut Ws, kind: client_message::Kind) {
    let bytes = ClientMessage { kind: Some(kind) }.encode_to_vec();
    timeout(WAIT, ws.send(Message::Binary(bytes.into())))
        .await
        .expect("send timed out")
        .expect("send failed");
}

async fn recv(ws: &mut Ws) -> server_message::Kind {
    loop {
        let frame = timeout(WAIT, ws.next())
            .await
            .expect("timed out waiting for a server message")
            .expect("socket closed")
            .expect("socket error");
        if let Message::Binary(bytes) = frame {
            match ServerMessage::decode(&bytes[..])
                .expect("undecodable frame")
                .kind
                .expect("server message has a kind")
            {
                // Sent every few seconds on a joined connection (#209).
                server_message::Kind::Heartbeat(_) => continue,
                kind => return kind,
            }
        }
    }
}

async fn recv_event(ws: &mut Ws) -> Event {
    match recv(ws).await {
        server_message::Kind::Event(e) => e,
        other => panic!("expected an event, got {other:?}"),
    }
}

async fn recv_rejected(ws: &mut Ws) -> IntentRejected {
    match recv(ws).await {
        server_message::Kind::IntentRejected(r) => r,
        other => panic!("expected a rejection, got {other:?}"),
    }
}

async fn join(addr: SocketAddr, token: &str) -> (Ws, Snapshot) {
    let (mut ws, _) = timeout(WAIT, connect_async(format!("ws://{addr}/ws")))
        .await
        .expect("connect timed out")
        .expect("connect failed");
    send(
        &mut ws,
        client_message::Kind::Hello(Hello {
            campaign_id: "campaign-mock".into(),
            session_token: token.into(),
            last_seq: 0,
            server_instance: String::new(),
        }),
    )
    .await;
    match recv(&mut ws).await {
        server_message::Kind::Snapshot(s) => (ws, s),
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

async fn use_ability(ws: &mut Ws, id: &str, source: &str, ability: &str, targets: &[&str]) {
    use_ability_mode(ws, id, source, ability, targets, RollMode::Normal).await;
}

async fn use_ability_mode(
    ws: &mut Ws,
    id: &str,
    source: &str,
    ability: &str,
    targets: &[&str],
    mode: RollMode,
) {
    send(
        ws,
        client_message::Kind::Intent(Intent {
            client_intent_id: id.into(),
            kind: Some(intent::Kind::UseAbility(UseAbilityIntent {
                source_token_id: source.into(),
                ability_id: ability.into(),
                target_token_ids: targets.iter().map(|t| t.to_string()).collect(),
                mode: mode as i32,
                ..Default::default()
            })),
        }),
    )
    .await;
}

async fn send_chat(ws: &mut Ws, text: &str) {
    send(
        ws,
        client_message::Kind::Intent(Intent {
            client_intent_id: "chat".into(),
            kind: Some(intent::Kind::Chat(ChatIntent { text: text.into() })),
        }),
    )
    .await;
}

fn resolution(e: &Event) -> &Resolution {
    match &e.kind {
        Some(event::Kind::ResolutionUpdated(r)) => r.resolution.as_ref().expect("resolution"),
        other => panic!("expected resolution_updated, got {other:?}"),
    }
}

/// Assert that this socket received a rejection with `code`.
async fn assert_rejected(ws: &mut Ws, code: &str) {
    let r = recv_rejected(ws).await;
    assert_eq!(r.code, code, "message was {:?}", r.message);
}

// ---------------------------------------------------------------- snapshots

#[tokio::test]
async fn player_snapshot_has_the_pregens_but_not_the_goblin_creature() {
    let addr = start(faces(&[])).await;
    let (_ws, s) = join(addr, "player").await;
    assert_eq!(s.role, Role::Player as i32);
    let mut ids: Vec<&str> = s.creatures.iter().map(|c| c.creature_id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        [
            "creature-brannoch",
            "creature-ilvaren",
            "creature-korvath",
            "creature-maribel",
            "creature-tamsin"
        ]
    );
    assert_eq!(s.tokens.len(), 8);
}

#[tokio::test]
async fn gm_snapshot_has_every_creature() {
    let addr = start(faces(&[])).await;
    let (_ws, s) = join(addr, "gm").await;
    assert_eq!(s.role, Role::Gm as i32);
    assert_eq!(s.creatures.len(), 7);
    assert!(s
        .creatures
        .iter()
        .any(|c| c.creature_id == "creature-goblin"));
}

#[tokio::test]
async fn token_hp_is_redacted_for_a_viewer_who_does_not_control_the_token() {
    let addr = start(faces(&[])).await;
    let tok = |s: &Snapshot, id: &str| s.tokens.iter().find(|t| t.token_id == id).unwrap().clone();

    // The player controls Aria and the pregens, so their numbers show; the
    // goblin's do not, but its health state does.
    let (_ws, s) = join(addr, "player").await;
    assert_eq!(tok(&s, "token-aria").hp_current, Some(24));
    assert_eq!(tok(&s, "token-brannoch").hp_current, Some(28));
    let goblin = tok(&s, "token-goblin");
    assert_eq!(goblin.hp_current, None);
    assert_eq!(goblin.hp_max, None);
    assert_eq!(goblin.hp_temp, None);
    assert_eq!(goblin.health_state, HealthState::Healthy as i32);

    // The GM controls everything.
    let (_ws, s) = join(addr, "gm").await;
    let goblin = tok(&s, "token-goblin");
    assert_eq!((goblin.hp_current, goblin.hp_max), (Some(9), Some(9)));
    assert_eq!(tok(&s, "token-ember-wisp").hp_current, Some(11));
}

// ----------------------------------------------------------------- attacks

#[tokio::test]
async fn hit_rolls_attack_and_damage_with_exact_values() {
    // d20 = 10 (+5 = 15 vs AC 13: hit), then d8 = 4 (+3 = 7).
    let addr = start(faces(&[10, 4])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-goblin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    assert_eq!(e.seq, 1);
    assert_eq!(e.client_intent_id, "u1");
    assert_eq!(e.actor_user_id, "mock-player");
    assert!(e.warnings.is_empty());
    let r = resolution(&e);
    assert_eq!(r.resolution_id, "res-1");
    assert_eq!(r.source_token_id, "token-brannoch");
    assert_eq!(r.ability_id, "longsword");
    assert_eq!(r.ability_name, "Longsword");
    assert_eq!(r.state, ResolutionState::Done as i32);
    assert!(r.warnings.is_empty());
    assert_eq!(r.outcomes.len(), 1);
    let o = &r.outcomes[0];
    assert_eq!(o.token_id, "token-goblin");
    assert_eq!(o.outcome, HitOutcome::Hit as i32);
    assert_eq!(o.step_index, 0);
    // The goblin's sheet is not the player's to see: no applied damage
    // (#133). Their own rolls keep every field, checked below.
    assert!(o.damage.is_empty());
    assert!(!o.dropped_to_zero);

    let attack = o.roll.as_ref().unwrap();
    assert_eq!(attack.roll_id, "roll-1-1");
    assert_eq!(attack.notation, "1d20+5");
    assert_eq!(attack.purpose, RollPurpose::Attack as i32);
    assert_eq!(attack.total, 15);
    assert_eq!(attack.dice.len(), 1);
    assert_eq!(attack.dice[0].value, 10);
    assert_eq!(attack.modifiers.len(), 1);
    assert_eq!(attack.modifiers[0].value, 5);
    assert_eq!(attack.mode, RollMode::Normal as i32);
    assert!(!attack.critical && !attack.fumble);
    assert_eq!(attack.visibility, RollVisibility::Public as i32);
    assert_eq!(attack.roller_creature_id, "creature-brannoch");
    assert_eq!(attack.roller_user_id, "mock-player");
    assert_eq!(attack.label, "Longsword attack");

    assert_eq!(o.damage_rolls.len(), 1);
    let dmg = &o.damage_rolls[0];
    assert_eq!(dmg.roll_id, "roll-1-2");
    assert_eq!(dmg.notation, "1d8+3");
    assert_eq!(dmg.purpose, RollPurpose::Damage as i32);
    assert_eq!(dmg.total, 7);
    assert_eq!(dmg.label, "Longsword damage");
    assert_eq!(dmg.roller_creature_id, "creature-brannoch");
    assert_eq!(dmg.visibility, RollVisibility::Public as i32);
}

#[tokio::test]
async fn miss_rolls_no_damage() {
    // 5 + 5 = 10 against AC 13.
    let addr = start(faces(&[5, 8])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-goblin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    let o = &resolution(&e).outcomes[0];
    assert_eq!(o.outcome, HitOutcome::Miss as i32);
    assert_eq!(o.roll.as_ref().unwrap().total, 10);
    assert!(o.damage_rolls.is_empty());
}

#[tokio::test]
async fn a_total_equal_to_armor_class_hits() {
    // 8 + 5 = 13 against AC 13: meeting AC is a hit. Then 1d8 = 4 (+3 = 7).
    let addr = start(faces(&[8, 4])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-goblin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    let o = &resolution(&e).outcomes[0];
    assert_eq!(o.roll.as_ref().unwrap().total, 13);
    assert_eq!(o.outcome, HitOutcome::Hit as i32);
    assert_eq!(o.damage_rolls.len(), 1);
    assert_eq!(o.damage_rolls[0].total, 7);
}

#[tokio::test]
async fn natural_20_is_a_critical_hit_that_doubles_dice_not_modifiers() {
    // d20 = 20, then 2d8 = 3 and 6 (+3 = 12).
    let addr = start(faces(&[20, 3, 6])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-goblin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    let o = &resolution(&e).outcomes[0];
    assert_eq!(o.outcome, HitOutcome::CriticalHit as i32);
    assert!(o.roll.as_ref().unwrap().critical);
    let dmg = &o.damage_rolls[0];
    assert_eq!(dmg.notation, "2d8+3");
    assert_eq!(dmg.dice.len(), 2);
    assert_eq!(dmg.modifiers.len(), 1);
    assert_eq!(dmg.modifiers[0].value, 3);
    assert_eq!(dmg.total, 12);
}

#[tokio::test]
async fn natural_1_is_a_fumble_and_a_miss_even_against_low_armor() {
    // Ilvaren's Fire Bolt (+5) on a natural 1 is 6; the point is the flag.
    let addr = start(faces(&[1, 5])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-ilvaren",
        "cantrip-fire-bolt",
        &["token-goblin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    let o = &resolution(&e).outcomes[0];
    assert_eq!(o.outcome, HitOutcome::Miss as i32);
    assert!(o.roll.as_ref().unwrap().fumble);
    assert!(o.damage_rolls.is_empty());
}

#[tokio::test]
async fn advantage_keeps_the_higher_die() {
    // First die 3, second 15: keeps 15, +5 = 20, a hit; then d8 = 2.
    let addr = start(faces(&[3, 15, 2])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability_mode(
        &mut ws,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-goblin"],
        RollMode::Advantage,
    )
    .await;
    let e = recv_event(&mut ws).await;
    let o = &resolution(&e).outcomes[0];
    let attack = o.roll.as_ref().unwrap();
    assert_eq!(attack.mode, RollMode::Advantage as i32);
    assert_eq!(attack.dice.len(), 2);
    assert!(attack.dice[0].dropped && !attack.dice[1].dropped);
    assert_eq!(attack.total, 20);
    assert_eq!(o.outcome, HitOutcome::Hit as i32);
    assert_eq!(o.damage_rolls[0].total, 5);
}

#[tokio::test]
async fn gm_may_attack_with_a_monster() {
    // Goblin Skulker attacks Brannoch (AC 19): 14 + bonus.
    let addr = start(faces(&[1])).await;
    let (mut ws, _) = join(addr, "gm").await;
    use_ability(
        &mut ws,
        "u1",
        "token-goblin",
        "rusty-blade",
        &["token-brannoch"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    assert_eq!(e.actor_user_id, "mock-gm");
    let r = resolution(&e);
    assert_eq!(r.outcomes[0].token_id, "token-brannoch");
    let attack = r.outcomes[0].roll.as_ref().unwrap();
    assert_eq!(attack.roller_creature_id, "creature-goblin");
    assert_eq!(attack.roller_user_id, "mock-gm");
}

#[tokio::test]
async fn scorching_ray_resolves_one_target_per_step_with_step_index() {
    // Ray 0: d20 10 (15, hit) then 2d6 = 3,4. Ray 1: d20 2 (7, miss).
    // Ray 2: d20 20 (crit) then 4d6 = 1,2,3,4. Targets: goblin, tamsin, goblin.
    let addr = start(faces(&[10, 3, 4, 2, 20, 1, 2, 3, 4])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-ilvaren",
        "scorching-ray",
        &["token-goblin", "token-tamsin", "token-goblin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    assert!(e.warnings.is_empty());
    let r = resolution(&e);
    assert!(r.warnings.is_empty());
    assert_eq!(r.outcomes.len(), 3);
    let steps: Vec<u32> = r.outcomes.iter().map(|o| o.step_index).collect();
    assert_eq!(steps, [0, 1, 2]);
    let tokens: Vec<&str> = r.outcomes.iter().map(|o| o.token_id.as_str()).collect();
    assert_eq!(tokens, ["token-goblin", "token-tamsin", "token-goblin"]);
    assert_eq!(r.outcomes[0].outcome, HitOutcome::Hit as i32);
    assert_eq!(r.outcomes[0].damage_rolls[0].total, 7);
    assert_eq!(r.outcomes[1].outcome, HitOutcome::Miss as i32);
    assert!(r.outcomes[1].damage_rolls.is_empty());
    assert_eq!(r.outcomes[2].outcome, HitOutcome::CriticalHit as i32);
    assert_eq!(r.outcomes[2].damage_rolls[0].notation, "4d6");
    assert_eq!(r.outcomes[2].damage_rolls[0].total, 10);
}

#[tokio::test]
async fn scorching_ray_ignores_extra_targets_and_skips_unlisted_steps() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-ilvaren",
        "scorching-ray",
        &[
            "token-goblin",
            "token-goblin",
            "token-goblin",
            "token-tamsin",
        ],
    )
    .await;
    let e = recv_event(&mut ws).await;
    let r = resolution(&e);
    assert_eq!(r.outcomes.len(), 3);
    let codes: Vec<&str> = e.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(codes, ["extra_targets_ignored"]);
    assert_eq!(r.warnings, e.warnings);
    // Every attack missed; the caster's token follows (a spent slot).
    assert!(matches!(
        recv_event(&mut ws).await.kind,
        Some(event::Kind::TokenUpserted(_))
    ));

    // Two targets: only steps 0 and 1 are rolled, and no warning.
    use_ability(
        &mut ws,
        "u2",
        "token-ilvaren",
        "scorching-ray",
        &["token-goblin", "token-tamsin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    assert!(e.warnings.is_empty());
    let r = resolution(&e);
    assert_eq!(r.resolution_id, "res-2");
    let steps: Vec<u32> = r.outcomes.iter().map(|o| o.step_index).collect();
    assert_eq!(steps, [0, 1]);
}

#[tokio::test]
async fn too_many_targets_warns_and_still_resolves_every_target() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-goblin", "token-tamsin"],
    )
    .await;
    let e = recv_event(&mut ws).await;
    let r = resolution(&e);
    assert_eq!(r.outcomes.len(), 2);
    assert_eq!(e.warnings.len(), 1);
    assert_eq!(e.warnings[0].code, "too_many_targets");
    assert_eq!(r.warnings, e.warnings);
}

#[tokio::test]
async fn both_connections_get_the_same_resolution_and_a_redacted_upsert() {
    let addr = start(faces(&[10, 4])).await;
    let (mut player, _) = join(addr, "player").await;
    let (mut gm, _) = join(addr, "gm").await;
    use_ability(
        &mut player,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-goblin"],
    )
    .await;
    let for_player = recv_event(&mut player).await;
    let for_gm = recv_event(&mut gm).await;
    // Same resolution, except the player gets no `damage` for the goblin.
    let mut player_view = for_player.clone();
    if let Some(event::Kind::ResolutionUpdated(u)) = player_view.kind.as_mut() {
        let o = &mut u.resolution.as_mut().unwrap().outcomes[0];
        assert!(o.damage.is_empty());
        o.damage = resolution(&for_gm).outcomes[0].damage.clone();
    }
    assert_eq!(player_view, for_gm);
    assert!(matches!(
        for_gm.kind,
        Some(event::Kind::ResolutionUpdated(_))
    ));

    // The goblin took 7 of 9: both sides get the upsert, only the GM sees HP.
    let upserted = |e: Event| match e.kind {
        Some(event::Kind::TokenUpserted(u)) => (e.seq, e.client_intent_id, u.token.unwrap()),
        other => panic!("expected token_upserted, got {other:?}"),
    };
    let (seq, intent_id, token) = upserted(recv_event(&mut player).await);
    assert_eq!((seq, intent_id.as_str()), (2, "u1"));
    assert_eq!(token.token_id, "token-goblin");
    assert_eq!(token.hp_current, None);
    assert_eq!(token.health_state, HealthState::NearDeath as i32);
    let (seq, intent_id, token) = upserted(recv_event(&mut gm).await);
    assert_eq!((seq, intent_id.as_str()), (2, "u1"));
    assert_eq!(token.hp_current, Some(2));

    // Nothing else followed the upsert: the next event is the chat.
    send_chat(&mut player, "after").await;
    for ws in [&mut player, &mut gm] {
        let next = recv_event(ws).await;
        assert_eq!(next.seq, 3);
        assert!(matches!(next.kind, Some(event::Kind::ChatPosted(_))));
    }
    let (_ws, s) = join(addr, "gm").await;
    let hp = |id: &str| {
        s.tokens
            .iter()
            .find(|t| t.token_id == id)
            .unwrap()
            .hp_current
    };
    assert_eq!(hp("token-brannoch"), Some(28));
    assert_eq!(hp("token-goblin"), Some(2));
}

#[tokio::test]
async fn resolution_and_roll_ids_are_unique_across_resolutions_and_freeform_rolls() {
    // Every ray crits (a 20, then 4d6), so each resolution makes 3 attack and
    // 3 damage rolls; one more die is left for each freeform 1d20 after it.
    let mut queue = Vec::new();
    for _ in 0..3 {
        for _ in 0..3 {
            queue.extend([20, 1, 1, 1, 1]);
        }
        queue.push(1);
    }
    let addr = start(faces(&queue)).await;
    let (mut ws, _) = join(addr, "player").await;
    let mut ids = HashSet::new();
    let mut resolutions = HashSet::new();
    for i in 0..3 {
        use_ability(
            &mut ws,
            "u",
            "token-ilvaren",
            "scorching-ray",
            &["token-goblin"; 3],
        )
        .await;
        let e = recv_event(&mut ws).await;
        let r = resolution(&e);
        assert!(resolutions.insert(r.resolution_id.clone()));
        assert_eq!(r.outcomes.len(), 3);
        for o in &r.outcomes {
            assert_eq!(o.outcome, HitOutcome::CriticalHit as i32);
            assert!(ids.insert(o.roll.as_ref().unwrap().roll_id.clone()));
            assert_eq!(o.damage_rolls.len(), 1);
            for d in &o.damage_rolls {
                assert!(ids.insert(d.roll_id.clone()));
            }
        }
        // A freeform roll between resolutions must not collide either.
        send(
            &mut ws,
            client_message::Kind::Intent(Intent {
                client_intent_id: format!("f{i}"),
                kind: Some(intent::Kind::RollDice(tt_contracts::v1::RollDiceIntent {
                    notation: "1d20".into(),
                    ..Default::default()
                })),
            }),
        )
        .await;
        let mut e = recv_event(&mut ws).await;
        // A resolution also upserts the goblin it knocked down and the
        // caster's token (a spent slot).
        while matches!(e.kind, Some(event::Kind::TokenUpserted(_))) {
            e = recv_event(&mut ws).await;
        }
        match e.kind {
            Some(event::Kind::DiceRolled(d)) => {
                assert!(ids.insert(d.roll.unwrap().roll_id));
            }
            other => panic!("expected dice_rolled, got {other:?}"),
        }
    }
    // Per resolution 3 attack + 3 damage ids, plus one freeform id.
    assert_eq!(ids.len(), 3 * (6 + 1));
}

// -------------------------------------------------------------- rejections

/// Each case combines two faults and expects the code for the earlier check.
#[tokio::test]
async fn rejection_order_is_permission_then_ability_then_targets() {
    let addr = start(faces(&[])).await;
    let (mut player, _) = join(addr, "player").await;
    // Permission beats the ability and target lookups.
    use_ability(&mut player, "o1", "token-goblin", "fireball", &[]).await;
    assert_rejected(&mut player, "not_permitted").await;
    use_ability(
        &mut player,
        "o2",
        "token-goblin",
        "rusty-blade",
        &["token-nobody"],
    )
    .await;
    assert_rejected(&mut player, "not_permitted").await;
    // The ability lookup beats the target checks.
    use_ability(&mut player, "o3", "token-brannoch", "fireball", &[]).await;
    assert_rejected(&mut player, "unknown_ability").await;
    use_ability(
        &mut player,
        "o4",
        "token-brannoch",
        "fireball",
        &["token-nobody"],
    )
    .await;
    assert_rejected(&mut player, "unknown_ability").await;
    // Target checks come before the steps are looked at.
    use_ability(&mut player, "o5", "token-maribel", "cure-wounds", &[]).await;
    assert_rejected(&mut player, "no_targets").await;
    use_ability(
        &mut player,
        "o6",
        "token-maribel",
        "cure-wounds",
        &["token-nobody"],
    )
    .await;
    assert_rejected(&mut player, "unknown_target").await;
    // The GM's missing-token check also precedes everything after it.
    let (mut gm, _) = join(addr, "gm").await;
    use_ability(&mut gm, "o7", "token-nobody", "fireball", &[]).await;
    assert_rejected(&mut gm, "unknown_token").await;
}

#[tokio::test]
async fn player_not_controlling_the_source_token_is_not_permitted() {
    let addr = start(faces(&[])).await;
    let (mut player, _) = join(addr, "player").await;
    let (mut gm, _) = join(addr, "gm").await;
    use_ability(
        &mut player,
        "u1",
        "token-goblin",
        "rusty-blade",
        &["token-brannoch"],
    )
    .await;
    let r = recv_rejected(&mut player).await;
    assert_eq!(
        (r.code.as_str(), r.client_intent_id.as_str()),
        ("not_permitted", "u1")
    );

    // Rejections go to the sender only: the GM sees only the next chat, and
    // the rejection used no seq.
    send_chat(&mut player, "x").await;
    assert_eq!(recv_event(&mut gm).await.seq, 1);
}

#[tokio::test]
async fn player_naming_a_missing_source_token_is_not_permitted() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-nobody",
        "longsword",
        &["token-goblin"],
    )
    .await;
    assert_rejected(&mut ws, "not_permitted").await;
}

#[tokio::test]
async fn gm_naming_a_missing_source_token_is_unknown_token() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "gm").await;
    use_ability(
        &mut ws,
        "u1",
        "token-nobody",
        "longsword",
        &["token-goblin"],
    )
    .await;
    assert_rejected(&mut ws, "unknown_token").await;
}

#[tokio::test]
async fn source_token_without_a_creature_is_no_creature() {
    let addr = start(faces(&[])).await;
    // token-aria has no creature, and mock-player controls it.
    let (mut ws, _) = join(addr, "player").await;
    use_ability(&mut ws, "u1", "token-aria", "whatever", &["token-goblin"]).await;
    assert_rejected(&mut ws, "no_creature").await;
}

#[tokio::test]
async fn ability_not_on_the_creature_is_unknown_ability() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-brannoch",
        "fireball",
        &["token-goblin"],
    )
    .await;
    assert_rejected(&mut ws, "unknown_ability").await;
}

#[tokio::test]
async fn creature_targeting_ability_without_targets_is_no_targets() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(&mut ws, "u1", "token-brannoch", "longsword", &[]).await;
    assert_rejected(&mut ws, "no_targets").await;
}

#[tokio::test]
async fn missing_or_creatureless_target_is_unknown_target() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "player").await;
    use_ability(
        &mut ws,
        "u1",
        "token-brannoch",
        "longsword",
        &["token-nobody"],
    )
    .await;
    assert_rejected(&mut ws, "unknown_target").await;
    // token-aria exists but has no creature.
    use_ability(
        &mut ws,
        "u2",
        "token-brannoch",
        "longsword",
        &["token-aria"],
    )
    .await;
    assert_rejected(&mut ws, "unknown_target").await;
    // One bad entry among good ones rejects the whole intent.
    use_ability(
        &mut ws,
        "u3",
        "token-brannoch",
        "longsword",
        &["token-goblin", "token-nobody"],
    )
    .await;
    assert_rejected(&mut ws, "unknown_target").await;
}

#[tokio::test]
async fn an_ability_with_no_steps_resolves_with_no_outcomes() {
    let addr = start(faces(&[])).await;
    let (mut ws, _) = join(addr, "player").await;
    // Action Surge targets self and has no steps: nothing rolls, nothing changes.
    use_ability(&mut ws, "u1", "token-brannoch", "action-surge", &[]).await;
    let e = recv_event(&mut ws).await;
    let r = resolution(&e);
    assert_eq!(r.state, ResolutionState::Done as i32);
    assert!(r.outcomes.is_empty() && r.warnings.is_empty());

    // Rejections used no seq; the resolution used seq 1.
    send_chat(&mut ws, "x").await;
    assert_eq!(recv_event(&mut ws).await.seq, 2);
}

#[tokio::test]
async fn a_monsters_rolls_lose_their_dice_for_the_player_but_not_the_gm() {
    // The goblin hits Brannoch (the player's own token, so the player sees
    // the applied damage) with 1 (+bonus) against AC 19 as a miss or hit;
    // either way the attack roll is the goblin's.
    let addr = start(faces(&[19, 3])).await;
    let (mut player, _) = join(addr, "player").await;
    let (mut gm, _) = join(addr, "gm").await;
    use_ability(
        &mut gm,
        "u1",
        "token-goblin",
        "rusty-blade",
        &["token-brannoch"],
    )
    .await;
    let seen = recv_event(&mut player).await;
    let full = recv_event(&mut gm).await;
    let (os, og) = (
        &resolution(&seen).outcomes[0],
        &resolution(&full).outcomes[0],
    );
    let (a, b) = (os.roll.as_ref().unwrap(), og.roll.as_ref().unwrap());
    assert!(!b.dice.is_empty() && !b.modifiers.is_empty() && !b.notation.is_empty());
    assert!(a.dice.is_empty() && a.modifiers.is_empty() && a.notation.is_empty());
    assert_eq!(
        (a.total, a.critical, a.fumble, &a.roll_id, &a.label, a.mode),
        (b.total, b.critical, b.fumble, &b.roll_id, &b.label, b.mode)
    );
    assert_eq!(a.roller_creature_id, "creature-goblin");
    assert_eq!(os.damage_rolls.len(), og.damage_rolls.len());
    for (x, y) in os.damage_rolls.iter().zip(&og.damage_rolls) {
        assert!(x.dice.is_empty() && x.modifiers.is_empty() && x.notation.is_empty());
        assert_eq!(x.total, y.total);
    }
    // Brannoch is the player's: the applied damage on their own token stays.
    assert_eq!(os.damage, og.damage);
}

#[tokio::test]
async fn a_monsters_sheet_warnings_are_stripped_for_the_player() {
    let addr = start(faces(&[5, 3])).await;
    let (mut player, _) = join(addr, "player").await;
    let (mut gm, _) = join(addr, "gm").await;
    use_ability(
        &mut gm,
        "u1",
        "token-goblin",
        "rusty-blade",
        &["token-brannoch", "token-tamsin"],
    )
    .await;
    let seen = recv_event(&mut player).await;
    let full = recv_event(&mut gm).await;
    assert_eq!(full.warnings[0].code, "too_many_targets");
    assert_eq!(resolution(&full).warnings, full.warnings);
    assert!(seen.warnings.is_empty());
    assert!(resolution(&seen).warnings.is_empty());
}

// ---- Levelled spells (#210, ADR 0020), through the mock's game logic with
// the seed's spells given spell levels (the seed itself has none yet).

mod spell_levels {
    use super::*;
    use tt_contracts::v1::{Creature, Token};
    use tt_mock_server::parity::ParityGame;

    const GM: &str = "mock-gm";
    const PL: &str = "mock-player";

    fn level(cs: &mut [Creature], creature: &str, ability: &str, spell_level: u32, extra: u32) {
        let a = cs
            .iter_mut()
            .find(|c| c.creature_id == creature)
            .and_then(|c| c.abilities.iter_mut().find(|a| a.ability_id == ability))
            .expect("the seed has that ability");
        a.spell_level = spell_level;
        if let Some(t) = a.targeting.as_mut() {
            t.extra_targets_per_slot_level = extra;
        }
    }

    /// Bless (1st, +1 per level), cure wounds (1st), cure wounds at 2nd
    /// (2nd), magic missile (1st) and scorching ray (2nd).
    fn levelled(cs: &mut Vec<Creature>, _: &mut Vec<Token>) {
        level(cs, "creature-maribel", "bless", 1, 1);
        level(cs, "creature-maribel", "cure-wounds", 1, 0);
        level(cs, "creature-maribel", "cure-wounds-2", 2, 0);
        level(cs, "creature-korvath", "cure-wounds", 1, 0);
        level(cs, "creature-ilvaren", "magic-missile", 1, 0);
        level(cs, "creature-ilvaren", "scorching-ray", 2, 0);
    }

    fn game() -> ParityGame {
        ParityGame::new(Box::new(faces(&[])), levelled)
    }

    fn cast(source: &str, ability: &str, targets: &[&str], slot_level: u32) -> Intent {
        Intent {
            client_intent_id: "c1".into(),
            kind: Some(intent::Kind::UseAbility(UseAbilityIntent {
                source_token_id: source.into(),
                ability_id: ability.into(),
                target_token_ids: targets.iter().map(|s| s.to_string()).collect(),
                slot_level,
                ..Default::default()
            })),
        }
    }

    fn slot(g: &ParityGame, token: &str, key: &str) -> i32 {
        let s = g.snapshot(GM);
        let t = s.tokens.iter().find(|t| t.token_id == token).unwrap();
        t.resources.iter().find(|r| r.key == key).unwrap().current
    }

    /// Refused with `code`, with no event and no change.
    fn refused(g: &mut ParityGame, who: &str, i: Intent, code: &str) {
        let before = g.snapshot(GM);
        let (got, message) = g.apply(who, i).expect_err("refused");
        assert_eq!(got, code, "{message}");
        assert!(!message.is_empty());
        assert_eq!(g.snapshot(GM), before, "nothing changed");
    }

    fn warning_codes(events: &[Event]) -> Vec<&str> {
        events[0].warnings.iter().map(|w| w.code.as_str()).collect()
    }

    const FOUR: [&str; 4] = [
        "token-brannoch",
        "token-tamsin",
        "token-korvath",
        "token-ilvaren",
    ];

    #[test]
    fn bless_on_four_targets_is_refused_for_the_player_and_the_gm() {
        let mut g = game();
        refused(
            &mut g,
            PL,
            cast("token-maribel", "bless", &FOUR, 0),
            "over_target_limit",
        );
        refused(
            &mut g,
            GM,
            cast("token-maribel", "bless", &FOUR, 0),
            "over_target_limit",
        );
        // The limit comes before the target lookup.
        let junk = ["a", "b", "c", "d"];
        refused(
            &mut g,
            PL,
            cast("token-maribel", "bless", &junk, 0),
            "over_target_limit",
        );
        let events = g
            .apply(PL, cast("token-maribel", "bless", &FOUR[..3], 0))
            .unwrap();
        assert!(warning_codes(&events).is_empty());
        assert_eq!(slot(&g, "token-maribel", "spell_slot_1"), 3);
    }

    #[test]
    fn bless_at_level_2_takes_four_targets_and_spends_a_2nd_level_slot() {
        let mut g = game();
        let events = g
            .apply(PL, cast("token-maribel", "bless", &FOUR, 2))
            .unwrap();
        assert!(warning_codes(&events).is_empty());
        assert_eq!(slot(&g, "token-maribel", "spell_slot_1"), 4);
        assert_eq!(slot(&g, "token-maribel", "spell_slot_2"), 1);
    }

    #[test]
    fn a_slot_level_with_no_slot_is_refused() {
        let mut g = game();
        refused(
            &mut g,
            PL,
            cast("token-maribel", "bless", &FOUR[..1], 3),
            "bad_slot_level",
        );
        // Korvath has three 1st-level slots: the fourth cure wounds at its
        // own level is refused, not warned.
        for _ in 0..3 {
            g.apply(
                PL,
                cast("token-korvath", "cure-wounds", &["token-tamsin"], 0),
            )
            .unwrap();
        }
        refused(
            &mut g,
            PL,
            cast("token-korvath", "cure-wounds", &["token-tamsin"], 0),
            "bad_slot_level",
        );
    }

    #[test]
    fn slot_levels_below_the_spell_above_9_or_on_a_non_spell_are_refused() {
        let mut g = game();
        let one = ["token-tamsin"];
        refused(
            &mut g,
            PL,
            cast("token-maribel", "cure-wounds-2", &one, 1),
            "bad_slot_level",
        );
        refused(
            &mut g,
            PL,
            cast("token-maribel", "cure-wounds", &one, 10),
            "bad_slot_level",
        );
        refused(
            &mut g,
            PL,
            cast("token-maribel", "cantrip-sacred-flame", &one, 1),
            "bad_slot_level",
        );
    }

    #[test]
    fn magic_missile_on_four_targets_is_refused_and_scorching_ray_ignores_extras() {
        let mut g = game();
        refused(
            &mut g,
            PL,
            cast("token-ilvaren", "magic-missile", &FOUR, 0),
            "over_target_limit",
        );
        let events = g
            .apply(PL, cast("token-ilvaren", "scorching-ray", &FOUR, 0))
            .unwrap();
        assert_eq!(warning_codes(&events), ["extra_targets_ignored"]);
        assert_eq!(slot(&g, "token-ilvaren", "spell_slot_2"), 1);
    }
}
