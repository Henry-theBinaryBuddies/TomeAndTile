use tt_contracts::v1::{
    client_message, effect_step, event, intent, server_message, Ability, AssetRef, AttackStep,
    ClientMessage, Creature, CreatureSize, CreatureUpserted, DamageApplied, DamagePart, DamageType,
    EffectStep, Event, EventUndone, Grid, GridKind, HitOutcome, IntentRejected, Level, PingIntent,
    Pinged, Resolution, ResolutionState, ResolutionUpdated, Role, RollResult, Scene, SceneUpserted,
    ServerMessage, Snapshot, TargetOutcome, Token, TokenMoved, TokenRemoved, TokenUpserted, Vec2,
    Wall, WallKind,
};

use super::*;
use crate::camera::{Camera, MAX_ZOOM, MIN_ZOOM};
use crate::draw::{color_for_id, DrawItem, DrawList, GlowShape};
use crate::wire::encode_hello;

// ------------------------------------------------------------------ builders

fn v2(x: f32, y: f32) -> Option<Vec2> {
    Some(Vec2 { x, y })
}

fn scene(id: &str, cell: f32) -> Scene {
    Scene {
        scene_id: id.into(),
        campaign_id: "c".into(),
        name: "s".into(),
        grid: Some(Grid {
            kind: GridKind::Square as i32,
            cell_size: cell,
            ..Default::default()
        }),
        levels: vec![Level {
            level_id: "L1".into(),
            ..Default::default()
        }],
        walls: vec![],
    }
}

fn token(id: &str, x: f32, y: f32, size: CreatureSize, controllers: &[&str]) -> Token {
    Token {
        token_id: id.into(),
        scene_id: "S".into(),
        level_id: "L1".into(),
        position: v2(x, y),
        size: size as i32,
        controller_user_ids: controllers.iter().map(|s| (*s).to_owned()).collect(),
        ..Default::default()
    }
}

fn snapshot(user: &str, role: Role, tokens: Vec<Token>) -> Snapshot {
    Snapshot {
        seq: 5,
        user_id: user.into(),
        role: role as i32,
        scenes: vec![scene("S", 70.0)],
        tokens,
        active_scene_id: "S".into(),
        ..Default::default()
    }
}

fn model_as(user: &str, role: Role, tokens: Vec<Token>) -> Model {
    let mut m = Model::new(0xabc);
    m.apply_snapshot(snapshot(user, role, tokens));
    m.resize(800.0, 600.0);
    // Make screen == world for easy arithmetic in the tests.
    m.camera = Camera {
        origin: Pt::new(0.0, 0.0),
        zoom: 1.0,
        width: 800.0,
        height: 600.0,
    };
    m.needs_fit = false;
    m
}

fn event_of(kind: event::Kind) -> Event {
    Event {
        seq: 6,
        kind: Some(kind),
        ..Default::default()
    }
}

fn moved(token_id: &str, x: f32, y: f32) -> Event {
    event_of(event::Kind::TokenMoved(TokenMoved {
        token_id: token_id.into(),
        path: vec![Vec2 { x, y }],
        ..Default::default()
    }))
}

fn moved_for(token_id: &str, x: f32, y: f32, intent: &str) -> Event {
    let mut e = moved(token_id, x, y);
    e.client_intent_id = intent.into();
    e
}

fn server_bytes(kind: server_message::Kind) -> Vec<u8> {
    ServerMessage { kind: Some(kind) }.encode_to_vec()
}

fn decode_move(bytes: &[u8]) -> (String, tt_contracts::v1::MoveTokenIntent) {
    let msg = ClientMessage::decode(bytes).expect("decodes");
    let Some(client_message::Kind::Intent(i)) = msg.kind else {
        panic!("not an intent");
    };
    let Some(intent::Kind::MoveToken(m)) = i.kind else {
        panic!("not a move");
    };
    (i.client_intent_id, m)
}

fn pos(m: &Model, id: &str) -> (f32, f32) {
    let p = m.token(id).unwrap().position.unwrap();
    (p.x, p.y)
}

/// Drag a token from screen `from` to `to` and release at `now`.
fn drag(m: &mut Model, from: (f64, f64), to: (f64, f64), now: f64) -> Option<Vec<u8>> {
    m.pointer_down(from.0, from.1, 0);
    m.pointer_move((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    m.pointer_move(to.0, to.1);
    m.pointer_up(to.0, to.1, now)
}

// ------------------------------------------------------- snapshot and events

#[test]
fn snapshot_builds_state() {
    let m = model_as(
        "u1",
        Role::Player,
        vec![token("a", 105.0, 105.0, CreatureSize::Medium, &["u1"])],
    );
    assert_eq!(m.user_id(), "u1");
    assert_eq!(m.token_count(), 1);
    assert_eq!(m.active_scene().unwrap().scene_id, "S");
    assert_eq!(m.current_level().unwrap().level_id, "L1");
    assert_eq!(m.last_seq(), 5);
    assert_eq!(m.grid().cell, 70.0);
}

#[test]
fn snapshot_replaces_previous_state() {
    let mut m = model_as(
        "u1",
        Role::Gm,
        vec![token("a", 0.0, 0.0, CreatureSize::Medium, &[])],
    );
    m.apply_snapshot(snapshot(
        "u1",
        Role::Gm,
        vec![token("b", 0.0, 0.0, CreatureSize::Medium, &[])],
    ));
    assert!(m.token("a").is_none());
    assert!(m.token("b").is_some());
}

#[test]
fn token_upsert_inserts_then_replaces() {
    let mut m = model_as("u", Role::Gm, vec![]);
    let up = |x| {
        event_of(event::Kind::TokenUpserted(TokenUpserted {
            token: Some(token("t", x, 0.0, CreatureSize::Medium, &[])),
        }))
    };
    m.apply_event(up(10.0));
    m.apply_event(up(20.0));
    assert_eq!(m.token_count(), 1);
    assert_eq!(pos(&m, "t"), (20.0, 0.0));
}

#[test]
fn token_removed_and_moved_apply() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![
            token("a", 0.0, 0.0, CreatureSize::Medium, &[]),
            token("b", 0.0, 0.0, CreatureSize::Medium, &[]),
        ],
    );
    m.apply_event(moved("a", 300.0, 200.0));
    assert_eq!(pos(&m, "a"), (300.0, 200.0));
    m.apply_event(event_of(event::Kind::TokenRemoved(TokenRemoved {
        token_id: "b".into(),
    })));
    assert!(m.token("b").is_none());
    assert_eq!(m.token_count(), 1);
}

#[test]
fn token_moved_uses_last_waypoint_and_level() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("a", 0.0, 0.0, CreatureSize::Medium, &[])],
    );
    m.apply_event(event_of(event::Kind::TokenMoved(TokenMoved {
        token_id: "a".into(),
        path: vec![Vec2 { x: 1.0, y: 1.0 }, Vec2 { x: 5.0, y: 6.0 }],
        level_id: "L2".into(),
        distance_feet: 5.0,
    })));
    assert_eq!(pos(&m, "a"), (5.0, 6.0));
    assert_eq!(m.token("a").unwrap().level_id, "L2");
}

#[test]
fn scene_upserted_adds_and_updates() {
    let mut m = model_as("u", Role::Gm, vec![]);
    let up = |cell| {
        event_of(event::Kind::SceneUpserted(SceneUpserted {
            scene: Some(scene("S", cell)),
        }))
    };
    m.apply_event(up(100.0));
    assert_eq!(m.grid().cell, 100.0);
    m.apply_event(event_of(event::Kind::SceneUpserted(SceneUpserted {
        scene: Some(scene("S2", 50.0)),
    })));
    assert_eq!(m.active_scene().unwrap().scene_id, "S");
}

#[test]
fn unrelated_events_are_ignored() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("a", 1.0, 2.0, CreatureSize::Medium, &[])],
    );
    m.apply_event(event_of(event::Kind::ChatPosted(
        tt_contracts::v1::ChatPosted::default(),
    )));
    m.apply_event(Event::default());
    assert_eq!(pos(&m, "a"), (1.0, 2.0));
    assert_eq!(m.last_seq(), 6);
}

// ----------------------------------------------------------- hostile input

#[test]
fn events_for_unknown_tokens_are_harmless() {
    let mut m = model_as("u", Role::Gm, vec![]);
    m.apply_event(moved("ghost", 1.0, 1.0));
    m.apply_event(event_of(event::Kind::TokenRemoved(TokenRemoved {
        token_id: "ghost".into(),
    })));
    m.apply_event(event_of(event::Kind::TokenMoved(TokenMoved {
        token_id: "ghost".into(),
        ..Default::default()
    })));
    assert_eq!(m.token_count(), 0);
}

#[test]
fn non_finite_numbers_are_rejected() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("a", 7.0, 8.0, CreatureSize::Medium, &[])],
    );
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        m.apply_event(moved("a", bad, 1.0));
        m.apply_event(moved("a", 1.0, bad));
        m.apply_event(event_of(event::Kind::TokenUpserted(TokenUpserted {
            token: Some(token("a", bad, 0.0, CreatureSize::Medium, &[])),
        })));
        m.apply_event(event_of(event::Kind::TokenUpserted(TokenUpserted {
            token: Some(token("new", 0.0, bad, CreatureSize::Medium, &[])),
        })));
    }
    assert_eq!(pos(&m, "a"), (7.0, 8.0));
    assert!(m.token("new").is_none());
    let mut s = snapshot(
        "u",
        Role::Gm,
        vec![token("n", f32::NAN, 0.0, CreatureSize::Medium, &[])],
    );
    s.scenes[0].grid.as_mut().unwrap().cell_size = f32::NAN;
    m.apply_snapshot(s);
    assert_eq!(m.token_count(), 0);
    assert_eq!(m.grid().cell, DEFAULT_CELL);
    let _ = m.draw_list();
}

#[test]
fn huge_coordinates_are_clamped() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("a", 0.0, 0.0, CreatureSize::Medium, &[])],
    );
    m.apply_event(moved("a", 3.0e38, -3.0e38));
    let (x, y) = pos(&m, "a");
    assert!(
        f64::from(x) <= crate::camera::COORD_LIMIT && f64::from(y) >= -crate::camera::COORD_LIMIT
    );
    let _ = m.draw_list();
}

#[test]
fn bad_grid_sizes_fall_back() {
    for bad in [0.0_f32, -5.0, 0.5, f32::INFINITY, 1.0e9] {
        let mut m = model_as("u", Role::Gm, vec![]);
        m.apply_event(event_of(event::Kind::SceneUpserted(SceneUpserted {
            scene: Some(scene("S", bad)),
        })));
        assert_eq!(m.grid().cell, DEFAULT_CELL, "cell {bad}");
        assert!(m.draw_list().items.len() <= MAX_GRID_LINES + 8);
    }
}

#[test]
fn tokens_without_ids_and_scenes_without_ids_are_dropped() {
    let mut s = snapshot(
        "u",
        Role::Gm,
        vec![token("", 0.0, 0.0, CreatureSize::Medium, &[])],
    );
    s.scenes.push(Scene::default());
    let mut m = Model::new(1);
    m.apply_snapshot(s);
    assert_eq!(m.token_count(), 0);
    m.apply_event(event_of(event::Kind::SceneUpserted(SceneUpserted {
        scene: Some(Scene::default()),
    })));
    assert_eq!(m.active_scene().unwrap().scene_id, "S");
}

#[test]
fn no_scene_draws_nothing_and_never_panics() {
    let mut m = Model::new(1);
    m.resize(100.0, 100.0);
    assert!(m.draw_list().items.is_empty());
    m.pointer_down(1.0, 1.0, 0);
    m.pointer_move(2.0, 2.0);
    assert!(m.pointer_up(2.0, 2.0, 0.0).is_none());
    m.wheel(1.0, 1.0, 10.0);
    assert!(m.take_image_requests().is_empty());
}

#[test]
fn garbage_bytes_are_errors_or_ignored_never_panics() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("a", 0.0, 0.0, CreatureSize::Medium, &[])],
    );
    // Deterministic pseudo-random garbage (xorshift), no rand crate.
    let mut s: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for len in 0..300 {
        let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let _ = m.apply_server_message(&bytes);
    }
    // Truncations of a valid message.
    let valid = server_bytes(server_message::Kind::Snapshot(snapshot(
        "u",
        Role::Gm,
        vec![token("z", 1.0, 1.0, CreatureSize::Large, &[])],
    )));
    for cut in 0..valid.len() {
        let _ = m.apply_server_message(&valid[..cut]);
    }
    assert!(m.apply_server_message(&[0xff, 0xff, 0xff]).is_err());
    let _ = m.draw_list();
}

#[test]
fn bad_bytes_leave_model_untouched() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("a", 9.0, 9.0, CreatureSize::Medium, &[])],
    );
    assert!(m.apply_server_message(&[0x0a, 0xff]).is_err());
    assert_eq!(m.token_count(), 1);
    assert_eq!(pos(&m, "a"), (9.0, 9.0));
}

#[test]
fn server_message_dispatch() {
    let mut m = Model::new(1);
    let snap = server_bytes(server_message::Kind::Snapshot(snapshot(
        "u",
        Role::Gm,
        vec![token("a", 0.0, 0.0, CreatureSize::Medium, &[])],
    )));
    assert_eq!(m.apply_server_message(&snap), Ok(Applied::Snapshot));
    let ev = server_bytes(server_message::Kind::Event(moved("a", 70.0, 70.0)));
    assert_eq!(m.apply_server_message(&ev), Ok(Applied::Event));
    assert_eq!(pos(&m, "a"), (70.0, 70.0));
    let rej = server_bytes(server_message::Kind::IntentRejected(IntentRejected {
        client_intent_id: "x".into(),
        code: "not_permitted".into(),
        message: "no".into(),
    }));
    // "x" is not one of this renderer's moves, so it is remembered but not reported.
    assert_eq!(m.apply_server_message(&rej), Ok(Applied::Ignored));
    assert_eq!(m.last_rejection().unwrap().client_intent_id, "x");
    let media = server_bytes(server_message::Kind::MediaToken(Default::default()));
    assert_eq!(m.apply_server_message(&media), Ok(Applied::Ignored));
    assert_eq!(m.apply_server_message(&[]), Ok(Applied::Ignored));
}

// ------------------------------------------------------------------- camera

#[test]
fn camera_round_trip() {
    let mut cam = Camera::default();
    cam.set_viewport(800.0, 600.0);
    cam.origin = Pt::new(-123.5, 456.25);
    cam.zoom = 0.37;
    for (x, y) in [(0.0, 0.0), (10.0, 20.0), (-5000.0, 9000.0), (799.0, 599.0)] {
        let s = cam.world_to_screen(Pt::new(x, y));
        let w = cam.screen_to_world(s);
        assert!((w.x - x).abs() < 1e-9 && (w.y - y).abs() < 1e-9);
        let back = cam.world_to_screen(cam.screen_to_world(Pt::new(x, y)));
        assert!((back.x - x).abs() < 1e-9 && (back.y - y).abs() < 1e-9);
    }
}

#[test]
fn zoom_about_keeps_the_point_fixed() {
    let mut cam = Camera::default();
    cam.set_viewport(800.0, 600.0);
    cam.origin = Pt::new(100.0, 50.0);
    let anchor = Pt::new(300.0, 200.0);
    let before = cam.screen_to_world(anchor);
    for f in [1.5, 0.5, 2.0, 0.9, 1.1] {
        cam.zoom_about(anchor, f);
        let after = cam.screen_to_world(anchor);
        assert!((after.x - before.x).abs() < 1e-6 && (after.y - before.y).abs() < 1e-6);
    }
}

#[test]
fn zoom_is_clamped() {
    let mut cam = Camera::default();
    cam.set_viewport(800.0, 600.0);
    for _ in 0..200 {
        cam.zoom_about(Pt::new(10.0, 10.0), 2.0);
    }
    assert_eq!(cam.zoom, MAX_ZOOM);
    for _ in 0..400 {
        cam.zoom_about(Pt::new(10.0, 10.0), 0.5);
    }
    assert_eq!(cam.zoom, MIN_ZOOM);
}

#[test]
fn camera_ignores_non_finite_input() {
    let mut cam = Camera::default();
    cam.set_viewport(800.0, 600.0);
    let before = cam;
    cam.zoom_about(Pt::new(f64::NAN, 0.0), 2.0);
    cam.zoom_about(Pt::new(0.0, 0.0), f64::INFINITY);
    cam.zoom_about(Pt::new(0.0, 0.0), -1.0);
    cam.pan_by_screen(f64::NAN, 1.0);
    cam.set_viewport(f64::NAN, 1.0);
    cam.fit(Pt::new(f64::NAN, 0.0), Pt::new(1.0, 1.0), 0.0);
    assert_eq!(cam, before);
}

#[test]
fn pan_moves_the_world_with_the_pointer() {
    let mut m = model_as("u", Role::Player, vec![]);
    m.pointer_down(100.0, 100.0, 0);
    m.pointer_move(150.0, 130.0);
    m.pointer_up(150.0, 130.0, 0.0);
    // Dragging right/down shows more of the top-left: origin moves up-left.
    assert_eq!(m.camera().origin, Pt::new(-50.0, -30.0));
}

