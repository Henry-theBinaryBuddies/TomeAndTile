use std::collections::HashMap;

use tt_contracts::v1::{DamageApplied, RollResult};

use super::*;

// ------------------------------------------------------------------ builders

const CELL: f64 = 70.0;
const NOW: f64 = 10_000.0;

fn at(x: f64, y: f64) -> Placement {
    Placement {
        center: Pt::new(x, y),
        radius: CELL * 0.5,
    }
}

/// Source "src" at (105, 105); "near" one cell east (melee), "far" five cells
/// east (ranged), "other" five cells south.
fn board() -> HashMap<String, Placement> {
    [
        ("src", at(105.0, 105.0)),
        ("near", at(175.0, 105.0)),
        ("far", at(455.0, 105.0)),
        ("other", at(105.0, 455.0)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

fn outcome(target: &str, hit: HitOutcome, damage: Option<DamageType>) -> TargetOutcome {
    TargetOutcome {
        token_id: target.into(),
        outcome: hit as i32,
        damage: damage
            .map(|t| DamageApplied {
                r#type: t as i32,
                rolled: 7,
                applied: 7,
            })
            .into_iter()
            .collect(),
        damage_rolls: vec![RollResult {
            total: 7,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn resolution(id: &str, source: &str, outcomes: Vec<TargetOutcome>) -> Resolution {
    Resolution {
        resolution_id: id.into(),
        source_token_id: source.into(),
        ability_id: "fire_bolt".into(),
        ability_name: "Fire Bolt".into(),
        state: ResolutionState::Done as i32,
        outcomes,
        warnings: vec![],
    }
}

fn plan_on(board: &HashMap<String, Placement>, res: &Resolution) -> Vec<Instance> {
    plan_with(board, res, None)
}

fn plan_with(
    board: &HashMap<String, Placement>,
    res: &Resolution,
    sheet: Option<i32>,
) -> Vec<Instance> {
    let place = |id: &str| board.get(id).copied();
    let sheet_type = |_: u32| sheet;
    plan(
        res,
        &PlanInput {
            place: &place,
            sheet_type: &sheet_type,
            cell: CELL,
            now_ms: NOW,
            seq: 9,
        },
    )
}

fn feed(fx: &mut Effects, board: &HashMap<String, Placement>, res: &Resolution, now: f64) {
    let place = |id: &str| board.get(id).copied();
    let sheet_type = |_: u32| None;
    fx.on_resolution(
        res,
        true,
        &PlanInput {
            place: &place,
            sheet_type: &sheet_type,
            cell: CELL,
            now_ms: now,
            seq: 9,
        },
    );
}

fn kinds(instances: &[Instance]) -> Vec<Kind> {
    instances.iter().map(|i| i.kind).collect()
}

/// Largest radius and opacity among the round glows an instance draws at the
/// "far" token over its whole life (the impact, not the bolt).
fn peak_glow(inst: &Instance) -> (f64, f32) {
    let mut best = (0.0f64, 0.0f32);
    let mut t = inst.start_ms;
    while t < inst.end_ms() {
        for q in inst.quads_at(t) {
            if q.shape == GlowShape::Glow && q.center == Pt::new(455.0, 105.0) {
                best.0 = best.0.max(q.half_len);
                best.1 = best.1.max(q.color[3]);
            }
        }
        t += 10.0;
    }
    best
}

// ------------------------------------------------------------------ mapping

#[test]
fn ranged_hit_is_a_projectile_from_source_to_target() {
    let res = resolution(
        "r",
        "src",
        vec![outcome("far", HitOutcome::Hit, Some(DamageType::Fire))],
    );
    let out = plan_on(&board(), &res);
    assert_eq!(
        kinds(&out),
        vec![Kind::Projectile {
            from: Pt::new(105.0, 105.0),
            to: Pt::new(455.0, 105.0),
            impact: Impact::Hit
        }]
    );
    assert_eq!(out[0].start_ms, NOW);
    assert_eq!(out[0].color, damage_color(DamageType::Fire as i32));
    assert!((500.0..=1200.0).contains(&out[0].duration_ms));
}

#[test]
fn bolt_travels_then_bursts_on_a_hit() {
    let res = resolution("r", "src", vec![outcome("far", HitOutcome::Hit, None)]);
    let inst = &plan_on(&board(), &res)[0];
    // Early: a streak near the source.
    let early = inst.quads_at(NOW + 20.0);
    let streak = early.iter().find(|q| q.shape == GlowShape::Streak).unwrap();
    assert!(streak.center.x < 200.0);
    assert!(streak.angle.abs() < 1e-9, "points east");
    // Late: no streak, a burst at the target.
    let late = inst.quads_at(inst.end_ms() - 200.0);
    assert!(late.iter().all(|q| q.shape != GlowShape::Streak));
    assert!(late
        .iter()
        .any(|q| q.shape == GlowShape::Glow && q.center == Pt::new(455.0, 105.0)));
    // Nothing before it starts or after it ends.
    assert!(inst.quads_at(NOW - 1.0).is_empty());
    assert!(inst.quads_at(inst.end_ms()).is_empty());
}

#[test]
fn a_miss_flies_aside_and_past_with_no_burst() {
    let res = resolution("r", "src", vec![outcome("far", HitOutcome::Miss, None)]);
    let inst = &plan_on(&board(), &res)[0];
    assert!(matches!(
        inst.kind,
        Kind::Projectile {
            impact: Impact::Miss,
            ..
        }
    ));
    let mut t = inst.start_ms;
    let mut furthest = 0.0f64;
    while t < inst.end_ms() {
        let q = inst.quads_at(t);
        // Only the bolt: a streak and its head glow, never a burst.
        assert!(q.len() <= 2, "{q:?}");
        for x in &q {
            assert!(x.center != Pt::new(455.0, 105.0));
            furthest = furthest.max(x.center.x);
        }
        t += 10.0;
    }
    assert!(furthest > 455.0, "flies past the target");
    // It fades out by the end.
    let last = inst.quads_at(inst.end_ms() - 5.0);
    assert!(last.iter().all(|q| q.color[3] < 0.1));
}

#[test]
fn a_save_is_a_smaller_dimmer_burst_and_a_crit_a_bigger_one_with_a_ring() {
    let b = board();
    let hit = &plan_on(
        &b,
        &resolution("a", "src", vec![outcome("far", HitOutcome::Hit, None)]),
    )[0];
    let saved = &plan_on(
        &b,
        &resolution(
            "b",
            "src",
            vec![outcome("far", HitOutcome::SaveSucceeded, None)],
        ),
    )[0];
    let crit = &plan_on(
        &b,
        &resolution(
            "c",
            "src",
            vec![outcome("far", HitOutcome::CriticalHit, None)],
        ),
    )[0];
    let (hit_r, hit_a) = peak_glow(hit);
    let (save_r, save_a) = peak_glow(saved);
    let (crit_r, _) = peak_glow(crit);
    assert!(save_r < hit_r && save_a < hit_a);
    assert!(crit_r > hit_r);
    let ring = |i: &Instance| {
        let mut t = i.start_ms;
        let mut seen = false;
        while t < i.end_ms() {
            seen |= i.quads_at(t).iter().any(|q| q.shape == GlowShape::Ring);
            t += 10.0;
        }
        seen
    };
    assert!(ring(crit));
    assert!(!ring(hit) && !ring(saved));
    assert!(crit.duration_ms > hit.duration_ms);
}

#[test]
fn a_failed_save_bursts_like_a_hit() {
    let b = board();
    let failed = &plan_on(
        &b,
        &resolution(
            "a",
            "src",
            vec![outcome("far", HitOutcome::SaveFailed, None)],
        ),
    )[0];
    assert!(matches!(
        failed.kind,
        Kind::Projectile {
            impact: Impact::Hit,
            ..
        }
    ));
}

#[test]
fn adjacent_targets_get_a_slash_not_a_projectile() {
    let res = resolution(
        "r",
        "src",
        vec![outcome("near", HitOutcome::Hit, Some(DamageType::Slashing))],
    );
    let out = plan_on(&board(), &res);
    let Kind::Melee { at, angle, impact } = out[0].kind else {
        panic!("not melee: {:?}", out[0].kind);
    };
    assert_eq!((at, impact), (Pt::new(175.0, 105.0), Impact::Hit));
    assert!(angle.abs() < 1e-9);
    assert!(out[0]
        .quads_at(NOW + 100.0)
        .iter()
        .any(|q| q.shape == GlowShape::Arc));
}

#[test]
fn melee_reach_is_about_one_and_a_half_cells() {
    let mut b = board();
    b.insert("diag".into(), at(175.0, 175.0)); // diagonal neighbour: 1.41 cells
    b.insert("two".into(), at(245.0, 105.0)); // two cells away
    let out = plan_on(
        &b,
        &resolution(
            "r",
            "src",
            vec![
                outcome("diag", HitOutcome::Hit, None),
                outcome("two", HitOutcome::Hit, None),
            ],
        ),
    );
    assert!(matches!(out[0].kind, Kind::Melee { .. }));
    assert!(matches!(out[1].kind, Kind::Projectile { .. }));
    // A large source reaches further: its edge is what counts.
    b.insert(
        "big".into(),
        Placement {
            center: Pt::new(105.0, 105.0),
            radius: CELL,
        },
    );
    let out = plan_on(
        &b,
        &resolution("s", "big", vec![outcome("two", HitOutcome::Hit, None)]),
    );
    assert!(matches!(out[0].kind, Kind::Melee { .. }));
}

#[test]
fn self_targeted_and_sourceless_effects_are_an_aura_on_the_target() {
    let b = board();
    let own = plan_on(
        &b,
        &resolution(
            "a",
            "src",
            vec![outcome("src", HitOutcome::Automatic, None)],
        ),
    );
    assert_eq!(
        kinds(&own),
        vec![Kind::Aura {
            at: Pt::new(105.0, 105.0)
        }]
    );
    let none = plan_on(
        &b,
        &resolution("b", "", vec![outcome("far", HitOutcome::Automatic, None)]),
    );
    assert_eq!(
        kinds(&none),
        vec![Kind::Aura {
            at: Pt::new(455.0, 105.0)
        }]
    );
    // A rising ring is part of it.
    assert!(own[0]
        .quads_at(NOW + 300.0)
        .iter()
        .any(|q| q.shape == GlowShape::Ring));
}

#[test]
fn healing_gives_green_and_gold_sparkles() {
    let mut o = outcome("far", HitOutcome::Automatic, None);
    o.damage_rolls.clear();
    o.healing = 9;
    let out = plan_on(&board(), &resolution("r", "src", vec![o]));
    assert_eq!(
        kinds(&out),
        vec![Kind::Heal {
            at: Pt::new(455.0, 105.0)
        }]
    );
    let q = out[0].quads_at(NOW + 400.0);
    let colours: Vec<Color> = q
        .iter()
        .map(|x| [x.color[0], x.color[1], x.color[2], 1.0])
        .collect();
    assert!(colours.contains(&HEAL_GREEN) && colours.contains(&HEAL_GOLD));
    // They rise: sparkles end up above the token centre.
    assert!(q.iter().any(|x| x.center.y < 105.0));
}

#[test]
fn dropped_to_zero_adds_a_dark_pulse_when_the_hit_lands() {
    let mut o = outcome("far", HitOutcome::Hit, Some(DamageType::Necrotic));
    o.dropped_to_zero = true;
    let out = plan_on(&board(), &resolution("r", "src", vec![o]));
    assert_eq!(out.len(), 2);
    let drop = &out[1];
    assert_eq!(
        drop.kind,
        Kind::Drop {
            at: Pt::new(455.0, 105.0)
        }
    );
    let travel = out[0].duration_ms - IMPACT_MS;
    assert_eq!(drop.start_ms, NOW + travel);
    let q = drop.quads_at(drop.start_ms + drop.duration_ms / 2.0);
    assert!(q.iter().all(|x| !x.additive), "dark: drawn over, not added");
    assert!(q[0].color[0] < 0.2 && q[0].color[3] > 0.5);
}

#[test]
fn colours_follow_the_damage_type() {
    let pairs = [
        (DamageType::Fire, [1.0, 0.52, 0.12]),
        (DamageType::Cold, [0.62, 0.86, 1.0]),
        (DamageType::Radiant, [1.0, 0.93, 0.62]),
        (DamageType::Necrotic, [0.6, 0.22, 0.85]),
    ];
    for (t, rgb) in pairs {
        let c = damage_color(t as i32);
        assert_eq!([c[0], c[1], c[2]], rgb, "{t:?}");
    }
    // All three physical types share one colour; every type differs from unknown.
    let phys = damage_color(DamageType::Slashing as i32);
    assert_eq!(phys, damage_color(DamageType::Piercing as i32));
    assert_eq!(phys, damage_color(DamageType::Bludgeoning as i32));
    for t in 1..=13 {
        assert_ne!(damage_color(t), UNKNOWN_COLOR, "type {t}");
    }
    assert_eq!(damage_color(0), UNKNOWN_COLOR);
    assert_eq!(damage_color(999), UNKNOWN_COLOR);
}

#[test]
fn colour_falls_back_to_the_sheet_then_to_soft_white() {
    let b = board();
    // A player's copy: no applied damage, only rolls.
    let res = resolution("r", "src", vec![outcome("far", HitOutcome::Hit, None)]);
    assert_eq!(plan_on(&b, &res)[0].color, UNKNOWN_COLOR);
    let from_sheet = plan_with(&b, &res, Some(DamageType::Cold as i32));
    assert_eq!(from_sheet[0].color, damage_color(DamageType::Cold as i32));
    // Applied damage wins over the sheet.
    let res = resolution(
        "s",
        "src",
        vec![outcome("far", HitOutcome::Hit, Some(DamageType::Acid))],
    );
    let both = plan_with(&b, &res, Some(DamageType::Cold as i32));
    assert_eq!(both[0].color, damage_color(DamageType::Acid as i32));
}

#[test]
fn unknown_targets_are_skipped_and_an_unknown_source_sends_no_bolt() {
    let b = board();
    let out = plan_on(
        &b,
        &resolution(
            "r",
            "src",
            vec![
                outcome("ghost", HitOutcome::Hit, None),
                outcome("far", HitOutcome::Hit, None),
            ],
        ),
    );
    assert_eq!(out.len(), 1);
    // The skipped target takes no stagger slot.
    assert_eq!(out[0].start_ms, NOW);
    // A source the viewer does not have (hidden from them): the effect plays
    // on the target only, and nothing is placed anywhere but the target.
    let out = plan_on(
        &b,
        &resolution("s", "lurker", vec![outcome("far", HitOutcome::Hit, None)]),
    );
    assert_eq!(
        kinds(&out),
        vec![Kind::Aura {
            at: Pt::new(455.0, 105.0)
        }]
    );
    let mut t = out[0].start_ms;
    while t < out[0].end_ms() {
        for q in out[0].quads_at(t) {
            let (dx, dy) = (q.center.x - 455.0, q.center.y - 105.0);
            assert!((dx * dx + dy * dy).sqrt() < CELL * 1.5, "{q:?}");
        }
        t += 10.0;
    }
}

#[test]
fn area_targets_are_staggered_slightly() {
    let res = resolution(
        "r",
        "src",
        vec![
            outcome("far", HitOutcome::SaveFailed, None),
            outcome("other", HitOutcome::SaveSucceeded, None),
            outcome("near", HitOutcome::SaveFailed, None),
        ],
    );
    let starts: Vec<f64> = plan_on(&board(), &res).iter().map(|i| i.start_ms).collect();
    assert_eq!(starts, vec![NOW, NOW + STAGGER_MS, NOW + 2.0 * STAGGER_MS]);
    // And the spread is capped however many targets there are.
    let many: Vec<TargetOutcome> = (0..20)
        .map(|_| outcome("far", HitOutcome::Hit, None))
        .collect();
    let last = plan_on(&board(), &resolution("m", "src", many))
        .last()
        .unwrap()
        .start_ms;
    assert!(last - NOW <= MAX_STAGGER_MS);
}

#[test]
fn every_effect_is_short() {
    let mut o = outcome("far", HitOutcome::CriticalHit, None);
    o.healing = 3;
    o.dropped_to_zero = true;
    let res = resolution("r", "src", vec![o, outcome("near", HitOutcome::Hit, None)]);
    for i in plan_on(&board(), &res) {
        assert!((250.0..=1420.0).contains(&i.duration_ms), "{i:?}");
    }
}

// ----------------------------------------------------------------- Effects

#[test]
fn only_finished_resolutions_play_and_each_only_once() {
    let b = board();
    let mut fx = Effects::default();
    let mut res = resolution("r", "src", vec![outcome("far", HitOutcome::Hit, None)]);
    res.state = ResolutionState::AttackOrSave as i32;
    feed(&mut fx, &b, &res, NOW);
    assert!(!fx.is_active());
    res.state = ResolutionState::Done as i32;
    feed(&mut fx, &b, &res, NOW);
    assert_eq!(fx.instances().len(), 1);
    // The same resolution again (a repeated update) does not play twice.
    feed(&mut fx, &b, &res, NOW + 100.0);
    assert_eq!(fx.instances().len(), 1);
    // Cancelled never plays.
    let mut c = resolution("c", "src", vec![outcome("far", HitOutcome::Hit, None)]);
    c.state = ResolutionState::Cancelled as i32;
    feed(&mut fx, &b, &c, NOW);
    assert_eq!(fx.instances().len(), 1);
}

#[test]
fn active_until_the_last_effect_ends_then_pruned() {
    let b = board();
    let mut fx = Effects::default();
    let res = resolution("r", "src", vec![outcome("far", HitOutcome::Hit, None)]);
    feed(&mut fx, &b, &res, NOW);
    let end = fx.instances()[0].end_ms();
    fx.prune(end - 1.0);
    assert!(fx.is_active());
    assert!(!fx.quads_at(end - 1.0).is_empty());
    fx.prune(end);
    assert!(!fx.is_active());
    assert!(fx.quads_at(end).is_empty());
}

#[test]
fn concurrent_instances_are_capped() {
    let b = board();
    let mut fx = Effects::default();
    for n in 0..50 {
        let res = resolution(
            &format!("r{n}"),
            "src",
            vec![
                outcome("far", HitOutcome::Hit, None),
                outcome("near", HitOutcome::Hit, None),
            ],
        );
        feed(&mut fx, &b, &res, NOW);
    }
    assert_eq!(fx.instances().len(), MAX_INSTANCES);
}

#[test]
fn held_effects_do_not_draw_or_expire_and_start_late_on_release() {
    let b = board();
    let res = resolution("r", "src", vec![outcome("far", HitOutcome::Hit, None)]);
    let mut fx = Effects::default();
    fx.set_held(true, NOW);
    feed(&mut fx, &b, &res, NOW);
    let planned = fx.instances()[0].start_ms;
    assert!(fx.is_active());
    assert!(fx.quads_at(planned + 100.0).is_empty());
    // A long hold: pruning leaves it alone.
    fx.prune(NOW + 60_000.0);
    assert_eq!(fx.instances().len(), 1);
    fx.set_held(false, NOW + 3000.0);
    assert_eq!(fx.instances()[0].start_ms, planned + 3000.0);
    assert!(fx.instances()[0].held_from.is_none());
    assert!(!fx.quads_at(NOW + 3000.0 + 100.0).is_empty());
    // Ones well under way are not stopped by a hold.
    let later = NOW + 3000.0 + HOLD_GRACE_MS + 50.0;
    fx.set_held(true, later);
    assert!(fx.instances()[0].held_from.is_none());
    assert!(!fx.quads_at(later).is_empty());
}

#[test]
fn a_hold_just_after_the_event_catches_its_effects() {
    // The real order: the event plans its effects, then the host raises the
    // hold a few ms later when its dice start.
    let b = board();
    let res = resolution(
        "r",
        "src",
        vec![
            outcome("near", HitOutcome::Hit, None),
            outcome("other", HitOutcome::Hit, None),
        ],
    );
    let mut fx = Effects::default();
    feed(&mut fx, &b, &res, NOW);
    let planned: Vec<f64> = fx.instances().iter().map(|i| i.start_ms).collect();
    assert!(planned.iter().any(|&s| s > NOW), "staggered or follow-up");
    fx.set_held(true, NOW + 5.0);
    assert!(fx.instances().iter().all(|i| i.held_from.is_some()));
    assert!(fx.quads_at(NOW + 5.0).is_empty());
    assert!(fx.quads_at(NOW + 200.0).is_empty());
    fx.prune(NOW + 60_000.0);
    assert_eq!(fx.instances().len(), planned.len());
    let release = NOW + 3000.0;
    fx.set_held(false, release);
    let started: Vec<f64> = fx.instances().iter().map(|i| i.start_ms).collect();
    // The first starts at the release; the rest keep their spacing.
    for (s, p) in started.iter().zip(&planned) {
        assert_eq!(*s, p + (release - NOW));
    }
    assert_eq!(started.iter().cloned().fold(f64::MAX, f64::min), release);
    assert!(!fx.quads_at(release + 50.0).is_empty());
}

#[test]
fn a_hold_leaves_an_event_well_under_way_alone_follow_ups_included() {
    let b = board();
    let mut o = outcome("far", HitOutcome::Hit, None);
    o.dropped_to_zero = true;
    let res = resolution("r", "src", vec![o]);
    let mut fx = Effects::default();
    feed(&mut fx, &b, &res, NOW);
    let planned: Vec<f64> = fx.instances().iter().map(|i| i.start_ms).collect();
    let later = NOW + HOLD_GRACE_MS + 50.0;
    assert!(
        planned.iter().any(|&s| s > later),
        "a follow-up not yet begun"
    );
    fx.set_held(true, later);
    assert!(fx.instances().iter().all(|i| i.held_from.is_none()));
    assert!(!fx.quads_at(later).is_empty());
    fx.set_held(false, NOW + 5000.0);
    let after: Vec<f64> = fx.instances().iter().map(|i| i.start_ms).collect();
    assert_eq!(after, planned);
}

#[test]
fn held_effects_count_against_the_cap_and_an_undo_drops_them() {
    let b = board();
    let mut fx = Effects::default();
    fx.set_held(true, NOW);
    for n in 0..50 {
        let res = resolution(
            &format!("r{n}"),
            "src",
            vec![outcome("far", HitOutcome::Hit, None)],
        );
        feed(&mut fx, &b, &res, NOW);
    }
    assert_eq!(fx.instances().len(), MAX_INSTANCES);
    fx.on_undone(9, NOW + 10_000.0);
    assert!(fx.instances().is_empty());
}

#[test]
fn disabled_plays_nothing_and_stops_what_plays() {
    let b = board();
    let mut fx = Effects::default();
    assert!(fx.enabled());
    feed(
        &mut fx,
        &b,
        &resolution("a", "src", vec![outcome("far", HitOutcome::Hit, None)]),
        NOW,
    );
    fx.set_enabled(false);
    assert!(!fx.is_active());
    feed(
        &mut fx,
        &b,
        &resolution("b", "src", vec![outcome("far", HitOutcome::Hit, None)]),
        NOW,
    );
    assert!(!fx.is_active());
    // Turning it back on does not replay what was missed.
    fx.set_enabled(true);
    feed(
        &mut fx,
        &b,
        &resolution("b", "src", vec![outcome("far", HitOutcome::Hit, None)]),
        NOW,
    );
    assert!(!fx.is_active());
}

#[test]
fn undo_cancels_effects_not_yet_started_and_lets_running_ones_finish() {
    let b = board();
    let mut fx = Effects::default();
    let mut o = outcome("far", HitOutcome::Hit, None);
    o.dropped_to_zero = true; // the pulse starts later, when the bolt lands
    feed(&mut fx, &b, &resolution("r", "src", vec![o]), NOW);
    assert_eq!(fx.instances().len(), 2);
    fx.on_undone(8, NOW + 50.0); // another event: nothing changes
    assert_eq!(fx.instances().len(), 2);
    fx.on_undone(9, NOW + 50.0);
    assert_eq!(kinds(fx.instances()).len(), 1);
    assert!(matches!(fx.instances()[0].kind, Kind::Projectile { .. }));
}

#[test]
fn late_events_count_as_replays() {
    let mut fx = Effects::default();
    // Server clock 1 s behind ours, plus latency: the first event sets the base.
    assert!(fx.observe(50_000, 51_100.0));
    assert!(fx.observe(52_000, 53_050.0));
    // An event from long ago arriving now (a resume's replay) is not live.
    assert!(!fx.observe(40_000, 53_100.0));
    // A little late is still live.
    assert!(fx.observe(52_500, 55_000.0));
    // Events without a time are taken as live.
    assert!(fx.observe(0, 60_000.0));
}

#[test]
fn the_replay_base_rises_slowly_and_resets() {
    let mut fx = Effects::default();
    // Base lag 1 s.
    assert!(fx.observe(50_000, 51_000.0));
    // The lag jumps by 10 s (a clock step): first a replay...
    assert!(!fx.observe(60_000, 71_000.0));
    // ...but after several minutes of idle host time the base has caught up.
    assert!(fx.observe(600_000, 611_000.0));
    // A replay burst right after still counts as old.
    assert!(!fx.observe(550_000, 611_100.0));
    // A reset (new snapshot) takes the next event as the base at once.
    let mut fx = Effects::default();
    assert!(fx.observe(50_000, 51_000.0));
    fx.reset_lag();
    assert!(fx.observe(60_000, 71_000.0));
    assert!(!fx.observe(40_000, 71_100.0));
}

#[test]
fn a_quiet_spell_does_not_raise_the_base_before_a_resume_burst() {
    let mut fx = Effects::default();
    // Base lag 1 s, then five quiet minutes, then a resume delivers a missed
    // event that is 10 s old: it is history, not news.
    assert!(fx.observe(50_000, 51_000.0));
    assert!(!fx.observe(341_000, 351_000.0));
    // After ten quiet minutes, still so.
    let mut fx = Effects::default();
    assert!(fx.observe(50_000, 51_000.0));
    assert!(!fx.observe(641_000, 651_000.0));
    // The burst right behind it stays old too.
    assert!(!fx.observe(641_500, 651_100.0));
}

#[test]
fn repeated_high_lags_still_catch_up_after_a_clock_step() {
    let mut fx = Effects::default();
    assert!(fx.observe(50_000, 51_000.0));
    // The lag steps up by 10 s; an event every minute.
    let mut live = false;
    for i in 1..=12 {
        let now = 51_000.0 + f64::from(i) * 60_000.0;
        live = fx.observe(now as i64 - 11_000, now);
        if live {
            break;
        }
    }
    assert!(live, "the base never caught up");
}

#[test]
fn slash_and_impact_are_long_enough_to_read() {
    assert_eq!(SLASH_MS, 400.0);
    assert_eq!(IMPACT_MS, 650.0);
    assert_eq!(CRIT_IMPACT_MS, 900.0);
    let out = plan_on(
        &board(),
        &resolution(
            "r",
            "src",
            vec![outcome("near", HitOutcome::Hit, Some(DamageType::Slashing))],
        ),
    );
    assert_eq!(out[0].duration_ms, SLASH_MS + IMPACT_MS);
}

#[test]
fn physical_damage_is_a_strong_colour_not_near_white() {
    let c = damage_color(DamageType::Slashing as i32);
    assert_eq!(c, PHYSICAL_COLOR);
    assert!(c[2] < 0.5, "warm, with little blue");
    assert!(c[2] < c[0] - 0.4);
}

#[test]
fn a_replayed_resolution_is_remembered_but_not_played() {
    let b = board();
    let mut fx = Effects::default();
    let res = resolution("r", "src", vec![outcome("far", HitOutcome::Hit, None)]);
    let place = |id: &str| b.get(id).copied();
    let sheet_type = |_: u32| None;
    let input = PlanInput {
        place: &place,
        sheet_type: &sheet_type,
        cell: CELL,
        now_ms: NOW,
        seq: 9,
    };
    fx.on_resolution(&res, false, &input);
    assert!(!fx.is_active());
    fx.on_resolution(&res, true, &input);
    assert!(!fx.is_active());
}

#[test]
fn hostile_numbers_do_not_panic_or_leak_nan() {
    let mut b = board();
    b.insert(
        "nan".into(),
        Placement {
            center: Pt::new(1.0e7, -1.0e7),
            radius: 0.0,
        },
    );
    let res = resolution(
        "r",
        "src",
        vec![
            outcome("nan", HitOutcome::Hit, None),
            outcome("src", HitOutcome::Miss, None),
        ],
    );
    let place = |id: &str| b.get(id).copied();
    let sheet_type = |_: u32| None;
    for cell in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let out = plan(
            &res,
            &PlanInput {
                place: &place,
                sheet_type: &sheet_type,
                cell,
                now_ms: NOW,
                seq: 1,
            },
        );
        for i in &out {
            assert!(i.duration_ms.is_finite() && i.start_ms.is_finite());
            let mut t = i.start_ms;
            while t < i.end_ms() {
                for q in i.quads_at(t) {
                    assert!(q.center.is_finite() && q.half_len.is_finite(), "{q:?}");
                    assert!(q.color.iter().all(|c| c.is_finite()));
                }
                t += 25.0;
            }
        }
    }
}

#[test]
fn the_impact_burst_is_bigger_than_the_old_one() {
    let res = resolution(
        "r",
        "src",
        vec![outcome("far", HitOutcome::Hit, Some(DamageType::Fire))],
    );
    let out = plan_on(&board(), &res);
    let (radius, _) = peak_glow(&out[0]);
    // The old burst peaked at 1.3 x the larger of token radius and 0.3 cell.
    assert!(radius > CELL * 0.3 * 1.3 * 1.2, "{radius}");
}

#[test]
fn the_slash_has_a_hot_core() {
    let out = plan_on(
        &board(),
        &resolution(
            "r",
            "src",
            vec![outcome("near", HitOutcome::Hit, Some(DamageType::Slashing))],
        ),
    );
    let quads = out[0].quads_at(out[0].start_ms + 50.0);
    assert!(quads.iter().any(|q| q.shape == GlowShape::Glow));
    assert!(quads.iter().any(|q| q.shape == GlowShape::Arc));
}

// -------------------------------------------------------------------- pings

const PINK: Color = [0.9, 0.3, 0.6, 1.0];

#[test]
fn a_ping_grows_two_rings_in_its_colour_then_ends() {
    let mut fx = Effects::default();
    fx.on_ping(Pt::new(300.0, 200.0), PINK, CELL, NOW, 7, true);
    assert!(fx.is_active());
    let inst = &fx.instances()[0];
    assert_eq!(
        inst.kind,
        Kind::Ping {
            at: Pt::new(300.0, 200.0)
        }
    );
    assert_eq!(inst.duration_ms, PING_MS);
    let rings = |t: f64| -> Vec<Quad> {
        fx.quads_at(t)
            .into_iter()
            .filter(|q| q.shape == GlowShape::Ring)
            .collect()
    };
    // One ring at first, two once the second has started; all in the colour,
    // centred on the spot and drawn over the map, not added to it.
    assert_eq!(rings(NOW + 10.0).len(), 1);
    let both = rings(NOW + PING_MS * 0.5);
    assert_eq!(both.len(), 2);
    for q in &both {
        assert_eq!(q.center, Pt::new(300.0, 200.0));
        assert_eq!(&q.color[..3], &PINK[..3]);
        assert!(!q.additive);
        assert!((q.half_len - CELL * PING_RADIUS_CELLS).abs() < 1e-9);
    }
    // The first ring grows and fades.
    let early = rings(NOW + 50.0)[0];
    let later = rings(NOW + PING_MS * 0.6)[0];
    assert!(later.param > early.param);
    assert!(later.color[3] < early.color[3]);
    fx.prune(NOW + PING_MS);
    assert!(!fx.is_active());
}

#[test]
fn a_replayed_or_disabled_ping_plays_nothing() {
    let mut fx = Effects::default();
    fx.on_ping(Pt::new(1.0, 1.0), PINK, CELL, NOW, 7, false);
    assert!(!fx.is_active());
    fx.set_enabled(false);
    fx.on_ping(Pt::new(1.0, 1.0), PINK, CELL, NOW, 8, true);
    assert!(!fx.is_active());
    fx.set_enabled(true);
    fx.on_ping(Pt::new(f64::NAN, 1.0), PINK, CELL, NOW, 9, true);
    fx.on_ping(Pt::new(1.0, 1.0), PINK, CELL, f64::INFINITY, 9, true);
    assert!(!fx.is_active());
}

#[test]
fn pings_count_against_the_cap_and_wait_while_held() {
    let mut fx = Effects::default();
    for n in 0..50 {
        fx.on_ping(Pt::new(1.0, 1.0), PINK, CELL, NOW, n, true);
    }
    assert_eq!(fx.instances().len(), MAX_INSTANCES);

    let mut fx = Effects::default();
    fx.set_held(true, NOW);
    fx.on_ping(Pt::new(1.0, 1.0), PINK, CELL, NOW, 1, true);
    assert!(fx.quads_at(NOW + 100.0).is_empty());
    fx.set_held(false, NOW + 2000.0);
    assert!(!fx.quads_at(NOW + 2100.0).is_empty());
}