#[test]
fn wheel_zooms_about_the_pointer() {
    let mut m = model_as("u", Role::Player, vec![]);
    let anchor = Pt::new(400.0, 300.0);
    let w = m.camera().screen_to_world(anchor);
    m.wheel(anchor.x, anchor.y, -200.0);
    assert!(m.camera().zoom > 1.0);
    let w2 = m.camera().screen_to_world(anchor);
    assert!((w.x - w2.x).abs() < 1e-6 && (w.y - w2.y).abs() < 1e-6);
    m.wheel(f64::NAN, 0.0, 1.0);
    m.wheel(0.0, 0.0, f64::NAN);
}

#[test]
fn initial_fit_frames_the_content_once_sized() {
    let mut m = Model::new(1);
    m.apply_snapshot(snapshot(
        "u",
        Role::Gm,
        vec![token("a", 105.0, 105.0, CreatureSize::Medium, &[])],
    ));
    // No viewport yet: nothing happens, and nothing panics.
    assert_eq!(m.camera().zoom, 1.0);
    m.resize(1000.0, 600.0);
    let (min, max) = m.camera().visible_world();
    assert!(min.x <= 0.0 && min.y <= 0.0 && max.x >= 840.0 && max.y >= 560.0);
    // After the user zooms, a later resize does not re-fit.
    m.wheel(0.0, 0.0, -300.0);
    let z = m.camera().zoom;
    m.resize(900.0, 500.0);
    assert_eq!(m.camera().zoom, z);
}

#[test]
fn fit_happens_when_the_snapshot_arrives_after_the_resize() {
    // The order in the web page: the host sizes the canvas first, the server's
    // Snapshot arrives later. The scene must be framed on arrival, not at the next resize.
    let mut m = Model::new(1);
    m.resize(1000.0, 600.0);
    assert_eq!(m.camera().zoom, 1.0);
    m.apply_snapshot(snapshot(
        "u",
        Role::Gm,
        vec![token("a", 105.0, 105.0, CreatureSize::Medium, &[])],
    ));
    let (min, max) = m.camera().visible_world();
    assert!(min.x <= 0.0 && min.y <= 0.0 && max.x >= 840.0 && max.y >= 560.0);
    assert_ne!(m.camera().zoom, 1.0);
    // A reconnect's Snapshot for the same scene does not move a camera the user placed.
    m.wheel(0.0, 0.0, -300.0);
    let (z, o) = (m.camera().zoom, m.camera().origin);
    m.apply_snapshot(snapshot("u", Role::Gm, vec![]));
    assert_eq!((m.camera().zoom, m.camera().origin), (z, o));
}

fn snapshot_with_unsized_map() -> Snapshot {
    let mut s = snapshot("u", Role::Gm, vec![]);
    s.scenes[0].levels[0].background = Some(AssetRef {
        url: "https://x/map.png".into(),
        ..Default::default()
    });
    s
}

#[test]
fn fit_waits_for_an_unsized_map_image_then_frames_the_map() {
    let mut m = Model::new(1);
    m.resize(1000.0, 500.0);
    m.apply_snapshot(snapshot_with_unsized_map());
    // The map's size is unknown until its image loads: do not frame the tokens instead.
    assert_eq!(m.camera().zoom, 1.0);
    m.mark_image_loaded("https://x/map.png", 2000, 1000);
    let (min, max) = m.camera().visible_world();
    assert!(min.x <= 0.0 && max.x >= 2000.0 && min.y <= 0.0 && max.y >= 1000.0);
}

#[test]
fn fit_falls_back_to_the_tokens_when_the_map_image_fails() {
    let mut m = Model::new(1);
    m.resize(1000.0, 500.0);
    m.apply_snapshot(snapshot_with_unsized_map());
    assert_eq!(m.camera().zoom, 1.0);
    m.mark_image_failed("https://x/map.png");
    assert_ne!(m.camera().zoom, 1.0);
}

#[test]
fn map_size_from_asset_frames_the_map() {
    let mut s = snapshot("u", Role::Gm, vec![]);
    s.scenes[0].levels[0].background = Some(AssetRef {
        url: "https://x/map.png".into(),
        width: 2000,
        height: 1000,
        ..Default::default()
    });
    let mut m = Model::new(1);
    m.apply_snapshot(s);
    m.resize(1000.0, 500.0);
    let (min, max) = m.camera().visible_world();
    assert!(min.x <= 0.0 && max.x >= 2000.0 && min.y <= 0.0 && max.y >= 1000.0);
}

// --------------------------------------------------------------- hit-testing

#[test]
fn hit_test_finds_topmost() {
    let m = model_as(
        "u",
        Role::Gm,
        vec![
            token("under", 200.0, 200.0, CreatureSize::Medium, &[]),
            token("over", 220.0, 200.0, CreatureSize::Medium, &[]),
        ],
    );
    assert_eq!(m.hit_test(Pt::new(210.0, 200.0)), Some("over"));
    assert_eq!(m.hit_test(Pt::new(170.0, 200.0)), Some("under"));
    assert_eq!(m.hit_test(Pt::new(500.0, 500.0)), None);
    assert_eq!(m.hit_test(Pt::new(f64::NAN, 0.0)), None);
}

#[test]
fn hit_test_uses_token_size() {
    let m = model_as(
        "u",
        Role::Gm,
        vec![
            token("big", 300.0, 300.0, CreatureSize::Large, &[]),
            token("small", 600.0, 300.0, CreatureSize::Medium, &[]),
        ],
    );
    // Large = 2 cells = 140 units across: radius 70.
    assert_eq!(m.hit_test(Pt::new(300.0 + 69.0, 300.0)), Some("big"));
    assert_eq!(m.hit_test(Pt::new(300.0 + 72.0, 300.0)), None);
    // Medium radius is 35.
    assert_eq!(m.hit_test(Pt::new(600.0 + 34.0, 300.0)), Some("small"));
    assert_eq!(m.hit_test(Pt::new(600.0 + 40.0, 300.0)), None);
    // The corner of the bounding square is outside the disc.
    assert_eq!(m.hit_test(Pt::new(600.0 + 30.0, 300.0 + 30.0)), None);
}

#[test]
fn hit_test_ignores_other_scenes_and_levels() {
    let mut other_scene = token("elsewhere", 100.0, 100.0, CreatureSize::Medium, &[]);
    other_scene.scene_id = "S-other".into();
    let mut other_level = token("upstairs", 100.0, 100.0, CreatureSize::Medium, &[]);
    other_level.level_id = "L2".into();
    let m = model_as("u", Role::Gm, vec![other_scene, other_level]);
    assert_eq!(m.hit_test(Pt::new(100.0, 100.0)), None);
    assert!(!m
        .draw_list()
        .items
        .iter()
        .any(|i| matches!(i, DrawItem::Disc { .. })));
}

#[test]
fn tiny_tokens_have_a_minimum_hit_radius_on_screen() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("t", 100.0, 100.0, CreatureSize::Tiny, &[])],
    );
    // Tiny: radius 17.5 world. At zoom 0.1 that is 1.75 px; min is 8 px = 80 world.
    m.camera.zoom = 0.1;
    assert_eq!(m.hit_test(Pt::new(100.0 + 70.0, 100.0)), Some("t"));
    assert_eq!(m.hit_test(Pt::new(100.0 + 90.0, 100.0)), None);
}

// ------------------------------------------------------------- permissions

#[test]
fn drag_permission() {
    let t = token("t", 0.0, 0.0, CreatureSize::Medium, &["owner"]);
    let cases = [
        ("gm", Role::Gm, true),
        ("owner", Role::Player, true),
        ("other", Role::Player, false),
        ("owner", Role::Spectator, false),
        ("owner", Role::Unspecified, false),
    ];
    for (user, role, expect) in cases {
        let m = model_as(user, role, vec![t.clone()]);
        assert_eq!(m.can_move(&t), expect, "{user} {role:?}");
    }
    // An empty user id never matches an empty controller entry.
    let mut sneaky = t.clone();
    sneaky.controller_user_ids = vec![String::new()];
    let m = model_as("", Role::Player, vec![sneaky.clone()]);
    assert!(!m.can_move(&sneaky));
}

#[test]
fn player_cannot_start_a_drag_on_someone_elses_token() {
    let mut m = model_as(
        "p",
        Role::Player,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &["other"])],
    );
    assert!(drag(&mut m, (105.0, 105.0), (400.0, 300.0), 0.0).is_none());
    assert!(!m.has_pending("t"));
    assert_eq!(m.selected(), Some("t"));
    // The press panned instead.
    assert_ne!(m.camera().origin, Pt::new(0.0, 0.0));
    assert_eq!(pos(&m, "t"), (105.0, 105.0));
}

// ------------------------------------------------------------------ snapping

#[test]
fn snap_odd_sizes_to_cell_centres() {
    let m = model_as("u", Role::Gm, vec![]);
    for (x, y, ex, ey) in [
        (0.0, 0.0, 35.0, 35.0),
        (69.9, 69.9, 35.0, 35.0),
        (70.0, 70.0, 105.0, 105.0),
        (-0.1, -0.1, -35.0, -35.0),
        (-70.1, 140.0, -105.0, 175.0),
    ] {
        let s = m.snap(Pt::new(x, y), 1.0);
        assert_eq!((s.x, s.y), (ex, ey), "({x},{y})");
    }
    let tiny = m.snap(Pt::new(100.0, 100.0), 0.5);
    assert_eq!((tiny.x, tiny.y), (105.0, 105.0));
    let huge = m.snap(Pt::new(100.0, 100.0), 3.0);
    assert_eq!((huge.x, huge.y), (105.0, 105.0));
}

#[test]
fn snap_even_sizes_to_corners() {
    let m = model_as("u", Role::Gm, vec![]);
    let s = m.snap(Pt::new(100.0, 30.0), 2.0);
    assert_eq!((s.x, s.y), (70.0, 0.0));
    let s = m.snap(Pt::new(106.0, 106.0), 4.0);
    assert_eq!((s.x, s.y), (140.0, 140.0));
}

#[test]
fn snap_respects_grid_offset_and_cell_size() {
    let mut s = snapshot("u", Role::Gm, vec![]);
    let g = s.scenes[0].grid.as_mut().unwrap();
    g.cell_size = 50.0;
    g.offset = v2(10.0, 20.0);
    let mut m = Model::new(1);
    m.apply_snapshot(s);
    let p = m.snap(Pt::new(12.0, 22.0), 1.0);
    assert_eq!((p.x, p.y), (35.0, 45.0));
}

#[test]
fn no_snap_without_a_square_grid() {
    let mut s = snapshot("u", Role::Gm, vec![]);
    s.scenes[0].grid.as_mut().unwrap().kind = GridKind::HexRows as i32;
    let mut m = Model::new(1);
    m.apply_snapshot(s);
    assert_eq!(m.snap(Pt::new(12.3, 45.6), 1.0), Pt::new(12.3, 45.6));
}

// ---------------------------------------------------------------- drag flow

fn player_model() -> Model {
    model_as(
        "p",
        Role::Player,
        vec![
            token("mine", 105.0, 105.0, CreatureSize::Medium, &["p"]),
            token("theirs", 385.0, 245.0, CreatureSize::Small, &[]),
        ],
    )
}

#[test]
fn drag_yields_a_snapped_move_intent() {
    let mut m = player_model();
    // Grab slightly off-centre; release over the cell at column 5, row 3.
    let bytes = drag(&mut m, (110.0, 100.0), (360.0, 230.0), 1000.0).expect("an intent");
    let (id, mv) = decode_move(&bytes);
    assert!(id.starts_with("ci-abc-"), "{id}");
    assert_eq!(mv.token_id, "mine");
    assert_eq!(mv.level_id, "L1");
    assert_eq!(mv.path.len(), 1);
    // Pointer ended at (360,230); grab offset (-5, +5) puts the centre at
    // (355, 235): cell column 5, row 3, centre (385, 245).
    assert_eq!((mv.path[0].x, mv.path[0].y), (385.0, 245.0));
}

#[test]
fn drag_does_not_move_the_token_until_the_event() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(300.0, 105.0);
    assert!(m.is_dragging());
    // While dragging, the highlight and preview are in the draw list.
    let preview = m.draw_list();
    assert!(preview.items.iter().any(
        |i| matches!(i, DrawItem::Disc { cx, cy, .. } if (*cx - 300.0).abs() < 0.01 && (*cy - 105.0).abs() < 0.01)
    ));
    let bytes = m.pointer_up(300.0, 105.0, 0.0).expect("intent");
    let (_, mv) = decode_move(&bytes);
    // The model's token is still at its old position.
    assert_eq!(pos(&m, "mine"), (105.0, 105.0));
    assert!(m.has_pending("mine"));
    // ...but it is drawn at the snapped destination.
    let dest = (mv.path[0].x, mv.path[0].y);
    assert_eq!(dest, (315.0, 105.0));
    let drawn = m.draw_list();
    assert!(drawn
        .items
        .iter()
        .any(|i| matches!(i, DrawItem::Disc { cx, cy, .. } if (*cx, *cy) == (dest.0, dest.1))));
    // The server's event makes it real and clears the preview.
    m.apply_event(moved("mine", dest.0, dest.1));
    assert_eq!(pos(&m, "mine"), dest);
    assert!(!m.has_pending("mine"));
}

#[test]
fn rejection_clears_the_preview() {
    let mut m = player_model();
    let bytes = drag(&mut m, (105.0, 105.0), (300.0, 105.0), 0.0).unwrap();
    let (id, _) = decode_move(&bytes);
    // A rejection for some other intent changes nothing.
    m.apply_rejection(&Rejection {
        client_intent_id: "other".into(),
        code: "c".into(),
        message: "m".into(),
    });
    assert!(m.has_pending("mine"));
    m.apply_rejection(&Rejection {
        client_intent_id: id,
        code: "not_permitted".into(),
        message: "nope".into(),
    });
    assert!(!m.has_pending("mine"));
    assert_eq!(pos(&m, "mine"), (105.0, 105.0));
    assert_eq!(m.last_rejection().unwrap().code, "not_permitted");
}

#[test]
fn only_a_refusal_of_the_renderers_own_move_is_reported() {
    let mut m = player_model();
    let bytes = drag(&mut m, (105.0, 105.0), (300.0, 105.0), 0.0).unwrap();
    let (id, _) = decode_move(&bytes);
    let refuse = |id: &str| {
        server_bytes(server_message::Kind::IntentRejected(IntentRejected {
            client_intent_id: id.into(),
            code: "not_permitted".into(),
            message: "no".into(),
        }))
    };
    // A refused chat or dice intent (some other id) is not the map's business.
    assert_eq!(
        m.apply_server_message(&refuse("a-chat-id")),
        Ok(Applied::Ignored)
    );
    assert!(m.has_pending("mine"));
    // The refusal of this move is reported, and the preview is cleared.
    let Ok(Applied::Rejected(r)) = m.apply_server_message(&refuse(&id)) else {
        panic!("expected the move's refusal to be reported");
    };
    assert_eq!(
        (r.client_intent_id.as_str(), r.code.as_str()),
        (id.as_str(), "not_permitted")
    );
    assert!(!m.has_pending("mine"));
}

#[test]
fn preview_times_out() {
    let mut m = player_model();
    drag(&mut m, (105.0, 105.0), (300.0, 105.0), 1000.0).unwrap();
    m.expire_pending(1000.0 + PENDING_TIMEOUT_MS);
    assert!(m.has_pending("mine"));
    m.expire_pending(1000.0 + PENDING_TIMEOUT_MS + 1.0);
    assert!(!m.has_pending("mine"));
}

// ------------------------------------------------------------ keyboard steps

/// The destination of a keyboard step: the path's last point (a chained step
/// sends `[from, destination]`).
fn nudge_path(bytes: &[u8]) -> (f32, f32) {
    let (_, mv) = decode_move(bytes);
    let dest = mv.path.last().expect("a destination");
    (dest.x, dest.y)
}

fn select_at(m: &mut Model, x: f64, y: f64) {
    m.pointer_down(x, y, 0);
    m.pointer_up(x, y, 0.0);
}

#[test]
fn nudge_moves_the_selected_token_one_cell() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    assert_eq!(m.selected(), Some("mine"));
    let bytes = m.nudge_selected(1, 0, 10.0).expect("an intent");
    let (id, mv) = decode_move(&bytes);
    assert!(id.starts_with("ci-abc-"), "{id}");
    assert_eq!((mv.token_id.as_str(), mv.level_id.as_str()), ("mine", "L1"));
    assert_eq!(nudge_path(&bytes), (175.0, 105.0));
    // The token has not moved yet; it is drawn at the destination.
    assert_eq!(pos(&m, "mine"), (105.0, 105.0));
    assert!(m.has_pending("mine"));
}

#[test]
fn quick_nudges_step_from_the_displayed_position() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    let a = m.nudge_selected(1, 0, 0.0).unwrap();
    let b = m.nudge_selected(0, 1, 10.0).unwrap();
    let c = m.nudge_selected(1, 0, 20.0).unwrap();
    assert_eq!(nudge_path(&a), (175.0, 105.0));
    assert_eq!(nudge_path(&b), (175.0, 175.0));
    assert_eq!(nudge_path(&c), (245.0, 175.0));
    // Each answer names its own step; newer steps keep drawing and the token
    // never jumps back.
    let (a_id, _) = decode_move(&a);
    let (b_id, _) = decode_move(&b);
    let (c_id, _) = decode_move(&c);
    m.apply_event(moved_for("mine", 175.0, 105.0, &a_id));
    assert!(m.has_pending("mine"));
    assert!(m
        .draw_list()
        .items
        .iter()
        .any(|i| matches!(i, DrawItem::Disc { cx, cy, .. } if (*cx, *cy) == (245.0, 175.0))));
    m.apply_event(moved_for("mine", 175.0, 175.0, &b_id));
    m.apply_event(moved_for("mine", 245.0, 175.0, &c_id));
    assert!(!m.has_pending("mine"));
    assert_eq!(pos(&m, "mine"), (245.0, 175.0));
}

#[test]
fn nudge_does_nothing_while_picking() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    m.set_picking(true);
    assert!(m.nudge_selected(1, 0, 0.0).is_none());
    assert!(!m.has_pending("mine"));
    m.set_picking(false);
    assert!(m.nudge_selected(1, 0, 1.0).is_some());
}

#[test]
fn own_answer_retires_that_step_and_older_ones() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    let a = m.nudge_selected(1, 0, 0.0).unwrap();
    let b = m.nudge_selected(0, 1, 1.0).unwrap();
    let c = m.nudge_selected(1, 0, 2.0).unwrap();
    let (_, _) = (decode_move(&a), decode_move(&c));
    let (b_id, _) = decode_move(&b);
    m.apply_event(moved_for("mine", 175.0, 175.0, &b_id));
    // Step c is still in flight and drawn.
    assert!(m.has_pending("mine"));
    assert!(m
        .draw_list()
        .items
        .iter()
        .any(|i| matches!(i, DrawItem::Disc { cx, cy, .. } if (*cx, *cy) == (245.0, 175.0))));
    let (c_id, _) = decode_move(&c);
    m.apply_event(moved_for("mine", 245.0, 175.0, &c_id));
    assert!(!m.has_pending("mine"));
}

#[test]
fn late_answer_after_timeout_clears_previews() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    let a = m.nudge_selected(1, 0, 0.0).unwrap();
    m.expire_pending(PENDING_TIMEOUT_MS + 1.0);
    assert!(!m.has_pending("mine"));
    m.nudge_selected(0, 1, PENDING_TIMEOUT_MS + 2.0).unwrap();
    let (a_id, _) = decode_move(&a);
    m.apply_event(moved_for("mine", 175.0, 105.0, &a_id));
    // The unknown answer shows the real position, not an older step's cell.
    assert!(!m.has_pending("mine"));
    assert_eq!(pos(&m, "mine"), (175.0, 105.0));
}

#[test]
fn foreign_move_during_steps_clears_previews() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    m.nudge_selected(1, 0, 0.0).unwrap();
    m.nudge_selected(1, 0, 1.0).unwrap();
    m.apply_event(moved_for("mine", 385.0, 385.0, "someone-else"));
    assert!(!m.has_pending("mine"));
    assert_eq!(pos(&m, "mine"), (385.0, 385.0));
    m.nudge_selected(1, 0, 2.0).unwrap();
    m.apply_event(moved("mine", 105.0, 105.0));
    assert!(!m.has_pending("mine"));
}

#[test]
fn nudge_rejection_drops_only_its_own_step() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    let a = m.nudge_selected(1, 0, 0.0).unwrap();
    m.nudge_selected(1, 0, 1.0).unwrap();
    let (id, _) = decode_move(&a);
    assert!(m.apply_rejection(&Rejection {
        client_intent_id: id,
        code: "c".into(),
        message: "m".into(),
    }));
    assert!(m.has_pending("mine"));
}

#[test]
fn nudge_needs_a_selected_token_the_viewer_controls() {
    let mut m = player_model();
    assert!(m.nudge_selected(1, 0, 0.0).is_none());
    // Selecting someone else's token does not let a player move it.
    select_at(&mut m, 385.0, 245.0);
    assert_eq!(m.selected(), Some("theirs"));
    assert!(m.nudge_selected(1, 0, 0.0).is_none());
    // A spectator never moves anything.
    let mut s = model_as(
        "s",
        Role::Spectator,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &["s"])],
    );
    select_at(&mut s, 105.0, 105.0);
    assert!(s.nudge_selected(1, 0, 0.0).is_none());
    // The GM moves any token.
    let mut g = model_as(
        "g",
        Role::Gm,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &[])],
    );
    select_at(&mut g, 105.0, 105.0);
    assert!(g.nudge_selected(0, -1, 0.0).is_some());
}

#[test]
fn nudge_ignores_zero_steps_and_bad_clock() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    assert!(m.nudge_selected(0, 0, 0.0).is_none());
    assert!(m.nudge_selected(1, 0, f64::NAN).is_none());
    assert!(!m.has_pending("mine"));
}

#[test]
fn nudge_snaps_even_sized_tokens_to_corners() {
    let mut m = model_as(
        "p",
        Role::Player,
        vec![token("big", 140.0, 140.0, CreatureSize::Large, &["p"])],
    );
    select_at(&mut m, 140.0, 140.0);
    let bytes = m.nudge_selected(0, 1, 0.0).unwrap();
    assert_eq!(nudge_path(&bytes), (140.0, 210.0));
}

#[test]
fn nudge_is_capped_while_the_server_is_slow() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    for i in 0..MAX_PENDING_STEPS {
        assert!(m.nudge_selected(1, 0, i as f64).is_some(), "step {i}");
    }
    assert!(m.nudge_selected(1, 0, 99.0).is_none());
}

#[test]
fn nudge_is_ignored_during_a_drag() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(200.0, 105.0);
    assert!(m.is_dragging());
    assert!(m.nudge_selected(1, 0, 0.0).is_none());
}

#[test]
fn nudge_large_steps_are_clamped() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    let bytes = m.nudge_selected(i32::MAX, 0, 0.0).unwrap();
    assert_eq!(nudge_path(&bytes).0, 105.0 + 16.0 * 70.0);
}

#[test]
fn pending_token_cannot_be_grabbed_again() {
    let mut m = player_model();
    drag(&mut m, (105.0, 105.0), (300.0, 105.0), 0.0).unwrap();
    // The disc is drawn (and hit) at the pending destination.
    assert!(drag(&mut m, (315.0, 105.0), (500.0, 105.0), 1.0).is_none());
    assert_eq!(m.selected(), Some("mine"));
}

#[test]
fn click_without_movement_selects_only() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(106.0, 106.0);
    assert!(m.pointer_up(106.0, 106.0, 0.0).is_none());
    assert_eq!(m.selected(), Some("mine"));
    assert!(!m.has_pending("mine"));
    // Clicking empty space clears the selection.
    m.pointer_down(700.0, 500.0, 0);
    m.pointer_up(700.0, 500.0, 0.0);
    assert_eq!(m.selected(), None);
}

#[test]
fn dropping_back_in_the_same_cell_sends_nothing() {
    let mut m = player_model();
    assert!(drag(&mut m, (105.0, 105.0), (120.0, 90.0), 0.0).is_none());
    assert!(!m.has_pending("mine"));
}

#[test]
fn large_tokens_snap_to_corners_in_the_intent() {
    let mut m = model_as(
        "gm",
        Role::Gm,
        vec![token("ogre", 140.0, 140.0, CreatureSize::Large, &[])],
    );
    let bytes = drag(&mut m, (140.0, 140.0), (300.0, 230.0), 0.0).unwrap();
    let (_, mv) = decode_move(&bytes);
    assert_eq!((mv.path[0].x, mv.path[0].y), (280.0, 210.0));
}

#[test]
fn intent_ids_are_fresh() {
    let mut m = player_model();
    let a = decode_move(&drag(&mut m, (105.0, 105.0), (300.0, 105.0), 0.0).unwrap()).0;
    m.apply_event(moved("mine", 315.0, 105.0));
    let b = decode_move(&drag(&mut m, (315.0, 105.0), (105.0, 105.0), 0.0).unwrap()).0;
    assert_ne!(a, b);
}

#[test]
fn removed_token_ends_the_drag() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(200.0, 200.0);
    m.apply_event(event_of(event::Kind::TokenRemoved(TokenRemoved {
        token_id: "mine".into(),
    })));
    assert!(m.pointer_up(200.0, 200.0, 0.0).is_none());
    assert_eq!(m.selected(), None);
}

#[test]
fn pointer_cancel_abandons_the_drag() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(200.0, 200.0);
    m.pointer_cancel();
    assert!(!m.is_dragging());
    assert!(m.pointer_up(200.0, 200.0, 0.0).is_none());
    assert_eq!(pos(&m, "mine"), (105.0, 105.0));
}

#[test]
fn non_primary_button_pans_even_over_a_token() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 2);
    m.pointer_move(125.0, 105.0);
    assert!(m.pointer_up(125.0, 105.0, 0.0).is_none());
    assert_eq!(m.camera().origin, Pt::new(-20.0, 0.0));
    assert_eq!(m.selected(), None);
}

#[test]
fn non_finite_pointer_input_is_ignored() {
    let mut m = player_model();
    m.pointer_down(f64::NAN, 1.0, 0);
    m.pointer_move(f64::INFINITY, 1.0);
    assert!(m.pointer_up(f64::NAN, f64::NAN, 0.0).is_none());
    assert_eq!(m.camera().origin, Pt::new(0.0, 0.0));
}

// ---------------------------------------------------------------- draw list

fn grid_rects(list: &crate::draw::DrawList) -> usize {
    list.items
        .iter()
        .filter(|i| matches!(i, DrawItem::Rect { .. }))
        .count()
}

#[test]
fn grid_lines_are_bounded_whatever_the_zoom_and_viewport() {
    let mut m = model_as("u", Role::Gm, vec![]);
    for (w, h) in [(800.0, 600.0), (4000.0, 3000.0), (16000.0, 16000.0)] {
        for zoom in [0.02, 0.05, 0.1, 0.1, 0.2, 0.5, 1.0, 2.0, 8.0, 16.0] {
            m.camera = Camera {
                origin: Pt::new(-1234.5, 99.0),
                zoom,
                width: w,
                height: h,
            };
            let n = grid_rects(&m.draw_list());
            assert!(n <= MAX_GRID_LINES, "{n} lines at zoom {zoom} in {w}x{h}");
        }
    }
}

#[test]
fn grid_vanishes_when_zoomed_far_out_and_fades_in_between() {
    let mut m = model_as("u", Role::Gm, vec![]);
    m.camera.zoom = 0.05; // 3.5 px cells
    assert_eq!(grid_rects(&m.draw_list()), 0);
    m.camera.zoom = 1.0;
    let full = m.draw_list();
    assert!(grid_rects(&full) > 0);
    let alpha = |l: &crate::draw::DrawList| match l.items.iter().find_map(|i| match i {
        DrawItem::Rect { color, .. } => Some(*color),
        _ => None,
    }) {
        Some(c) => c[3],
        None => 0.0,
    };
    m.camera.zoom = 10.0 / 70.0; // 10 px cells: between min and full
    let faded = m.draw_list();
    assert!(alpha(&faded) > 0.0 && alpha(&faded) < alpha(&full));
}

#[test]
fn grid_lines_are_whole_device_pixels_at_any_scale_and_zoom() {
    // A 1-CSS-px line at 125 % or 150 % covered one or two device pixels
    // depending on where it fell, so cells looked uneven and shimmered while
    // zooming. Every line must now be the same whole number of device pixels
    // wide and start on a device-pixel edge.
    for dpr in [1.0, 1.25, 1.5, 1.75, 2.0, 3.0] {
        let mut m = model_as("u", Role::Gm, vec![]);
        m.set_device_pixel_ratio(dpr);
        let want = f64::max(f64::round(dpr), 1.0);
        for zoom in [0.37, 0.8, 1.0, 1.13, 2.71, 5.5] {
            for origin in [
                Pt::new(0.0, 0.0),
                Pt::new(-13.37, 7.21),
                Pt::new(101.9, -55.55),
            ] {
                m.camera = Camera {
                    origin,
                    zoom,
                    width: 800.0,
                    height: 600.0,
                };
                let list = m.draw_list();
                let mut seen = 0;
                for item in &list.items {
                    let DrawItem::Rect { x0, y0, x1, y1, .. } = *item else {
                        continue;
                    };
                    // The thin side is the line's width; the long side spans the view.
                    let (lo, hi) = if x1 - x0 < y1 - y0 {
                        (x0, x1)
                    } else {
                        (y0, y1)
                    };
                    let (lo, hi) = (f64::from(lo) * dpr, f64::from(hi) * dpr);
                    assert!(
                        (hi - lo - want).abs() < 1e-3,
                        "line {} device px wide at dpr {dpr}, zoom {zoom}, want {want}",
                        hi - lo
                    );
                    assert!(
                        (lo - lo.round()).abs() < 1e-3,
                        "line starts at {lo} device px (dpr {dpr}, zoom {zoom}), not on an edge"
                    );
                    seen += 1;
                }
                assert!(seen > 0, "no grid at dpr {dpr}, zoom {zoom}");
            }
        }
    }
}

#[test]
fn grid_covers_only_the_visible_area() {
    let m = model_as("u", Role::Gm, vec![]);
    let list = m.draw_list();
    // 800x600 at 70px: 12 vertical lines (0..=770) and 9 horizontal (0..=560).
    assert_eq!(grid_rects(&list), 12 + 9);
}

#[test]
fn grid_is_clipped_to_the_map_when_known() {
    let mut s = snapshot("u", Role::Gm, vec![]);
    s.scenes[0].levels[0].background = Some(AssetRef {
        url: "https://x/m.png".into(),
        width: 140,
        height: 140,
        ..Default::default()
    });
    let mut m = Model::new(1);
    m.apply_snapshot(s);
    m.camera = Camera {
        origin: Pt::new(-100.0, -100.0),
        zoom: 1.0,
        width: 800.0,
        height: 600.0,
    };
    m.needs_fit = false;
    let list = m.draw_list();
    // Placeholder rect + lines at 0, 70, 140 in each direction = 6.
    assert_eq!(grid_rects(&list), 1 + 6);
}

#[test]
fn hex_and_none_grids_draw_no_lines() {
    for kind in [GridKind::HexRows, GridKind::None, GridKind::Unspecified] {
        let mut s = snapshot("u", Role::Gm, vec![]);
        s.scenes[0].grid.as_mut().unwrap().kind = kind as i32;
        let mut m = Model::new(1);
        m.apply_snapshot(s);
        m.camera.set_viewport(800.0, 600.0);
        assert_eq!(grid_rects(&m.draw_list()), 0);
    }
}

#[test]
fn map_is_a_placeholder_until_loaded_then_an_image() {
    let url = "https://x/map.png";
    let mut s = snapshot("u", Role::Gm, vec![]);
    s.scenes[0].levels[0].background = Some(AssetRef {
        url: url.into(),
        width: 700,
        height: 490,
        ..Default::default()
    });
    let mut m = Model::new(1);
    m.apply_snapshot(s);
    m.resize(800.0, 600.0);
    let has_image = |m: &Model| {
        m.draw_list()
            .items
            .iter()
            .any(|i| matches!(i, DrawItem::Image { url: u, .. } if u == url))
    };
    assert!(!has_image(&m));
    assert!(matches!(m.draw_list().items[0], DrawItem::Rect { .. }));
    assert_eq!(m.take_image_requests(), vec![url.to_owned()]);
    assert!(m.take_image_requests().is_empty(), "requested once");
    m.mark_image_failed(url);
    assert!(!has_image(&m));
    let DrawItem::Rect { color, .. } = m.draw_list().items[0].clone() else {
        panic!()
    };
    assert!(color[0] > color[2], "failed placeholder is reddish");
    m.mark_image_loaded(url, 700, 490);
    assert!(has_image(&m));
}

#[test]
fn token_images_are_used_only_when_ready() {
    let url = "https://x/t.png";
    let mut t = token("t", 105.0, 105.0, CreatureSize::Medium, &[]);
    t.image = Some(AssetRef {
        url: url.into(),
        ..Default::default()
    });
    let mut m = model_as("u", Role::Gm, vec![t]);
    let disc_image = |m: &Model| {
        m.draw_list().items.iter().find_map(|i| match i {
            DrawItem::Disc { image, .. } => Some(image.clone()),
            _ => None,
        })
    };
    assert_eq!(disc_image(&m), Some(None));
    assert_eq!(m.take_image_requests().len(), 1);
    assert_eq!(disc_image(&m), Some(None));
    m.mark_image_loaded(url, 64, 64);
    assert_eq!(disc_image(&m), Some(Some(url.to_owned())));
    // A later failure (nothing to retry) is drawn as no image.
    let mut m2 = model_as("u", Role::Gm, vec![]);
    m2.mark_image_failed(url);
    assert!(m2.image_state(url).is_some());
}

#[test]
fn unsafe_image_urls_are_never_requested() {
    for bad in [
        "javascript:alert(1)",
        "data:image/png;base64,AAAA",
        "file:///etc/passwd",
        "blob:abc",
        "",
        "http://ok\n.com/x",
    ] {
        assert!(!loadable_url(bad), "{bad:?}");
    }
    for good in [
        "https://cdn.example.com/a.png",
        "HTTP://example.com/a.png",
        "/assets/a.png",
        "a/b.png",
        "a.png?x=1:2",
    ] {
        assert!(loadable_url(good), "{good:?}");
    }
    assert!(!loadable_url(&format!("https://x/{}", "a".repeat(5000))));
}

#[test]
fn token_draw_items_match_the_camera() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &[])],
    );
    m.camera.zoom = 2.0;
    m.camera.origin = Pt::new(5.0, 5.0);
    let list = m.draw_list();
    let disc = list
        .items
        .iter()
        .find_map(|i| match i {
            DrawItem::Disc { cx, cy, r, .. } => Some((*cx, *cy, *r)),
            _ => None,
        })
        .unwrap();
    assert_eq!(disc, (200.0, 200.0, 70.0));
}

#[test]
fn selection_adds_a_highlight_ring() {
    let mut m = model_as(
        "u",
        Role::Gm,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &[])],
    );
    let rings = |m: &Model| {
        m.draw_list()
            .items
            .iter()
            .filter(|i| matches!(i, DrawItem::Ring { .. }))
            .count()
    };
    let before = rings(&m);
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_up(105.0, 105.0, 0.0);
    assert_eq!(rings(&m), before + 1);
}

#[test]
fn hidden_tokens_are_drawn_translucent() {
    let mut t = token("t", 105.0, 105.0, CreatureSize::Medium, &[]);
    t.hidden = true;
    let m = model_as("gm", Role::Gm, vec![t]);
    let alpha = m
        .draw_list()
        .items
        .iter()
        .find_map(|i| match i {
            DrawItem::Disc { color, .. } => Some(color[3]),
            _ => None,
        })
        .unwrap();
    assert!(alpha < 1.0);
}

#[test]
fn token_colour_is_stable_and_varied() {
    assert_eq!(color_for_id("token-aria"), color_for_id("token-aria"));
    assert_ne!(color_for_id("token-aria"), color_for_id("token-goblin"));
    for id in ["", "a", "b", "token-1", "ünï"] {
        let c = color_for_id(id);
        assert!(c.iter().all(|v| (0.0..=1.0).contains(v)), "{id}: {c:?}");
    }
}

// ------------------------------------------------------------------- picking

fn picking_model() -> Model {
    let mut m = player_model();
    m.set_picking(true);
    m
}

/// Press, move to `to` in two steps and release; returns the intent, if any.
fn click_through(m: &mut Model, from: (f64, f64), to: (f64, f64)) -> Option<Vec<u8>> {
    m.pointer_down(from.0, from.1, 0);
    m.pointer_move((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    m.pointer_move(to.0, to.1);
    m.pointer_up(to.0, to.1, 0.0)
}

fn rings_of(m: &Model, colour: [f32; 4]) -> Vec<f32> {
    m.draw_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DrawItem::Ring { r, color, .. } if *color == colour => Some(*r),
            _ => None,
        })
        .collect()
}

const SELECT_COLOUR: [f32; 4] = [1.0, 0.85, 0.2, 1.0];

#[test]
fn picking_is_off_by_default_and_settable() {
    let mut m = player_model();
    assert!(!m.picking());
    m.set_picking(true);
    assert!(m.picking());
    m.set_picking(false);
    assert!(!m.picking());
}

#[test]
fn click_on_a_token_while_picking_queues_its_id() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    assert!(!m.is_dragging());
    assert!(m.pointer_up(385.0, 245.0, 0.0).is_none());
    assert_eq!(m.take_picks(), vec!["theirs".to_owned()]);
    assert!(m.take_picks().is_empty(), "take_picks drains");
    assert!(!m.has_pending("theirs"));
    assert_eq!(pos(&m, "theirs"), (385.0, 245.0));
}

#[test]
fn own_token_is_picked_not_dragged() {
    for (user, role) in [("p", Role::Player), ("gm", Role::Gm)] {
        let mut m = model_as(
            user,
            role,
            vec![token("mine", 105.0, 105.0, CreatureSize::Medium, &["p"])],
        );
        m.set_picking(true);
        m.pointer_down(105.0, 105.0, 0);
        // 5 px: over the drag threshold, under the pick slop.
        m.pointer_move(110.0, 105.0);
        assert!(!m.is_dragging(), "{user}: must not drag");
        assert!(
            m.pointer_up(110.0, 105.0, 0.0).is_none(),
            "{user}: no intent"
        );
        assert_eq!(m.take_picks(), vec!["mine".to_owned()], "{user}");
        assert!(!m.has_pending("mine"));
        assert_eq!(pos(&m, "mine"), (105.0, 105.0));
        assert_eq!(m.camera().origin, Pt::new(0.0, 0.0), "a tap does not pan");
    }
}

#[test]
fn a_full_drag_gesture_on_an_own_token_sends_no_move_while_picking() {
    let mut m = picking_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(250.0, 200.0);
    m.pointer_move(400.0, 300.0);
    assert!(!m.is_dragging());
    assert_eq!(m.camera().origin, Pt::new(-295.0, -195.0), "it panned");
    let preview = [1.0, 1.0, 1.0, 0.7];
    assert!(
        rings_of(&m, preview).is_empty(),
        "no drag-preview ring is drawn"
    );
    assert!(m.pointer_up(400.0, 300.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
    assert!(!m.has_pending("mine"));
    assert_eq!(pos(&m, "mine"), (105.0, 105.0));
}

#[test]
fn moving_past_the_slop_from_a_token_pans_by_the_full_travel_and_picks_nothing() {
    let mut m = picking_model();
    assert!(click_through(&mut m, (385.0, 245.0), (425.0, 245.0)).is_none());
    assert!(m.take_picks().is_empty());
    assert_eq!(m.camera().origin, Pt::new(-40.0, 0.0));
    // Coming back onto the token afterwards does not revive a pick.
    let on = m.camera().world_to_screen(Pt::new(385.0, 245.0));
    m.pointer_down(on.x, on.y, 0);
    m.pointer_move(on.x + 20.0, on.y);
    m.pointer_move(on.x, on.y);
    m.pointer_up(on.x, on.y, 0.0);
    assert!(m.take_picks().is_empty());
}

#[test]
fn nine_pixels_pans_by_exactly_nine_and_picks_nothing() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    m.pointer_move(394.0, 245.0);
    assert_eq!(m.camera().origin, Pt::new(-9.0, 0.0));
    assert!(m.pointer_up(394.0, 245.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
}

#[test]
fn a_wobble_under_the_slop_still_picks_and_the_map_stays_put() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    m.pointer_move(391.0, 245.0);
    assert_eq!(m.camera().origin, Pt::new(0.0, 0.0));
    m.pointer_up(391.0, 245.0, 0.0);
    assert_eq!(m.take_picks(), vec!["theirs".to_owned()]);
    assert_eq!(m.camera().origin, Pt::new(0.0, 0.0));
}

#[test]
fn empty_space_while_picking_pans_and_picks_nothing() {
    let mut m = picking_model();
    assert!(click_through(&mut m, (700.0, 500.0), (720.0, 500.0)).is_none());
    assert!(m.take_picks().is_empty());
    assert_eq!(m.camera().origin, Pt::new(-20.0, 0.0));
    // A plain click on empty ground does nothing either.
    m.pointer_down(700.0, 500.0, 0);
    assert!(m.pointer_up(700.0, 500.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
}

#[test]
fn right_button_on_a_token_while_picking_pans_and_picks_nothing() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 2);
    m.pointer_move(405.0, 245.0);
    assert!(m.pointer_up(405.0, 245.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
    assert_eq!(m.camera().origin, Pt::new(-20.0, 0.0));
}

#[test]
fn picking_leaves_the_selection_unchanged() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_up(105.0, 105.0, 0.0);
    assert_eq!(m.selected(), Some("mine"));
    m.set_picking(true);
    // Pick another token, click empty ground, right-click: selection stays.
    m.pointer_down(385.0, 245.0, 0);
    m.pointer_up(385.0, 245.0, 0.0);
    assert_eq!(m.selected(), Some("mine"));
    m.pointer_down(700.0, 500.0, 0);
    m.pointer_up(700.0, 500.0, 0.0);
    assert_eq!(m.selected(), Some("mine"));
    m.pointer_down(385.0, 245.0, 2);
    m.pointer_up(385.0, 245.0, 0.0);
    assert_eq!(m.selected(), Some("mine"));
}

#[test]
fn tokens_off_the_view_cannot_be_picked() {
    let mut elsewhere = token("other-scene", 105.0, 105.0, CreatureSize::Medium, &[]);
    elsewhere.scene_id = "S2".into();
    let mut upstairs = token("other-level", 245.0, 105.0, CreatureSize::Medium, &[]);
    upstairs.level_id = "L2".into();
    let mut m = model_as(
        "gm",
        Role::Gm,
        vec![
            elsewhere,
            upstairs,
            token("here", 385.0, 105.0, CreatureSize::Medium, &[]),
        ],
    );
    m.set_picking(true);
    for x in [105.0, 245.0] {
        m.pointer_down(x, 105.0, 0);
        m.pointer_up(x, 105.0, 0.0);
    }
    assert!(m.take_picks().is_empty());
    m.pointer_down(385.0, 105.0, 0);
    m.pointer_up(385.0, 105.0, 0.0);
    assert_eq!(m.take_picks(), vec!["here".to_owned()]);
}

#[test]
fn a_token_the_renderer_never_received_cannot_be_picked() {
    let mut m = picking_model();
    m.set_highlights(["ghost".to_owned()]);
    m.pointer_down(600.0, 400.0, 0);
    m.pointer_up(600.0, 400.0, 0.0);
    assert!(m.take_picks().is_empty());
}

#[test]
fn a_token_with_a_pending_move_can_still_be_picked() {
    let mut m = player_model();
    drag(&mut m, (105.0, 105.0), (315.0, 105.0), 0.0).expect("intent");
    assert!(m.has_pending("mine"));
    m.set_picking(true);
    // Hit-testing uses the pending destination.
    m.pointer_down(315.0, 105.0, 0);
    assert!(m.pointer_up(315.0, 105.0, 0.0).is_none());
    assert_eq!(m.take_picks(), vec!["mine".to_owned()]);
}

#[test]
fn with_picking_off_click_selects_and_drag_moves() {
    let mut m = player_model();
    m.pointer_down(385.0, 245.0, 0);
    m.pointer_up(385.0, 245.0, 0.0);
    assert_eq!(m.selected(), Some("theirs"));
    assert!(m.take_picks().is_empty());
    let bytes = drag(&mut m, (105.0, 105.0), (315.0, 105.0), 0.0).expect("intent");
    assert_eq!(decode_move(&bytes).1.token_id, "mine");
    assert!(m.take_picks().is_empty());
    // Switching picking on and off again restores that behaviour.
    m.set_picking(true);
    m.set_picking(false);
    m.apply_event(moved("mine", 315.0, 105.0));
    assert!(drag(&mut m, (315.0, 105.0), (105.0, 105.0), 1.0).is_some());
}

#[test]
fn turning_picking_on_mid_drag_abandons_the_drag() {
    let mut m = player_model();
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(200.0, 200.0);
    assert!(m.is_dragging());
    m.set_picking(true);
    assert!(!m.is_dragging());
    assert!(m.pointer_up(200.0, 200.0, 0.0).is_none());
    assert!(!m.has_pending("mine"));
    assert_eq!(pos(&m, "mine"), (105.0, 105.0));
    assert!(m.take_picks().is_empty());
}

#[test]
fn turning_picking_off_mid_press_drops_the_pick() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    m.set_picking(false);
    // Released at the same point: only the mode change can stop the pick.
    assert!(m.pointer_up(385.0, 245.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
    assert_eq!(m.selected(), None, "and it did not select either");
}

#[test]
fn turning_picking_off_mid_press_continues_as_a_pan() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    m.set_picking(false);
    m.pointer_move(395.0, 245.0);
    assert_eq!(m.camera().origin, Pt::new(-10.0, 0.0));
}

#[test]
fn pointer_cancel_drops_a_pick_press() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    m.pointer_cancel();
    assert!(m.pointer_up(385.0, 245.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
}

#[test]
fn a_token_removed_mid_press_is_not_picked() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    m.apply_event(event_of(event::Kind::TokenRemoved(TokenRemoved {
        token_id: "theirs".into(),
    })));
    assert!(m.pointer_up(385.0, 245.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
}

#[test]
fn a_token_moved_to_another_level_mid_press_is_not_picked() {
    let mut m = picking_model();
    m.pointer_down(385.0, 245.0, 0);
    m.apply_event(event_of(event::Kind::TokenMoved(TokenMoved {
        token_id: "theirs".into(),
        path: vec![Vec2 { x: 385.0, y: 245.0 }],
        level_id: "L2".into(),
        ..Default::default()
    })));
    assert!(m.pointer_up(385.0, 245.0, 0.0).is_none());
    assert!(m.take_picks().is_empty());
}

#[test]
fn snapshot_keeps_picking_and_highlights_and_clears_queued_picks() {
    let mut m = picking_model();
    m.set_highlights(["mine".to_owned()]);
    m.pointer_down(385.0, 245.0, 0);
    m.pointer_up(385.0, 245.0, 0.0);
    m.pointer_down(385.0, 245.0, 0);
    m.apply_snapshot(snapshot(
        "p",
        Role::Player,
        vec![token("mine", 105.0, 105.0, CreatureSize::Medium, &["p"])],
    ));
    assert!(m.picking());
    assert!(m.is_highlighted("mine"));
    assert!(m.pointer_up(385.0, 245.0, 0.0).is_none());
    assert!(m.take_picks().is_empty(), "queue and press were dropped");
}

#[test]
fn several_picks_come_out_in_order() {
    let mut m = picking_model();
    for (x, y) in [(385.0, 245.0), (105.0, 105.0), (385.0, 245.0)] {
        m.pointer_down(x, y, 0);
        m.pointer_up(x, y, 0.0);
    }
    assert_eq!(m.take_picks(), vec!["theirs", "mine", "theirs"]);
}

#[test]
fn highlights_replace_rather_than_add() {
    let mut m = player_model();
    m.set_highlights(["mine".to_owned()]);
    assert!(m.is_highlighted("mine") && !m.is_highlighted("theirs"));
    m.set_highlights(["theirs".to_owned()]);
    assert!(!m.is_highlighted("mine") && m.is_highlighted("theirs"));
    m.set_highlights(Vec::new());
    assert!(!m.is_highlighted("mine") && !m.is_highlighted("theirs"));
}

#[test]
fn empty_ids_are_ignored_in_highlights() {
    let mut m = player_model();
    m.set_highlights([String::new(), "mine".to_owned()]);
    assert!(!m.is_highlighted(""));
    assert!(m.is_highlighted("mine"));
}

#[test]
fn unknown_highlight_ids_are_harmless() {
    let mut m = player_model();
    let before = m.draw_list();
    m.set_highlights(["nobody".to_owned(), "nope".to_owned()]);
    assert_eq!(m.draw_list(), before, "nothing extra is drawn");
}

#[test]
fn a_highlighted_token_gets_a_distinct_outer_ring() {
    let mut m = model_as(
        "gm",
        Role::Gm,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &[])],
    );
    m.set_highlights(["t".to_owned()]);
    let list = m.draw_list();
    let disc_r = list
        .items
        .iter()
        .find_map(|i| match i {
            DrawItem::Disc { r, .. } => Some(*r),
            _ => None,
        })
        .unwrap();
    assert!(list.items.iter().any(|i| matches!(
        i,
        DrawItem::Ring { r, thickness, color, .. }
            if *color == HIGHLIGHT_COLOR && *r == disc_r + 8.0 && *thickness == 3.0
    )));
    assert_ne!(HIGHLIGHT_COLOR, SELECT_COLOUR);
}

#[test]
fn selected_and_highlighted_shows_both_rings() {
    let mut m = model_as(
        "gm",
        Role::Gm,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &[])],
    );
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_up(105.0, 105.0, 0.0);
    m.set_highlights(["t".to_owned()]);
    let sel = rings_of(&m, SELECT_COLOUR);
    let hi = rings_of(&m, HIGHLIGHT_COLOR);
    assert_eq!((sel.len(), hi.len()), (1, 1));
    assert!(
        hi[0] > sel[0],
        "highlight ring sits outside the selection ring"
    );
}

#[test]
fn highlights_draw_with_picking_off_and_clearing_removes_them() {
    let mut m = player_model();
    assert!(!m.picking());
    m.set_highlights(["mine".to_owned(), "theirs".to_owned()]);
    assert_eq!(rings_of(&m, HIGHLIGHT_COLOR).len(), 2);
    m.set_highlights(["theirs".to_owned()]);
    assert_eq!(rings_of(&m, HIGHLIGHT_COLOR).len(), 1);
    m.set_highlights(Vec::new());
    assert!(rings_of(&m, HIGHLIGHT_COLOR).is_empty());
}

// ------------------------------------------------------- health and conditions

fn hurt(id: &str, state: HealthState) -> Token {
    let mut t = token(id, 385.0, 245.0, CreatureSize::Small, &[]);
    t.health_state = state as i32;
    t
}

fn one_token_model(t: Token) -> Model {
    model_as("p", Role::Player, vec![t])
}

/// Every ring drawn at the token's own edge (radius r, not the outer rings).
fn edge_rings(m: &Model) -> Vec<([f32; 4], f32)> {
    let r = (m.token_diameter(m.token("x").unwrap()) * 0.5 * m.camera().zoom) as f32;
    m.draw_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DrawItem::Ring {
                r: rr,
                color,
                thickness,
                ..
            } if (*rr - r).abs() < 1e-3 => Some((*color, *thickness)),
            _ => None,
        })
        .collect()
}

#[test]
fn each_health_state_draws_its_ring_in_place_of_the_outline() {
    for (state, colour, thickness) in [
        (HealthState::Unspecified, OUTLINE_COLOR, 2.0),
        (HealthState::Healthy, OUTLINE_COLOR, 2.0),
        (HealthState::Bloodied, BLOODIED_COLOR, 3.0),
        (HealthState::NearDeath, NEAR_DEATH_COLOR, 3.0),
        (HealthState::Down, DOWN_COLOR, 3.0),
    ] {
        let m = one_token_model(hurt("x", state));
        assert_eq!(edge_rings(&m), vec![(colour, thickness)], "{state:?}");
    }
}

#[test]
fn health_colours_never_match_the_selection_or_highlight_rings() {
    for c in [BLOODIED_COLOR, NEAR_DEATH_COLOR, DOWN_COLOR] {
        assert_ne!(c, SELECT_COLOUR);
        assert_ne!(c, HIGHLIGHT_COLOR);
    }
}

#[test]
fn a_downed_token_is_drawn_faded() {
    let disc_alpha = |m: &Model| {
        m.draw_list()
            .items
            .iter()
            .find_map(|i| match i {
                DrawItem::Disc {
                    color,
                    image: None,
                    r,
                    ..
                } if *r > CONDITION_MARKER_PX => Some(color[3]),
                _ => None,
            })
            .unwrap()
    };
    let up = one_token_model(hurt("x", HealthState::Bloodied));
    let down = one_token_model(hurt("x", HealthState::Down));
    assert!((disc_alpha(&down) - disc_alpha(&up) * DOWN_FADE).abs() < 1e-6);
}

#[test]
fn hit_points_alone_never_draw_a_health_ring() {
    let mut t = hurt("x", HealthState::Unspecified);
    t.hp_current = Some(1);
    t.hp_max = Some(40);
    let m = one_token_model(t);
    assert_eq!(edge_rings(&m), vec![(OUTLINE_COLOR, 2.0)]);
}

fn marker_count(m: &Model) -> usize {
    m.draw_list()
        .items
        .iter()
        .filter(|i| matches!(i, DrawItem::Disc { color, .. } if *color == CONDITION_MARKER_COLOR))
        .count()
}

#[test]
fn a_token_with_conditions_gets_one_marker_at_its_upper_right() {
    let mut t = hurt("x", HealthState::Healthy);
    let none = one_token_model(t.clone());
    assert_eq!(marker_count(&none), 0);
    t.conditions = vec!["poisoned".into(), "prone".into()];
    let m = one_token_model(t);
    assert_eq!(marker_count(&m), 1, "one marker, however many conditions");
    let (cx, cy) = (385.0_f32, 245.0_f32);
    let marker = m
        .draw_list()
        .items
        .into_iter()
        .find_map(|i| match i {
            DrawItem::Disc {
                cx: x,
                cy: y,
                r,
                color,
                ..
            } if color == CONDITION_MARKER_COLOR => Some((x, y, r)),
            _ => None,
        })
        .unwrap();
    assert!(marker.0 > cx && marker.1 < cy, "upper right: {marker:?}");
    assert!(marker.2 >= 6.0);
}

#[test]
fn ring_and_marker_follow_token_upserted_and_go_with_token_removed() {
    let mut m = one_token_model(hurt("x", HealthState::Healthy));
    let mut changed = hurt("x", HealthState::NearDeath);
    changed.conditions = vec!["blinded".into()];
    m.apply_event(event_of(event::Kind::TokenUpserted(TokenUpserted {
        token: Some(changed),
    })));
    assert_eq!(edge_rings(&m), vec![(NEAR_DEATH_COLOR, 3.0)]);
    assert_eq!(marker_count(&m), 1);
    m.apply_event(event_of(event::Kind::TokenRemoved(TokenRemoved {
        token_id: "x".into(),
    })));
    assert_eq!(rings_of(&m, NEAR_DEATH_COLOR), Vec::<f32>::new());
    assert_eq!(marker_count(&m), 0);
}

#[test]
fn selected_highlighted_and_bloodied_draws_all_three_rings_inside_out() {
    let mut m = one_token_model(hurt("x", HealthState::Bloodied));
    m.pointer_down(385.0, 245.0, 0);
    m.pointer_up(385.0, 245.0, 0.0);
    m.set_highlights(["x".to_owned()]);
    let rings: Vec<([f32; 4], f32)> = m
        .draw_list()
        .items
        .iter()
        .filter_map(|i| match i {
            DrawItem::Ring { r, color, .. }
                if [BLOODIED_COLOR, SELECT_COLOUR, HIGHLIGHT_COLOR].contains(color) =>
            {
                Some((*color, *r))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        rings.iter().map(|x| x.0).collect::<Vec<_>>(),
        vec![BLOODIED_COLOR, SELECT_COLOUR, HIGHLIGHT_COLOR]
    );
    assert!(rings[0].1 < rings[1].1 && rings[1].1 < rings[2].1);
}

// --------------------------------------------------------------------- wire

#[test]
fn hello_encodes_and_decodes() {
    let bytes = encode_hello("campaign-mock", "dev:mock-gm");
    let msg = ClientMessage::decode(bytes.as_slice()).unwrap();
    let Some(client_message::Kind::Hello(h)) = msg.kind else {
        panic!("not a hello");
    };
    assert_eq!(h.campaign_id, "campaign-mock");
    assert_eq!(h.session_token, "dev:mock-gm");
    assert_eq!(h.last_seq, 0);
}

// ------------------------------------------------------ the shipped fixture

#[test]
fn mock_fixture_shaped_snapshot_works_end_to_end() {
    // Mirrors contracts/fixtures/mock/snapshot.json (no serde_json here: it is
    // not an approved dependency of this crate).
    let mut s = snapshot(
        "mock-player",
        Role::Player,
        vec![
            token(
                "token-aria",
                105.0,
                105.0,
                CreatureSize::Medium,
                &["mock-player"],
            ),
            token("token-goblin", 385.0, 245.0, CreatureSize::Small, &[]),
        ],
    );
    s.scenes[0].levels[0].level_id = "level-ground".into();
    for t in &mut s.tokens {
        t.level_id = "level-ground".into();
    }
    let mut m = Model::new(7);
    m.apply_snapshot(s);
    m.resize(1000.0, 700.0);
    assert_eq!(m.token_count(), 2);
    let list = m.draw_list();
    assert!(list
        .items
        .iter()
        .any(|i| matches!(i, DrawItem::Disc { .. })));
    let c = m.camera().world_to_screen(Pt::new(105.0, 105.0));
    let to = m.camera().world_to_screen(Pt::new(315.0, 105.0));
    let bytes = drag(&mut m, (c.x, c.y), (to.x, to.y), 0.0).expect("intent");
    let (_, mv) = decode_move(&bytes);
    assert_eq!(mv.token_id, "token-aria");
    assert_eq!(mv.level_id, "level-ground");
    assert_eq!((mv.path[0].x, mv.path[0].y), (315.0, 105.0));
}

// ------------------------------------------------------------- name labels

fn creature(id: &str, name: &str) -> Creature {
    Creature {
        creature_id: id.into(),
        name: name.into(),
        ..Default::default()
    }
}

fn named(id: &str, creature_id: &str, name: &str, x: f32, y: f32) -> Token {
    Token {
        creature_id: creature_id.into(),
        name: name.into(),
        ..token(id, x, y, CreatureSize::Medium, &[])
    }
}

fn model_with_creatures(creatures: Vec<Creature>, tokens: Vec<Token>) -> Model {
    let mut m = Model::new(1);
    let mut s = snapshot("u", Role::Gm, tokens);
    s.creatures = creatures;
    m.apply_snapshot(s);
    m.resize(800.0, 600.0);
    m.camera = Camera {
        origin: Pt::new(0.0, 0.0),
        zoom: 1.0,
        width: 800.0,
        height: 600.0,
    };
    m.needs_fit = false;
    m
}

fn upsert_creature(m: &mut Model, id: &str, name: &str) {
    m.apply_event(event_of(event::Kind::CreatureUpserted(CreatureUpserted {
        creature: Some(creature(id, name)),
    })));
}

/// Answer every label request with an 80x20 bitmap; returns the requests.
fn load_labels(m: &mut Model) -> Vec<LabelRequest> {
    let reqs = m.take_label_requests();
    for r in &reqs {
        m.mark_label_loaded(&r.key, 80, 20);
    }
    reqs
}

fn label_texts(m: &mut Model) -> Vec<String> {
    let mut v: Vec<String> = m
        .take_label_requests()
        .into_iter()
        .map(|r| r.text)
        .collect();
    v.sort();
    v
}

fn is_label(i: &DrawItem) -> bool {
    matches!(i, DrawItem::Image { url, .. } if url.starts_with("label:"))
}

fn label_items(list: &DrawList) -> Vec<(usize, &DrawItem)> {
    list.items
        .iter()
        .enumerate()
        .filter(|(_, i)| is_label(i))
        .collect()
}

fn label_origin(list: &DrawList) -> (f32, f32) {
    match label_items(list)[0].1 {
        DrawItem::Image { x0, y0, .. } => (*x0, *y0),
        _ => unreachable!(),
    }
}

#[test]
fn label_uses_the_creature_name_over_the_token_name() {
    let mut m = model_with_creatures(
        vec![creature("c1", "Aria Vell")],
        vec![named("a", "c1", "old token name", 105.0, 105.0)],
    );
    assert_eq!(label_texts(&mut m), vec!["Aria Vell".to_string()]);
}

#[test]
fn label_falls_back_to_the_token_name_without_the_creature() {
    // The viewer never received creature "c9" (a monster, for a player).
    let mut m = model_with_creatures(
        vec![creature("c1", "Aria Vell")],
        vec![
            named("a", "c9", "Goblin", 105.0, 105.0),
            named("b", "", "Ember Wisp", 175.0, 105.0),
        ],
    );
    assert_eq!(
        label_texts(&mut m),
        vec!["Ember Wisp".to_string(), "Goblin".to_string()]
    );
}

#[test]
fn label_follows_a_creature_rename() {
    let mut m = model_with_creatures(
        vec![creature("c1", "Aria")],
        vec![named("a", "c1", "tok", 105.0, 105.0)],
    );
    assert_eq!(load_labels(&mut m).len(), 1);
    assert_eq!(label_items(&m.draw_list()).len(), 1);

    upsert_creature(&mut m, "c1", "Aria the Bold");
    // The new text is not ready yet, so nothing is drawn; it is asked for once.
    assert!(label_items(&m.draw_list()).is_empty());
    let again = load_labels(&mut m);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].text, "Aria the Bold");
    assert_eq!(label_items(&m.draw_list()).len(), 1);
}

#[test]
fn a_creature_arriving_later_replaces_the_token_name() {
    let mut m = model_with_creatures(vec![], vec![named("a", "c1", "Goblin", 105.0, 105.0)]);
    assert_eq!(label_texts(&mut m), vec!["Goblin".to_string()]);
    upsert_creature(&mut m, "c1", "Skrag");
    assert_eq!(label_texts(&mut m), vec!["Skrag".to_string()]);
}

#[test]
fn a_new_snapshot_replaces_the_creature_names() {
    let mut m = model_with_creatures(
        vec![creature("c1", "Aria")],
        vec![named("a", "c1", "tok", 105.0, 105.0)],
    );
    let mut s = snapshot("u", Role::Gm, vec![named("a", "c1", "tok", 105.0, 105.0)]);
    s.creatures = vec![];
    m.apply_snapshot(s);
    assert!(label_texts(&mut m).contains(&"tok".to_string()));
}

#[test]
fn token_upsert_changes_the_token_name_label() {
    let mut m = model_with_creatures(vec![], vec![named("a", "", "Goblin", 105.0, 105.0)]);
    load_labels(&mut m);
    m.apply_event(event_of(event::Kind::TokenUpserted(TokenUpserted {
        token: Some(named("a", "", "Hobgoblin", 105.0, 105.0)),
    })));
    assert!(label_items(&m.draw_list()).is_empty());
    assert_eq!(label_texts(&mut m), vec!["Hobgoblin".to_string()]);
}

#[test]
fn no_name_means_no_label() {
    let mut m = model_with_creatures(
        vec![creature("c1", "   ")],
        vec![
            named("a", "", "", 105.0, 105.0),
            named("b", "c1", "\u{7}  ", 175.0, 105.0),
            named("c", "zz", "", 245.0, 105.0),
        ],
    );
    assert!(m.take_label_requests().is_empty());
    assert!(label_items(&m.draw_list()).is_empty());
}

#[test]
fn a_removed_token_loses_its_label() {
    let mut m = model_with_creatures(vec![], vec![named("a", "", "Goblin", 105.0, 105.0)]);
    load_labels(&mut m);
    assert_eq!(label_items(&m.draw_list()).len(), 1);
    m.apply_event(event_of(event::Kind::TokenRemoved(TokenRemoved {
        token_id: "a".into(),
    })));
    assert!(label_items(&m.draw_list()).is_empty());
}

#[test]
fn label_is_below_the_token_centred_and_fixed_size() {
    let mut m = model_with_creatures(vec![], vec![named("a", "", "Goblin", 105.0, 105.0)]);
    m.set_device_pixel_ratio(2.0);
    for zoom in [1.0, 0.5, 3.0] {
        m.camera.zoom = zoom;
        m.camera.origin = Pt::new(0.0, 0.0);
        for r in m.take_label_requests() {
            m.mark_label_loaded(&r.key, 160, 40); // 80x20 CSS px at dpr 2
        }
        let list = m.draw_list();
        let items = label_items(&list);
        assert_eq!(items.len(), 1);
        let DrawItem::Image { x0, y0, x1, y1, .. } = items[0].1 else {
            unreachable!()
        };
        let cx = (105.0 * zoom) as f32;
        let r = (35.0 * zoom).max(3.0) as f32;
        assert!(((x0 + x1) * 0.5 - cx).abs() < 0.01, "centred");
        assert!((x1 - x0 - 80.0).abs() < 0.01 && (y1 - y0 - 20.0).abs() < 0.01);
        assert!((y0 - (105.0 * zoom as f32 + r + LABEL_GAP_PX)).abs() < 0.01);
    }
}

#[test]
fn label_is_drawn_after_the_token_and_every_ring() {
    let mut t = named("a", "", "Goblin", 105.0, 105.0);
    t.health_state = HealthState::Bloodied as i32;
    t.conditions = vec!["prone".into()];
    let mut other = named("b", "", "Wisp", 120.0, 120.0);
    other.health_state = HealthState::Down as i32;
    let mut m = model_with_creatures(vec![], vec![t, other]);
    m.pointer_down(105.0, 105.0, 0); // selects a token
    m.set_highlights(["a".to_string(), "b".to_string()]);
    load_labels(&mut m);
    let list = m.draw_list();
    let labels = label_items(&list);
    assert_eq!(labels.len(), 2);
    let last_other = list.items.iter().rposition(|i| !is_label(i)).unwrap();
    assert!(labels.iter().all(|(i, _)| *i > last_other));
}

#[test]
fn a_label_is_not_drawn_until_it_is_ready() {
    let mut m = model_with_creatures(vec![], vec![named("a", "", "Goblin", 105.0, 105.0)]);
    let reqs = m.take_label_requests();
    assert!(label_items(&m.draw_list()).is_empty());
    m.mark_label_failed(&reqs[0].key);
    assert!(label_items(&m.draw_list()).is_empty());
    assert_eq!(m.label_state(&reqs[0].key), Some(ImageState::Failed));
}

#[test]
fn each_label_is_requested_once_per_text_and_ratio() {
    let mut m = model_with_creatures(
        vec![],
        vec![
            named("a", "", "Goblin", 105.0, 105.0),
            named("b", "", "Goblin", 175.0, 105.0),
        ],
    );
    assert_eq!(m.take_label_requests().len(), 1);
    assert!(m.take_label_requests().is_empty());
    // A new device pixel ratio is a new bitmap.
    m.set_device_pixel_ratio(3.0);
    let r = m.take_label_requests();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].dpr, 3.0);
    m.set_device_pixel_ratio(f64::NAN);
    m.set_device_pixel_ratio(-1.0);
    assert!(m.take_label_requests().is_empty());
}

#[test]
fn labels_for_tokens_not_drawn_are_not_requested() {
    let mut other_scene = named("a", "", "Elsewhere", 105.0, 105.0);
    other_scene.scene_id = "other".into();
    let mut other_level = named("b", "", "Upstairs", 105.0, 105.0);
    other_level.level_id = "L2".into();
    let mut m = model_with_creatures(
        vec![],
        vec![
            other_scene,
            other_level,
            named("c", "", "Here", 105.0, 105.0),
        ],
    );
    assert_eq!(label_texts(&mut m), vec!["Here".to_string()]);
}

#[test]
fn a_dragged_tokens_label_follows_it() {
    let mut t = named("a", "", "Aria", 105.0, 105.0);
    t.controller_user_ids = vec!["u".into()];
    let mut m = model_with_creatures(vec![], vec![t]);
    load_labels(&mut m);
    let before = label_origin(&m.draw_list());
    m.pointer_down(105.0, 105.0, 0);
    m.pointer_move(130.0, 120.0);
    m.pointer_move(305.0, 205.0);
    assert!(m.is_dragging());
    let list = m.draw_list();
    let after = label_origin(&list);
    assert!((after.0 - before.0 - 200.0).abs() < 0.01);
    assert!((after.1 - before.1 - 100.0).abs() < 0.01);
    // Still on top of the dragged token's own rings.
    let last_ring = list
        .items
        .iter()
        .rposition(|i| matches!(i, DrawItem::Ring { .. }))
        .unwrap();
    assert!(label_items(&list)[0].0 > last_ring);
}

#[test]
fn a_url_shaped_label_key_never_becomes_a_fetch() {
    // Names that look like URLs or like the key prefix itself.
    let mut m = model_with_creatures(
        vec![],
        vec![
            named("a", "", "https://evil.example/x.png", 105.0, 105.0),
            named("b", "", "label:1.00:80:Goblin", 175.0, 105.0),
            named("c", "", "javascript:alert(1)", 245.0, 105.0),
        ],
    );
    let reqs = m.take_label_requests();
    assert_eq!(reqs.len(), 3);
    for r in &reqs {
        assert!(!loadable_url(&r.key), "{} must not be fetchable", r.key);
    }
    // No token has an image, so nothing at all is fetched.
    assert!(m.take_image_requests().is_empty());
}

#[test]
fn label_text_is_capped_and_cleaned() {
    let long = "x".repeat(500);
    let mut m = model_with_creatures(vec![], vec![named("a", "", &long, 105.0, 105.0)]);
    let reqs = m.take_label_requests();
    assert_eq!(reqs[0].text.chars().count(), 120);
    let t = named("b", "", "  Aria\n\t ", 0.0, 0.0);
    assert_eq!(m.label_text(&t).as_deref(), Some("Aria"));
}

#[test]
fn label_width_step_follows_the_token_diameter() {
    let w = Model::label_width_for;
    assert_eq!(w(19.9), None);
    assert_eq!(w(f64::NAN), None);
    assert_eq!(w(20.0), Some(40)); // 25 clamps up to 40
    assert_eq!(w(40.0), Some(40)); // 50 rounds down to 40
    assert_eq!(w(48.0), Some(60)); // 60 exactly
    assert_eq!(w(70.0), Some(80)); // 87.5 -> 80
    assert_eq!(w(112.0), Some(140)); // 140 exactly
    assert_eq!(w(500.0), Some(140)); // clamps down to 140
}

#[test]
fn request_carries_the_width_and_the_key_includes_it() {
    let mut m = model_with_creatures(vec![], vec![named("a", "", "Goblin", 105.0, 105.0)]);
    let r = m.take_label_requests();
    assert_eq!(
        (r[0].max_width, r[0].key.as_str()),
        (80, "label:1.00:80:Goblin")
    );
    // Zooming to another step asks again, once; coming back reuses the cache.
    m.camera.zoom = 2.0; // 140 px across -> 140
    let r = m.take_label_requests();
    assert_eq!((r.len(), r[0].max_width), (1, 140));
    assert!(m.take_label_requests().is_empty());
    m.camera.zoom = 1.0;
    assert!(m.take_label_requests().is_empty());
    // Zooming within one step does not ask again.
    m.camera.zoom = 1.05;
    assert!(m.take_label_requests().is_empty());
}

#[test]
fn labels_are_hidden_below_twenty_px_and_not_requested() {
    let mut m = model_with_creatures(vec![], vec![named("a", "", "Goblin", 105.0, 105.0)]);
    m.camera.zoom = 0.28; // 19.6 px across
    assert!(m.take_label_requests().is_empty());
    assert!(label_items(&m.draw_list()).is_empty());
    m.camera.zoom = 0.3; // 21 px across
    for r in load_labels(&mut m) {
        assert_eq!(r.max_width, 40);
    }
    assert_eq!(label_items(&m.draw_list()).len(), 1);
    m.camera.zoom = 0.25;
    assert!(label_items(&m.draw_list()).is_empty());
}

#[test]
fn rename_still_updates_the_label_at_the_current_width() {
    let mut m = model_with_creatures(
        vec![creature("c1", "Aria")],
        vec![named("a", "c1", "tok", 105.0, 105.0)],
    );
    load_labels(&mut m);
    upsert_creature(&mut m, "c1", "Brannoch Vale");
    let r = load_labels(&mut m);
    assert_eq!((r[0].text.as_str(), r[0].max_width), ("Brannoch Vale", 80));
    assert_eq!(label_items(&m.draw_list()).len(), 1);
}

// ---------------------------------------------------------- spell effects

const T0: f64 = 1_000_000.0;

fn hit_on(target: &str, damage: Option<DamageType>) -> TargetOutcome {
    TargetOutcome {
        token_id: target.into(),
        outcome: HitOutcome::Hit as i32,
        damage: damage
            .map(|t| DamageApplied {
                r#type: t as i32,
                rolled: 5,
                applied: 5,
            })
            .into_iter()
            .collect(),
        damage_rolls: vec![RollResult::default()],
        ..Default::default()
    }
}

fn resolved(seq: u64, id: &str, source: &str, outcomes: Vec<TargetOutcome>) -> Event {
    Event {
        seq,
        at_ms: T0 as i64,
        kind: Some(event::Kind::ResolutionUpdated(ResolutionUpdated {
            resolution: Some(Resolution {
                resolution_id: id.into(),
                source_token_id: source.into(),
                ability_id: "bolt".into(),
                ability_name: "Bolt".into(),
                state: ResolutionState::Done as i32,
                outcomes,
                warnings: vec![],
            }),
        })),
        ..Default::default()
    }
}

/// GM view: "a" at (105, 105), "b" five cells east, labelled so the order of
/// effects and labels can be checked.
fn effects_model() -> Model {
    let mut m = model_with_creatures(
        vec![],
        vec![
            named("a", "", "Aria", 105.0, 105.0),
            named("b", "", "Bandit", 455.0, 105.0),
        ],
    );
    m.set_time(T0);
    load_labels(&mut m);
    m
}

fn glows(list: &DrawList) -> Vec<(usize, &DrawItem)> {
    list.items
        .iter()
        .enumerate()
        .filter(|(_, i)| matches!(i, DrawItem::Glow { .. }))
        .collect()
}

fn glow_centres(list: &DrawList) -> Vec<(f32, f32)> {
    glows(list)
        .into_iter()
        .map(|(_, g)| match g {
            DrawItem::Glow { cx, cy, .. } => (*cx, *cy),
            _ => unreachable!(),
        })
        .collect()
}

#[test]
fn a_live_resolution_plays_above_tokens_and_below_labels_then_stops() {
    let mut m = effects_model();
    assert!(!m.is_animating());
    assert!(glows(&m.draw_list()).is_empty());
    let bytes = server_bytes(server_message::Kind::Event(resolved(
        7,
        "r1",
        "a",
        vec![hit_on("b", Some(DamageType::Fire))],
    )));
    assert_eq!(m.apply_server_message(&bytes).unwrap(), Applied::Event);
    assert!(m.is_animating());
    m.set_time(T0 + 30.0);
    let list = m.draw_list();
    let g = glows(&list);
    assert!(!g.is_empty());
    let last_token = list
        .items
        .iter()
        .rposition(|i| matches!(i, DrawItem::Disc { .. } | DrawItem::Ring { .. }))
        .unwrap();
    let first_label = label_items(&list)[0].0;
    assert!(g.iter().all(|(i, _)| *i > last_token && *i < first_label));
    // A bolt leaves "a" eastward, coloured fire.
    assert!(g.iter().any(|(_, d)| matches!(
        d,
        DrawItem::Glow {
            shape: GlowShape::Streak,
            additive: true,
            color,
            ..
        } if color[0] == 1.0 && color[1] < 0.6
    )));
    // Frames are needed only while it plays.
    m.set_time(T0 + 1300.0);
    assert!(!m.is_animating());
    assert!(glows(&m.draw_list()).is_empty());
}

#[test]
fn effects_follow_the_camera() {
    let mut m = effects_model();
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    m.set_time(T0 + 600.0); // the impact, at "b"
    assert!(glow_centres(&m.draw_list()).contains(&(455.0, 105.0)));
    m.camera.zoom = 2.0;
    m.camera.origin = Pt::new(100.0, 0.0);
    assert!(glow_centres(&m.draw_list()).contains(&(710.0, 210.0)));
}

#[test]
fn snapshot_history_is_never_animated() {
    let mut m = effects_model();
    let mut s = snapshot("u", Role::Gm, vec![named("a", "", "Aria", 105.0, 105.0)]);
    s.tokens.push(named("b", "", "Bandit", 455.0, 105.0));
    s.history = vec![resolved(4, "old", "a", vec![hit_on("b", None)])];
    m.apply_server_message(&server_bytes(server_message::Kind::Snapshot(s)))
        .unwrap();
    assert!(!m.is_animating());
}

#[test]
fn a_snapshot_stops_effects_and_a_repeat_does_not_replay() {
    let mut m = effects_model();
    let e = resolved(7, "r", "a", vec![hit_on("b", None)]);
    m.apply_event(e.clone());
    assert!(m.is_animating());
    let mut s = snapshot("u", Role::Gm, vec![named("a", "", "Aria", 105.0, 105.0)]);
    s.tokens.push(named("b", "", "Bandit", 455.0, 105.0));
    m.apply_snapshot(s);
    assert!(!m.is_animating());
    m.apply_event(e);
    assert!(
        !m.is_animating(),
        "the same resolution id never plays twice"
    );
}

#[test]
fn a_resumed_replay_of_old_events_does_not_play() {
    let mut m = effects_model();
    m.apply_event(resolved(7, "live", "a", vec![hit_on("b", None)]));
    m.set_time(T0 + 120_000.0);
    // Two minutes on, a resume replays an event from back then.
    m.apply_event(resolved(8, "old", "a", vec![hit_on("b", None)]));
    assert!(!m.is_animating());
}

#[test]
fn a_clock_step_does_not_silence_effects_after_the_next_snapshot() {
    let mut m = effects_model();
    m.apply_event(resolved(7, "first", "a", vec![hit_on("b", None)]));
    // The device clock steps forward 10 s.
    m.set_time(T0 + 10_000.0);
    m.apply_event(resolved(8, "late", "a", vec![hit_on("b", None)]));
    assert!(!m.is_animating(), "looks like a replay until a snapshot");
    let mut s = snapshot("u", Role::Gm, vec![named("a", "", "Aria", 105.0, 105.0)]);
    s.tokens.push(named("b", "", "Bandit", 455.0, 105.0));
    m.apply_snapshot(s);
    m.apply_event(resolved(9, "after", "a", vec![hit_on("b", None)]));
    assert!(m.is_animating(), "live effects play again");
}

#[test]
fn a_hidden_source_is_never_revealed_to_a_player() {
    // The player's renderer never received the hidden token "lurker".
    let mut m = model_as(
        "p1",
        Role::Player,
        vec![token("b", 455.0, 105.0, CreatureSize::Medium, &[])],
    );
    m.set_time(T0);
    m.apply_event(resolved(7, "r", "lurker", vec![hit_on("b", None)]));
    assert!(m.is_animating(), "the target still shows it was hit");
    let mut t = T0;
    while t < T0 + 1200.0 {
        m.set_time(t);
        for (_, g) in glows(&m.draw_list()) {
            let DrawItem::Glow { shape, cx, cy, .. } = g else {
                unreachable!()
            };
            assert_ne!(*shape, GlowShape::Streak, "no bolt from a hidden token");
            assert!((cx - 455.0).abs() < 105.0 && (cy - 105.0).abs() < 105.0);
        }
        t += 20.0;
    }
}

#[test]
fn targets_not_on_the_current_view_are_skipped() {
    let mut m = effects_model();
    let mut elsewhere = named("c", "", "Cat", 300.0, 300.0);
    elsewhere.scene_id = "other".into();
    m.apply_event(event_of(event::Kind::TokenUpserted(TokenUpserted {
        token: Some(elsewhere),
    })));
    m.apply_event(resolved(7, "r", "a", vec![hit_on("c", None)]));
    assert!(!m.is_animating());
}

#[test]
fn the_source_sheet_colours_a_withheld_damage_type() {
    let ability = Ability {
        ability_id: "bolt".into(),
        steps: vec![EffectStep {
            step: Some(effect_step::Step::Attack(AttackStep {
                to_hit_bonus: 5,
                damage: vec![DamagePart {
                    dice: "1d10".into(),
                    r#type: DamageType::Cold as i32,
                }],
            })),
        }],
        ..Default::default()
    };
    let mut wizard = creature("w", "Wizard");
    wizard.abilities = vec![ability];
    let mut m = model_with_creatures(
        vec![wizard],
        vec![
            named("a", "w", "Aria", 105.0, 105.0),
            named("b", "", "Bandit", 455.0, 105.0),
        ],
    );
    m.set_time(T0);
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    let cold = crate::effects::damage_color(DamageType::Cold as i32);
    assert_eq!(m.effects().instances()[0].color, cold);
}

#[test]
fn effects_can_be_turned_off_for_reduced_motion() {
    let mut m = effects_model();
    assert!(m.effects_enabled());
    m.apply_event(resolved(7, "a1", "a", vec![hit_on("b", None)]));
    m.set_effects_enabled(false);
    assert!(!m.is_animating());
    m.apply_event(resolved(8, "a2", "a", vec![hit_on("b", None)]));
    assert!(!m.is_animating());
    assert!(glows(&m.draw_list()).is_empty());
    // Back on, and the next live one plays.
    m.set_effects_enabled(true);
    m.apply_event(resolved(9, "a3", "a", vec![hit_on("b", None)]));
    assert!(m.is_animating());
}

#[test]
fn an_undo_drops_effects_that_have_not_started() {
    let mut m = effects_model();
    let mut o = hit_on("b", None);
    o.dropped_to_zero = true;
    m.apply_event(resolved(7, "r", "a", vec![o]));
    assert_eq!(m.effects().instances().len(), 2);
    m.apply_event(event_of(event::Kind::EventUndone(EventUndone {
        undone_seq: 7,
    })));
    // The bolt in flight finishes; the pulse that had not begun is gone.
    assert_eq!(m.effects().instances().len(), 1);
}

#[test]
fn held_effects_wait_for_release_and_then_play() {
    let mut m = effects_model();
    m.set_effects_held(true);
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    assert!(glows(&m.draw_list()).is_empty());
    // A long hold does not use the effect up.
    m.set_time(T0 + 5000.0);
    assert!(glows(&m.draw_list()).is_empty());
    assert!(m.is_animating());
    m.set_effects_held(false);
    m.set_time(T0 + 5300.0);
    assert!(!glows(&m.draw_list()).is_empty());
    m.set_time(T0 + 15_000.0);
    assert!(!m.is_animating());
}

#[test]
fn a_snapshot_while_held_drops_held_effects() {
    let mut m = effects_model();
    m.set_effects_held(true);
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    assert!(m.is_animating());
    m.apply_snapshot(snapshot("u", Role::Gm, vec![]));
    assert!(!m.is_animating());
    m.set_effects_held(false);
    assert!(!m.is_animating());
}

#[test]
fn an_undo_while_held_drops_held_effects() {
    let mut m = effects_model();
    m.set_effects_held(true);
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    m.apply_event(event_of(event::Kind::EventUndone(EventUndone {
        undone_seq: 7,
    })));
    assert!(!m.is_animating());
}

#[test]
fn holding_does_not_stop_effects_already_playing() {
    let mut m = effects_model();
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    m.set_time(T0 + crate::effects::HOLD_GRACE_MS + 50.0);
    m.set_effects_held(true);
    assert!(!glows(&m.draw_list()).is_empty());
}

#[test]
fn a_hold_raised_just_after_the_resolution_holds_its_effects() {
    // The host's order: the DONE resolution plans its effects first, and the
    // dice player raises the hold a few ms later.
    let mut m = effects_model();
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    m.set_time(T0 + 8.0);
    m.set_effects_held(true);
    assert!(glows(&m.draw_list()).is_empty());
    m.set_time(T0 + 4000.0);
    assert!(glows(&m.draw_list()).is_empty());
    assert!(m.is_animating());
    m.set_effects_held(false);
    let first = m
        .effects()
        .instances()
        .iter()
        .map(|i| i.start_ms)
        .fold(f64::MAX, f64::min);
    assert_eq!(first, T0 + 4000.0);
    m.set_time(T0 + 4050.0);
    assert!(!glows(&m.draw_list()).is_empty());
    m.set_time(T0 + 15_000.0);
    assert!(!m.is_animating());
}

#[test]
fn the_clock_never_runs_backwards() {
    let mut m = effects_model();
    m.apply_event(resolved(7, "r", "a", vec![hit_on("b", None)]));
    m.set_time(T0 + 2000.0);
    m.set_time(T0);
    m.set_time(f64::NAN);
    assert!(!m.is_animating());
}

// ------------------------------------------------------------- pings (#218)

/// The one `PingIntent` in an encoded `ClientMessage`.
fn decode_ping(bytes: &[u8]) -> (String, PingIntent) {
    let msg = ClientMessage::decode(bytes).expect("decodes");
    let Some(client_message::Kind::Intent(i)) = msg.kind else {
        panic!("not an intent");
    };
    let Some(intent::Kind::Ping(p)) = i.kind else {
        panic!("not a ping");
    };
    (i.client_intent_id, p)
}

/// `player_model` with its clock at `T0`.
fn ping_model() -> Model {
    let mut m = player_model();
    m.set_time(T0);
    m
}

#[test]
fn a_press_held_on_empty_ground_sends_one_ping() {
    let mut m = ping_model();
    m.pointer_down(400.0, 300.0, 0);
    assert!(m.is_holding());
    assert!(m.is_animating(), "the host must keep timing the hold");
    m.set_time(T0 + HOLD_MS - 1.0);
    assert!(m.take_intents().is_empty());
    // A little wobble inside the slop still counts as holding still.
    m.pointer_move(404.0, 303.0);
    m.set_time(T0 + HOLD_MS);
    let sent = m.take_intents();
    assert_eq!(sent.len(), 1);
    let (id, ping) = decode_ping(&sent[0]);
    assert!(id.starts_with("ci-abc-"));
    assert_eq!(ping.level_id, "L1");
    // The spot pressed, not where the wobble went.
    assert_eq!(ping.position, v2(400.0, 300.0));
    assert!(!m.is_holding());
    // The press is spent: the rest of it pans nothing and sends nothing more.
    let origin = m.camera().origin;
    m.pointer_move(500.0, 300.0);
    assert_eq!(m.pointer_up(500.0, 300.0, T0 + 900.0), None);
    assert_eq!(m.camera().origin, origin);
    m.set_time(T0 + 5000.0);
    assert!(m.take_intents().is_empty());
}

#[test]
fn a_press_that_drifts_past_the_slop_pans_and_sends_nothing() {
    let mut m = ping_model();
    let origin = m.camera().origin;
    m.pointer_down(400.0, 300.0, 0);
    m.pointer_move(400.0 + PICK_SLOP_PX + 1.0, 300.0);
    assert!(!m.is_holding());
    assert_ne!(m.camera().origin, origin, "the map pans as before");
    // Coming back near the start does not arm it again.
    m.pointer_move(400.0, 300.0);
    m.set_time(T0 + HOLD_MS * 3.0);
    assert!(m.take_intents().is_empty());
    assert_eq!(m.pointer_up(400.0, 300.0, T0 + HOLD_MS * 3.0), None);
}

#[test]
fn a_release_before_the_hold_is_an_ordinary_click() {
    let mut m = ping_model();
    select_at(&mut m, 385.0, 245.0);
    assert_eq!(m.selected(), Some("theirs"));
    m.pointer_down(600.0, 500.0, 0);
    m.set_time(T0 + HOLD_MS - 50.0);
    m.pointer_up(600.0, 500.0, T0 + HOLD_MS - 50.0);
    m.set_time(T0 + HOLD_MS * 2.0);
    assert!(m.take_intents().is_empty());
    // A click on empty ground still clears the selection.
    assert_eq!(m.selected(), None);
}

#[test]
fn no_ping_while_picking_targets() {
    let mut m = ping_model();
    m.set_picking(true);
    // On empty ground, on someone else's token and on one's own.
    for (x, y) in [(600.0, 500.0), (385.0, 245.0), (105.0, 105.0)] {
        m.pointer_down(x, y, 0);
        assert!(!m.is_holding());
        m.set_time(m.clock_ms + HOLD_MS * 2.0);
        m.pointer_up(x, y, m.clock_ms);
    }
    assert!(m.take_intents().is_empty());
    // Picking turned on during a hold ends it.
    m.set_picking(false);
    m.pointer_down(600.0, 500.0, 0);
    assert!(m.is_holding());
    m.set_picking(true);
    m.set_time(m.clock_ms + HOLD_MS * 2.0);
    assert!(m.take_intents().is_empty());
}

#[test]
fn an_own_token_that_moved_sends_no_ping_but_its_move() {
    let mut m = ping_model();
    m.pointer_down(105.0, 105.0, 0);
    assert!(m.is_holding());
    // Past the 3 px drag threshold but inside the 8 px slop: a drag now.
    m.pointer_move(105.0 + DRAG_THRESHOLD_PX + 1.0, 105.0);
    assert!(!m.is_holding());
    m.set_time(T0 + HOLD_MS * 2.0);
    assert!(m.take_intents().is_empty());
    m.pointer_move(175.0, 105.0);
    let bytes = m
        .pointer_up(175.0, 105.0, T0 + HOLD_MS * 2.0)
        .expect("a move");
    let (_, mv) = decode_move(&bytes);
    assert_eq!(mv.token_id, "mine");
}

#[test]
fn a_hold_on_an_own_token_pings_without_dragging_or_selecting() {
    let mut m = ping_model();
    select_at(&mut m, 385.0, 245.0);
    m.pointer_down(105.0, 105.0, 0);
    m.set_time(T0 + HOLD_MS);
    let sent = m.take_intents();
    assert_eq!(sent.len(), 1);
    assert_eq!(decode_ping(&sent[0]).1.position, v2(105.0, 105.0));
    // The selection is as it was before the press.
    assert_eq!(m.selected(), Some("theirs"));
    // Moving on afterwards drags nothing and sends no move.
    m.pointer_move(200.0, 105.0);
    assert!(!m.is_dragging());
    assert_eq!(m.pointer_up(200.0, 105.0, T0 + HOLD_MS + 100.0), None);
    assert_eq!(pos(&m, "mine"), (105.0, 105.0));
}

#[test]
fn a_hold_on_someone_elses_token_pings_and_selects_nothing() {
    let mut m = ping_model();
    m.pointer_down(385.0, 245.0, 0);
    m.set_time(T0 + HOLD_MS);
    assert_eq!(m.take_intents().len(), 1);
    assert_eq!(m.selected(), None);
}

#[test]
fn other_buttons_cancels_and_snapshots_send_no_ping() {
    let mut m = ping_model();
    m.pointer_down(400.0, 300.0, 2);
    assert!(!m.is_holding());
    m.pointer_down(400.0, 300.0, 0);
    m.pointer_cancel();
    assert!(!m.is_holding());
    m.pointer_down(400.0, 300.0, 0);
    m.apply_snapshot(snapshot("p", Role::Player, vec![]));
    assert!(!m.is_holding());
    m.set_time(T0 + HOLD_MS * 2.0);
    assert!(m.take_intents().is_empty());
}

#[test]
fn no_hold_without_a_level_or_beyond_the_servers_range() {
    let mut m = Model::new(1);
    m.resize(800.0, 600.0);
    m.pointer_down(400.0, 300.0, 0);
    assert!(!m.is_holding());
    let mut m = ping_model();
    m.camera.origin = Pt::new(2.0e6, 0.0);
    m.pointer_down(400.0, 300.0, 0);
    assert!(!m.is_holding());
}

fn pinged(seq: u64, actor: &str, level: &str, x: f32, y: f32) -> Event {
    Event {
        seq,
        at_ms: T0 as i64,
        scene_id: "S".into(),
        actor_user_id: actor.into(),
        kind: Some(event::Kind::Pinged(Pinged {
            level_id: level.into(),
            position: v2(x, y),
        })),
        ..Default::default()
    }
}

fn ping_rings(list: &DrawList) -> Vec<(f32, f32, [f32; 4])> {
    list.items
        .iter()
        .filter_map(|i| match i {
            DrawItem::Glow {
                shape: GlowShape::Ring,
                cx,
                cy,
                color,
                ..
            } => Some((*cx, *cy, *color)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pinged_event_draws_a_ring_in_the_pingers_colour() {
    let mut m = effects_model();
    let bytes = server_bytes(server_message::Kind::Event(pinged(
        7, "p2", "L1", 300.0, 200.0,
    )));
    assert_eq!(m.apply_server_message(&bytes).unwrap(), Applied::Event);
    assert!(m.is_animating());
    m.set_time(T0 + 100.0);
    let r = ping_rings(&m.draw_list());
    assert!(!r.is_empty());
    let want = color_for_id("p2");
    for (cx, cy, c) in &r {
        assert_eq!((*cx, *cy), (300.0, 200.0));
        assert_eq!(&c[..3], &want[..3]);
    }
    m.set_time(T0 + crate::effects::PING_MS + 1.0);
    assert!(!m.is_animating());
    assert!(ping_rings(&m.draw_list()).is_empty());
}

#[test]
fn a_ping_seen_before_or_replayed_late_does_not_play() {
    let mut m = effects_model();
    m.apply_event(pinged(7, "p2", "L1", 300.0, 200.0));
    m.set_time(T0 + crate::effects::PING_MS + 1.0);
    assert!(!m.is_animating());
    // The same event again (a resume) and one older than the snapshot.
    m.apply_event(pinged(7, "p2", "L1", 300.0, 200.0));
    m.apply_event(pinged(3, "p2", "L1", 300.0, 200.0));
    assert!(!m.is_animating());
    // A newer seq whose server time is long past is history, not news.
    let mut late = pinged(8, "p2", "L1", 300.0, 200.0);
    late.at_ms = (T0 - 60_000.0) as i64;
    m.apply_event(late);
    assert!(!m.is_animating());
}

#[test]
fn a_ping_elsewhere_or_with_reduced_motion_draws_nothing() {
    let mut m = effects_model();
    m.apply_event(pinged(7, "p2", "L2", 300.0, 200.0));
    let mut other_scene = pinged(8, "p2", "L1", 300.0, 200.0);
    other_scene.scene_id = "S2".into();
    m.apply_event(other_scene);
    m.apply_event(pinged(9, "p2", "L1", f32::NAN, 200.0));
    assert!(!m.is_animating());
    m.set_effects_enabled(false);
    m.apply_event(pinged(10, "p2", "L1", 300.0, 200.0));
    assert!(!m.is_animating());
    assert!(ping_rings(&m.draw_list()).is_empty());
}

// -------------------------------------------------------------------- walls

/// The shared wall crossing vectors (ADR 0021 section 8).
const WALL_VECTORS: &str = include_str!("../../../../contracts/fixtures/walls/crossings.txt");

fn vector_kind(field: &str) -> i32 {
    WallKind::from_str_name(&format!("WALL_KIND_{field}"))
        .map(|k| k as i32)
        .unwrap_or_else(|| field.parse().expect("a WallKind name or number"))
}

#[test]
fn every_wall_vector_gives_its_answer() {
    let mut count = 0;
    for line in WALL_VECTORS
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let f: Vec<&str> = line.split_whitespace().collect();
        let num = |s: &str| -> f32 {
            s.parse()
                .unwrap_or_else(|e| panic!("{}: {s:?} is not an f32: {e}", f[0]))
        };
        let w = Wall {
            wall_id: f[0].into(),
            level_id: String::new(),
            a: v2(num(f[3]), num(f[4])),
            b: v2(num(f[5]), num(f[6])),
            kind: vector_kind(f[1]),
            open: f[2] == "1",
        };
        let points: Vec<Vec2> = f[8..]
            .chunks(2)
            .map(|c| Vec2 {
                x: num(c[0]),
                y: num(c[1]),
            })
            .collect();
        let got = walls::first_blocking(Some(&points[0]), &points[1..], &[&w]);
        let want = f[7] == "blocked";
        assert_eq!(got.is_some(), want, "{}: got {got:?}", f[0]);
        if let Some((_, wall)) = got {
            assert_eq!(wall, 0, "{}", f[0]);
        }
        count += 1;
    }
    assert!(count > 50, "only {count} vectors");
}

#[test]
fn a_path_point_with_no_integer_form_blocks_when_a_wall_applies() {
    let w = wall("w", WallKind::Wall, (100.0, 100.0), (200.0, 100.0));
    let start = Vec2 { x: 0.0, y: 0.0 };
    for bad in [f32::NAN, f32::INFINITY, 2.0e6] {
        let path = [Vec2 { x: 10.0, y: 10.0 }, Vec2 { x: bad, y: 10.0 }];
        assert_eq!(
            walls::first_blocking(Some(&start), &path, &[&w]),
            Some((1, 0)),
            "{bad}"
        );
        // With no blocking wall nothing is judged here (the server refuses
        // such a path as bad_coordinate first).
        assert_eq!(walls::first_blocking(Some(&start), &path, &[]), None);
    }
    // Without a stored position the path starts at its first point.
    let path = [Vec2 { x: 150.0, y: 50.0 }, Vec2 { x: 150.0, y: 150.0 }];
    assert_eq!(walls::first_blocking(None, &path, &[&w]), Some((1, 0)));
}

fn wall(id: &str, kind: WallKind, a: (f32, f32), b: (f32, f32)) -> Wall {
    Wall {
        wall_id: id.into(),
        level_id: String::new(),
        a: v2(a.0, a.1),
        b: v2(b.0, b.1),
        kind: kind as i32,
        open: false,
    }
}

fn door(id: &str, a: (f32, f32), b: (f32, f32), open: bool) -> Wall {
    Wall {
        open,
        ..wall(id, WallKind::Door, a, b)
    }
}

/// Replace the scene's walls the way the server does: a `SceneUpserted`.
fn set_walls(m: &mut Model, walls: Vec<Wall>) {
    let mut sc = m.active_scene().expect("a scene").clone();
    sc.walls = walls;
    m.apply_event(event_of(event::Kind::SceneUpserted(SceneUpserted {
        scene: Some(sc),
    })));
}

/// A wall on the grid line x = 210 from y = 0 down to y = 280, between the
/// player's token at (105, 105) and the cell centre (315, 105).
fn corner_wall() -> Wall {
    wall("corner", WallKind::Wall, (210.0, 0.0), (210.0, 280.0))
}

/// The four sides of the cell whose centre is (385, 385).
fn sealed_cell() -> Vec<Wall> {
    vec![
        wall("n", WallKind::Wall, (350.0, 350.0), (420.0, 350.0)),
        wall("e", WallKind::Wall, (420.0, 350.0), (420.0, 420.0)),
        wall("s", WallKind::Wall, (350.0, 420.0), (420.0, 420.0)),
        wall("w", WallKind::Wall, (350.0, 350.0), (350.0, 420.0)),
    ]
}

/// A room from (280, 280) to (560, 560) whose only way in is a one-cell door
/// on its north side, from (350, 280) to (420, 280).
fn room_with_door(open: bool) -> Vec<Wall> {
    vec![
        wall("nw", WallKind::Wall, (280.0, 280.0), (350.0, 280.0)),
        door("door", (350.0, 280.0), (420.0, 280.0), open),
        wall("ne", WallKind::Wall, (420.0, 280.0), (560.0, 280.0)),
        wall("e", WallKind::Wall, (560.0, 280.0), (560.0, 560.0)),
        wall("s", WallKind::Wall, (280.0, 560.0), (560.0, 560.0)),
        wall("w", WallKind::Wall, (280.0, 280.0), (280.0, 560.0)),
    ]
}

fn line_items(list: &DrawList) -> Vec<(usize, [f32; 4], [f32; 4])> {
    list.items
        .iter()
        .enumerate()
        .filter_map(|(n, i)| match i {
            DrawItem::Line {
                x0,
                y0,
                x1,
                y1,
                color,
                ..
            } => Some((n, [*x0, *y0, *x1, *y1], *color)),
            _ => None,
        })
        .collect()
}

fn route_lines(m: &Model) -> usize {
    line_items(&m.draw_list())
        .iter()
        .filter(|(_, _, c)| *c == ROUTE_COLOR)
        .count()
}

fn red_ring(m: &Model) -> bool {
    !rings_of(m, DROP_RING_BLOCKED_COLOR).is_empty()
}

/// Press on a token at `from` and drag it to `to`, without releasing.
fn drag_to(m: &mut Model, from: (f64, f64), to: (f64, f64)) {
    m.pointer_down(from.0, from.1, 0);
    m.pointer_move((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
    m.pointer_move(to.0, to.1);
    assert!(m.is_dragging());
}

fn sent_path(bytes: &[u8]) -> Vec<Vec2> {
    decode_move(bytes).1.path
}

fn start_of(m: &Model, id: &str) -> Vec2 {
    m.token(id).unwrap().position.unwrap()
}

#[test]
fn a_drag_around_a_corner_sends_a_route_whose_legs_are_clear() {
    let mut m = player_model();
    set_walls(&mut m, vec![corner_wall()]);
    let w = corner_wall();
    let start = start_of(&m, "mine");
    let dest = Vec2 { x: 315.0, y: 105.0 };
    // The straight move touches the wall.
    assert!(walls::first_blocking(Some(&start), &[dest], &[&w]).is_some());

    drag_to(&mut m, (105.0, 105.0), (315.0, 105.0));
    // The route is drawn under the token and the drop ring stays white.
    assert!(route_lines(&m) >= 2);
    assert!(!red_ring(&m));
    assert!(!rings_of(&m, DROP_RING_COLOR).is_empty());
    let list = m.draw_list();
    let last_route = line_items(&list)
        .iter()
        .filter(|(_, _, c)| *c == ROUTE_COLOR)
        .map(|(n, _, _)| *n)
        .max()
        .unwrap();
    let dragged_disc = list
        .items
        .iter()
        .rposition(|i| matches!(i, DrawItem::Disc { .. }))
        .unwrap();
    assert!(last_route < dragged_disc);

    let bytes = m.pointer_up(315.0, 105.0, 0.0).expect("a move");
    let path = sent_path(&bytes);
    assert!(path.len() > 1, "{path:?}");
    assert!(path.len() <= walls::MAX_ROUTE_POINTS);
    assert_eq!(path.last(), Some(&dest));
    assert_eq!(walls::first_blocking(Some(&start), &path, &[&w]), None);
    // Every waypoint is a cell centre, as the server would see it.
    for p in &path {
        assert_eq!(
            ((p.x - 35.0) % 70.0, (p.y - 35.0) % 70.0),
            (0.0, 0.0),
            "{p:?}"
        );
    }
    // The preview is the destination, as for any drag.
    assert!(m.has_pending("mine"));
    assert!(m
        .draw_list()
        .items
        .iter()
        .any(|i| matches!(i, DrawItem::Disc { cx, cy, .. } if (*cx, *cy) == (315.0, 105.0))));
}

#[test]
fn a_large_token_routes_on_grid_corners() {
    let mut m = model_as(
        "p",
        Role::Player,
        vec![token("big", 140.0, 140.0, CreatureSize::Large, &["p"])],
    );
    set_walls(&mut m, vec![corner_wall()]);
    drag_to(&mut m, (140.0, 140.0), (280.0, 140.0));
    assert!(!red_ring(&m));
    let bytes = m.pointer_up(280.0, 140.0, 0.0).unwrap();
    let path = sent_path(&bytes);
    assert!(path.len() > 1, "{path:?}");
    assert_eq!(path.last(), Some(&Vec2 { x: 280.0, y: 140.0 }));
    for p in &path {
        assert_eq!((p.x % 70.0, p.y % 70.0), (0.0, 0.0), "{p:?}");
    }
    let w = corner_wall();
    let start = Vec2 { x: 140.0, y: 140.0 };
    assert_eq!(walls::first_blocking(Some(&start), &path, &[&w]), None);
}

#[test]
fn a_straight_clear_drag_still_sends_only_the_destination() {
    let mut m = player_model();
    set_walls(&mut m, vec![corner_wall()]);
    drag_to(&mut m, (105.0, 105.0), (105.0, 175.0));
    assert_eq!(route_lines(&m), 0);
    assert!(!red_ring(&m));
    let bytes = m.pointer_up(105.0, 175.0, 0.0).unwrap();
    assert_eq!(sent_path(&bytes), vec![Vec2 { x: 105.0, y: 175.0 }]);
}

#[test]
fn a_sealed_room_still_sends_the_destination_and_shows_red() {
    let mut m = player_model();
    set_walls(&mut m, sealed_cell());
    drag_to(&mut m, (105.0, 105.0), (385.0, 385.0));
    assert!(red_ring(&m));
    assert_eq!(route_lines(&m), 0);
    let bytes = m.pointer_up(385.0, 385.0, 0.0).expect("still sent");
    assert_eq!(sent_path(&bytes), vec![Vec2 { x: 385.0, y: 385.0 }]);
    // The token waits for the server like any other move.
    assert!(m.has_pending("mine"));
}

#[test]
fn the_gm_drag_is_never_routed() {
    let mut m = model_as(
        "g",
        Role::Gm,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &[])],
    );
    set_walls(&mut m, vec![corner_wall()]);
    drag_to(&mut m, (105.0, 105.0), (315.0, 105.0));
    assert_eq!(route_lines(&m), 0);
    assert!(!red_ring(&m));
    let bytes = m.pointer_up(315.0, 105.0, 0.0).unwrap();
    assert_eq!(sent_path(&bytes), vec![Vec2 { x: 315.0, y: 105.0 }]);

    // Nor is a GM's drop into a sealed room shown as refused.
    let mut m = model_as(
        "g",
        Role::Gm,
        vec![token("t", 105.0, 105.0, CreatureSize::Medium, &[])],
    );
    set_walls(&mut m, sealed_cell());
    drag_to(&mut m, (105.0, 105.0), (385.0, 385.0));
    assert!(!red_ring(&m));
}

#[test]
fn an_open_door_routes_through() {
    let start = Vec2 { x: 105.0, y: 105.0 };
    let dest = Vec2 { x: 455.0, y: 455.0 };

    // Closed: the room is sealed, so the drop shows red and sends [dest].
    let mut m = player_model();
    set_walls(&mut m, room_with_door(false));
    drag_to(&mut m, (105.0, 105.0), (455.0, 455.0));
    assert!(red_ring(&m));
    // The GM opens the door mid-drag: the plan is made again at once.
    set_walls(&mut m, room_with_door(true));
    assert!(!red_ring(&m));
    assert!(route_lines(&m) >= 2);
    let bytes = m.pointer_up(455.0, 455.0, 0.0).unwrap();
    let path = sent_path(&bytes);
    assert!(path.len() > 1, "{path:?}");
    assert_eq!(path.last(), Some(&dest));
    let open = room_with_door(true);
    let refs: Vec<&Wall> = open.iter().collect();
    assert_eq!(walls::first_blocking(Some(&start), &path, &refs), None);
    // The same path would be refused with the door closed: it goes through it.
    let closed = room_with_door(false);
    let refs: Vec<&Wall> = closed.iter().collect();
    assert!(walls::first_blocking(Some(&start), &path, &refs).is_some());
}

/// A comb of `teeth` walls one cell apart inside a closed box, alternately
/// open at the bottom and at the top, so any route from the first gap to the
/// last turns twice at every tooth.
fn comb(teeth: u16) -> Vec<Wall> {
    let right = 70.0 * f32::from(teeth + 1);
    let mut out = vec![
        wall("top", WallKind::Wall, (0.0, 0.0), (right, 0.0)),
        wall("bottom", WallKind::Wall, (0.0, 350.0), (right, 350.0)),
        wall("left", WallKind::Wall, (0.0, 0.0), (0.0, 350.0)),
        wall("right", WallKind::Wall, (right, 0.0), (right, 350.0)),
    ];
    for k in 1..=teeth {
        let x = 70.0 * f32::from(k);
        let (y0, y1) = if k % 2 == 1 {
            (0.0, 280.0)
        } else {
            (70.0, 350.0)
        };
        out.push(wall(
            &format!("tooth-{k}"),
            WallKind::Wall,
            (x, y0),
            (x, y1),
        ));
    }
    out
}

#[test]
fn routes_stay_within_256_points() {
    let start = Vec2 { x: 35.0, y: 35.0 };
    let plan = |teeth: u16| -> Vec<Vec2> {
        let mut m = model_as(
            "p",
            Role::Player,
            vec![token("mine", 35.0, 35.0, CreatureSize::Medium, &["p"])],
        );
        set_walls(&mut m, comb(teeth));
        // Wide enough to reach the far end of the comb on screen.
        m.camera.zoom = 0.05;
        let x = 70.0 * f64::from(teeth) + 35.0;
        drag_to(&mut m, (35.0 * 0.05, 35.0 * 0.05), (x * 0.05, 35.0 * 0.05));
        let red = red_ring(&m);
        let bytes = m.pointer_up(x * 0.05, 35.0 * 0.05, 0.0).unwrap();
        let path = sent_path(&bytes);
        assert_eq!(red, path.len() == 1, "{teeth} teeth");
        path
    };
    // Ten teeth: about twenty turns, well within the limit.
    let short = plan(10);
    assert!(short.len() > 10 && short.len() <= walls::MAX_ROUTE_POINTS);
    let walls10 = comb(10);
    let refs: Vec<&Wall> = walls10.iter().collect();
    assert_eq!(walls::first_blocking(Some(&start), &short, &refs), None);
    // 140 teeth need about 280 points: more than the server takes, so no
    // route is sent and the drop shows red.
    let long = plan(140);
    assert_eq!(
        long,
        vec![Vec2 {
            x: 70.0 * 140.0 + 35.0,
            y: 35.0
        }]
    );
}

#[test]
fn no_route_on_hex_or_gridless() {
    for kind in [Some(GridKind::HexRows), Some(GridKind::HexColumns), None] {
        let mut s = snapshot(
            "p",
            Role::Player,
            vec![token("mine", 105.0, 105.0, CreatureSize::Medium, &["p"])],
        );
        match kind {
            Some(k) => s.scenes[0].grid.as_mut().unwrap().kind = k as i32,
            None => s.scenes[0].grid = None,
        }
        s.scenes[0].walls = vec![corner_wall()];
        let mut m = Model::new(1);
        m.apply_snapshot(s);
        m.camera = Camera {
            origin: Pt::new(0.0, 0.0),
            zoom: 1.0,
            width: 800.0,
            height: 600.0,
        };
        drag_to(&mut m, (105.0, 105.0), (315.0, 105.0));
        assert!(red_ring(&m), "{kind:?}");
        assert_eq!(route_lines(&m), 0, "{kind:?}");
        let bytes = m.pointer_up(315.0, 105.0, 0.0).unwrap();
        // No snapping off a square grid: the drop point itself is sent.
        assert_eq!(
            sent_path(&bytes),
            vec![Vec2 { x: 315.0, y: 105.0 }],
            "{kind:?}"
        );
    }
}

#[test]
fn walls_draw_between_grid_and_tokens() {
    let mut m = player_model();
    set_walls(
        &mut m,
        vec![corner_wall(), door("d", (350.0, 0.0), (420.0, 0.0), false)],
    );
    let list = m.draw_list();
    let lines = line_items(&list);
    assert_eq!(lines.len(), 2);
    let last_grid = list
        .items
        .iter()
        .rposition(|i| matches!(i, DrawItem::Rect { .. }))
        .expect("grid lines");
    let first_token = list
        .items
        .iter()
        .position(|i| matches!(i, DrawItem::Disc { image: None, r, .. } if *r > DOOR_MARK_PX))
        .expect("a token");
    for (n, _, _) in &lines {
        assert!(last_grid < *n && *n < first_token, "line at {n}");
    }
    // In screen space, through the camera.
    assert_eq!(lines[0].1, [210.0, 0.0, 210.0, 280.0]);
    m.camera.zoom = 2.0;
    assert_eq!(line_items(&m.draw_list())[0].1, [420.0, 0.0, 420.0, 560.0]);
}

#[test]
fn doors_draw_at_full_strength_for_players() {
    let walls = vec![
        wall("plain", WallKind::Wall, (0.0, 0.0), (70.0, 0.0)),
        door("shut", (140.0, 0.0), (210.0, 0.0), false),
        door("ajar", (280.0, 0.0), (350.0, 0.0), true),
        wall("pane", WallKind::Window, (420.0, 0.0), (490.0, 0.0)),
    ];
    let alphas = |m: &Model| -> Vec<f32> {
        line_items(&m.draw_list())
            .iter()
            .map(|(_, _, c)| c[3])
            .collect()
    };
    let mut p = player_model();
    set_walls(&mut p, walls.clone());
    assert_eq!(alphas(&p), vec![0.5, 1.0, 1.0, 0.5]);
    let mut g = model_as("g", Role::Gm, vec![]);
    set_walls(&mut g, walls);
    assert_eq!(alphas(&g), vec![1.0, 1.0, 1.0, 1.0]);

    // Each door has a mark at its midpoint: filled while closed, a ring while
    // open, so the two read apart by shape as well as colour.
    let list = p.draw_list();
    assert!(list.items.iter().any(|i| matches!(i,
        DrawItem::Disc { cx, cy, r, .. } if (*cx, *cy, *r) == (175.0, 0.0, DOOR_MARK_PX))));
    assert!(list.items.iter().any(|i| matches!(i,
        DrawItem::Ring { cx, cy, r, .. } if (*cx, *cy, *r) == (315.0, 0.0, DOOR_MARK_PX))));
    let colours: Vec<[f32; 4]> = line_items(&list).iter().map(|(_, _, c)| *c).collect();
    assert_ne!(colours[1], colours[2]);
}

#[test]
fn walls_on_another_level_neither_draw_nor_route() {
    let mut m = player_model();
    let mut w = corner_wall();
    w.level_id = "L2".into();
    set_walls(&mut m, vec![w]);
    assert!(line_items(&m.draw_list()).is_empty());
    drag_to(&mut m, (105.0, 105.0), (315.0, 105.0));
    assert!(!red_ring(&m));
    let bytes = m.pointer_up(315.0, 105.0, 0.0).unwrap();
    assert_eq!(sent_path(&bytes).len(), 1);
    // A wall naming the drawn level counts like one with no level.
    let mut w = corner_wall();
    w.level_id = "L1".into();
    let mut m = player_model();
    set_walls(&mut m, vec![w]);
    assert_eq!(line_items(&m.draw_list()).len(), 1);
}

#[test]
fn a_chained_keyboard_step_sends_from_and_dest() {
    let mut m = player_model();
    select_at(&mut m, 105.0, 105.0);
    // Nothing in flight: the step sends only its destination.
    let a = m.nudge_selected(1, 0, 0.0).unwrap();
    assert_eq!(sent_path(&a), vec![Vec2 { x: 175.0, y: 105.0 }]);
    // Chained on the unanswered step: from where the token is drawn.
    let b = m.nudge_selected(0, 1, 1.0).unwrap();
    assert_eq!(
        sent_path(&b),
        vec![Vec2 { x: 175.0, y: 105.0 }, Vec2 { x: 175.0, y: 175.0 }]
    );
    let c = m.nudge_selected(1, 0, 2.0).unwrap();
    assert_eq!(
        sent_path(&c),
        vec![Vec2 { x: 175.0, y: 175.0 }, Vec2 { x: 245.0, y: 175.0 }]
    );
    // Once every step is answered the next one is a fresh, one-point step.
    let (c_id, _) = decode_move(&c);
    m.apply_event(moved_for("mine", 245.0, 175.0, &c_id));
    assert!(!m.has_pending("mine"));
    let d = m.nudge_selected(0, 1, 3.0).unwrap();
    assert_eq!(sent_path(&d), vec![Vec2 { x: 245.0, y: 245.0 }]);
}

#[test]
fn nan_and_huge_walls_do_not_panic() {
    let weird = vec![
        wall("nan", WallKind::Wall, (f32::NAN, 0.0), (210.0, 280.0)),
        wall("inf", WallKind::Wall, (210.0, 0.0), (f32::INFINITY, 280.0)),
        wall(
            "neg-inf",
            WallKind::Door,
            (f32::NEG_INFINITY, 0.0),
            (0.0, 0.0),
        ),
        wall("huge", WallKind::Wall, (-1.0e30, 105.0), (1.0e30, 105.0)),
        wall("far", WallKind::Wall, (2.0e6, 0.0), (2.0e6, 1.0)),
        wall("point", WallKind::Wall, (245.0, 245.0), (245.0, 245.0)),
        Wall {
            kind: 99,
            open: true,
            ..wall("kind-99", WallKind::Wall, (0.0, 0.0), (1.0, 1.0))
        },
        Wall {
            a: None,
            ..wall("no-end", WallKind::Wall, (0.0, 0.0), (1.0, 1.0))
        },
        Wall {
            kind: -5,
            ..wall(
                "negative-kind",
                WallKind::Wall,
                (700.0, 0.0),
                (700.0, 1.0e6),
            )
        },
    ];
    for role in [Role::Player, Role::Gm, Role::Spectator] {
        let mut m = model_as(
            "p",
            role,
            vec![token("mine", 105.0, 105.0, CreatureSize::Large, &["p"])],
        );
        set_walls(&mut m, weird.clone());
        for zoom in [MIN_ZOOM, 1.0, MAX_ZOOM] {
            m.camera.zoom = zoom;
            for (_, ends, colour) in line_items(&m.draw_list()) {
                assert!(ends.iter().chain(&colour).all(|v| v.is_finite()));
            }
        }
        m.camera.zoom = 1.0;
        // Only the walls with an integer form are drawn.
        assert_eq!(line_items(&m.draw_list()).len(), 3, "{role:?}");
        m.pointer_down(105.0, 105.0, 0);
        for (x, y) in [
            (500.0, 900.0),
            (f64::NAN, 1.0),
            (1.0e12, -1.0e12),
            (420.0, 420.0),
        ] {
            m.pointer_move(x, y);
            m.draw_list();
        }
        m.pointer_up(420.0, 420.0, 0.0);
        m.nudge_selected(1, 1, 1.0);
        m.draw_list();
    }
    // The route search never panics on hostile input either.
    let refs: Vec<&Wall> = weird.iter().collect();
    let lattice = walls::Lattice {
        cell: 70.0,
        offset: Pt::new(0.0, 0.0),
        centred: true,
    };
    for (start, dest) in [
        ((f32::NAN, 0.0), Pt::new(35.0, 35.0)),
        ((35.0, 35.0), Pt::new(f64::INFINITY, 35.0)),
        ((35.0, 35.0), Pt::new(1.0e7 + 35.0, 35.0)),
        ((35.0, 35.0), Pt::new(36.0, 35.0)),
    ] {
        let s = Vec2 {
            x: start.0,
            y: start.1,
        };
        assert_eq!(walls::route(&lattice, &s, dest, &refs, None), None);
    }
}
