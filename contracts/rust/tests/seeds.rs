//! Checks `fixtures/seeds/pregen-table.json`: the dev seed with the five
//! pregenerated characters on the map and a monster to attack (issue #58).
//! Also checks the walls of `fixtures/seeds/demo-campaign.json` (ADR 0021,
//! #220); the rest of that seed is checked by the server's `demo_seed.rs`.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use tt_contracts::v1::{
    effect_step, Creature, CreatureKind, HealthState, Snapshot, TargetShape, Token, Vec2, Wall,
    WallKind,
};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fixtures")
}

fn load<T: serde::de::DeserializeOwned>(relative: &str) -> T {
    let path = fixtures().join(relative);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {relative}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{relative} does not parse: {e}"))
}

fn seed() -> Snapshot {
    load("seeds/pregen-table.json")
}

/// (source file under characters/, creature id in the seed, token id)
const PREGENS: [(&str, &str, &str); 5] = [
    (
        "brannoch-vale-fighter.json",
        "creature-brannoch",
        "token-brannoch",
    ),
    (
        "tamsin-hollowbrook-rogue.json",
        "creature-tamsin",
        "token-tamsin",
    ),
    (
        "korvath-greywind-ranger.json",
        "creature-korvath",
        "token-korvath",
    ),
    (
        "maribel-ashdown-cleric.json",
        "creature-maribel",
        "token-maribel",
    ),
    (
        "ilvaren-quillfeather-wizard.json",
        "creature-ilvaren",
        "token-ilvaren",
    ),
];

fn token<'a>(s: &'a Snapshot, id: &str) -> &'a Token {
    s.tokens
        .iter()
        .find(|t| t.token_id == id)
        .unwrap_or_else(|| panic!("no token {id}"))
}

fn creature<'a>(s: &'a Snapshot, id: &str) -> &'a Creature {
    s.creatures
        .iter()
        .find(|c| c.creature_id == id)
        .unwrap_or_else(|| panic!("no creature {id}"))
}

/// Distance in feet between two tokens on the seed's square grid, using the
/// grid's own cell size and offset and the 5-foot diagonal rule.
fn feet_between(s: &Snapshot, a: &Token, b: &Token) -> f32 {
    let grid = s.scenes[0].grid.as_ref().expect("grid");
    let offset = grid.offset.unwrap_or_default();
    let cell = |t: &Token| {
        let p = t.position.expect("position");
        (
            ((p.x - offset.x) / grid.cell_size).floor(),
            ((p.y - offset.y) / grid.cell_size).floor(),
        )
    };
    let (ax, ay) = cell(a);
    let (bx, by) = cell(b);
    (ax - bx).abs().max((ay - by).abs()) * grid.feet_per_cell
}

fn has_melee_attack(c: &Creature) -> bool {
    c.abilities.iter().any(|a| {
        a.targeting.as_ref().is_some_and(|t| t.range_feet <= 5.0)
            && a.steps
                .iter()
                .any(|s| matches!(s.step, Some(effect_step::Step::Attack(_))))
    })
}

#[test]
fn seed_parses_and_extends_the_mock_snapshot() {
    let seed = seed();
    let mock: Snapshot = load("mock/snapshot.json");
    assert_eq!(seed.members, mock.members);
    assert_eq!(seed.scenes, mock.scenes);
    assert_eq!(seed.active_scene_id, mock.active_scene_id);
    assert_eq!(seed.seq, mock.seq);

    // token-aria is unchanged; token-goblin gains a creature id and HP.
    assert_eq!(token(&seed, "token-aria"), token(&mock, "token-aria"));
    let mut goblin = token(&seed, "token-goblin").clone();
    assert_eq!(goblin.creature_id, "creature-goblin");
    assert_eq!((goblin.hp_current, goblin.hp_max), (Some(9), Some(9)));
    goblin.creature_id.clear();
    goblin.hp_current = None;
    goblin.hp_max = None;
    assert_eq!(&goblin, token(&mock, "token-goblin"));

    // The pregens, plus the ember wisp.
    assert_eq!(seed.tokens.len(), mock.tokens.len() + PREGENS.len() + 1);
    assert_eq!(seed.creatures.len(), PREGENS.len() + 2);
    assert!(seed.tokens.iter().all(|t| !t.hidden), "no token is hidden");
    assert!(
        seed.scenes.iter().all(|s| s.walls.is_empty()),
        "the dev seed stays wall-free (ADR 0021 section 11)"
    );
}

#[test]
fn pregen_copies_match_their_source_files() {
    let seed = seed();
    for (file, creature_id, _) in PREGENS {
        let source: Creature = load(&format!("characters/{file}"));
        let mut copy = creature(&seed, creature_id).clone();
        assert!(!copy.creature_id.is_empty());
        copy.creature_id.clear();
        assert_eq!(
            copy, source,
            "{file}: the seed copy differs from its source"
        );
    }
}

#[test]
fn every_pregen_has_a_linked_token_for_mock_player() {
    let seed = seed();
    let scene = &seed.scenes[0];
    for (file, creature_id, token_id) in PREGENS {
        let c = creature(&seed, creature_id);
        let t = token(&seed, token_id);
        assert_eq!(t.creature_id, creature_id, "{file}");
        assert_eq!(t.scene_id, scene.scene_id, "{file}");
        assert_eq!(t.level_id, scene.levels[0].level_id, "{file}");
        assert_eq!(t.controller_user_ids, ["mock-player"], "{file}");
        assert_eq!(t.hp_current, Some(c.hp_current), "{file}");
        assert_eq!(t.hp_max, Some(c.hp_max), "{file}");
        assert_eq!(t.health_state, HealthState::Healthy as i32, "{file}");
    }
}

#[test]
fn the_goblin_and_the_ember_wisp_are_the_only_monsters() {
    let seed = seed();
    let monsters: Vec<&Creature> = seed
        .creatures
        .iter()
        .filter(|c| c.kind == CreatureKind::Monster as i32)
        .collect();
    assert_eq!(monsters.len(), 2);
    let m = creature(&seed, "creature-goblin");
    assert!(m.armor_class > 0 && m.hp_max > 0 && m.hp_current == m.hp_max);
    assert_eq!(m.abilities.len(), 1);
    let a = &m.abilities[0];
    let targeting = a.targeting.as_ref().expect("targeting");
    assert_eq!(targeting.shape, TargetShape::Creatures as i32);
    assert_eq!(a.steps.len(), 1);
    assert!(matches!(
        a.steps[0].step,
        Some(effect_step::Step::Attack(_))
    ));
}

#[test]
fn tokens_are_placed_for_in_reach_and_out_of_reach_attacks() {
    let seed = seed();
    let goblin = token(&seed, "token-goblin");
    assert_eq!(
        feet_between(&seed, token(&seed, "token-brannoch"), goblin),
        5.0,
        "Brannoch's longsword reaches the goblin"
    );
    let out_of_reach_melee = PREGENS.iter().any(|(_, cid, tid)| {
        has_melee_attack(creature(&seed, cid))
            && feet_between(&seed, token(&seed, tid), goblin) > 5.0
    });
    assert!(
        out_of_reach_melee,
        "some pregen with a melee attack stands beyond 5 feet of the goblin"
    );

    // No two tokens share a cell.
    let cell_size = seed.scenes[0].grid.as_ref().expect("grid").cell_size;
    let mut cells: Vec<(i64, i64)> = seed
        .tokens
        .iter()
        .map(|t| {
            let p = t.position.expect("position");
            (
                (p.x / cell_size).floor() as i64,
                (p.y / cell_size).floor() as i64,
            )
        })
        .collect();
    cells.sort_unstable();
    let before = cells.len();
    cells.dedup();
    assert_eq!(cells.len(), before, "two tokens share a grid cell");
}

// --- The demo seed's walls (ADR 0021 section 11) ---

fn demo_seed() -> Snapshot {
    load("seeds/demo-campaign.json")
}

/// Most walls a scene may hold (`SetWallsIntent`, ADR 0021 section 1).
const MAX_WALLS: usize = 500;
/// The demo map, in scene units (`demo-campaign.README.md`).
const DEMO_MAP: (f32, f32) = (1680.0, 1260.0);

fn ends(w: &Wall) -> (Vec2, Vec2) {
    (
        w.a.unwrap_or_else(|| panic!("{}: no end a", w.wall_id)),
        w.b.unwrap_or_else(|| panic!("{}: no end b", w.wall_id)),
    )
}

/// A point as whole 1/256 units, as the movement rule sees it (ADR 0021
/// section 3). Only called on finite, in-range values.
fn q(p: Vec2) -> (i64, i64) {
    let unit = |v: f32| (f64::from(v) * 256.0).round() as i64;
    (unit(p.x), unit(p.y))
}

/// True when `p` lies on the closed segment `ab`: orientation 0 and inside its
/// bounding box, in the rule's exact integer form.
fn on_segment(p: Vec2, a: Vec2, b: Vec2) -> bool {
    let (p, a, b) = (q(p), q(a), q(b));
    let orient = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    orient == 0
        && a.0.min(b.0) <= p.0
        && p.0 <= a.0.max(b.0)
        && a.1.min(b.1) <= p.1
        && p.1 <= a.1.max(b.1)
}

fn demo_walls(s: &Snapshot) -> &[Wall] {
    let walls = &s.scenes[0].walls;
    assert!(!walls.is_empty(), "the demo seed has walls");
    walls
}

#[test]
fn demo_walls_are_finite_and_inside_the_map() {
    let seed = demo_seed();
    for w in demo_walls(&seed) {
        let (a, b) = ends(w);
        for p in [a, b] {
            assert!(
                p.x.is_finite()
                    && p.y.is_finite()
                    && (0.0..=DEMO_MAP.0).contains(&p.x)
                    && (0.0..=DEMO_MAP.1).contains(&p.y),
                "{}: ({}, {}) is off the {}x{} map",
                w.wall_id,
                p.x,
                p.y,
                DEMO_MAP.0,
                DEMO_MAP.1
            );
        }
    }
}

#[test]
fn demo_walls_fit_the_cap_and_have_unique_ids() {
    let seed = demo_seed();
    let walls = demo_walls(&seed);
    assert!(walls.len() <= MAX_WALLS, "{} walls", walls.len());
    let mut ids = HashSet::new();
    for w in walls {
        assert!(!w.wall_id.is_empty(), "a seed names its own wall ids");
        assert!(
            ids.insert(&w.wall_id),
            "wall id {} is used twice",
            w.wall_id
        );
    }
}

/// What `SetWallsIntent` would accept (`bad_wall`, `unknown_level`): a known
/// kind, two different ends, `open` only on a door, and a level the scene has.
#[test]
fn demo_walls_have_the_shape_set_walls_accepts() {
    let seed = demo_seed();
    let scene = &seed.scenes[0];
    for w in demo_walls(&seed) {
        let kind = WallKind::try_from(w.kind)
            .unwrap_or_else(|_| panic!("{}: unknown kind {}", w.wall_id, w.kind));
        assert_ne!(kind, WallKind::Unspecified, "{}", w.wall_id);
        let (a, b) = ends(w);
        assert_ne!(q(a), q(b), "{}: both ends are the same point", w.wall_id);
        assert!(
            !w.open || kind == WallKind::Door,
            "{}: only a door can be open",
            w.wall_id
        );
        assert!(
            scene.levels.iter().any(|l| l.level_id == w.level_id),
            "{}: level {:?} is not in the scene",
            w.wall_id,
            w.level_id
        );
    }
}

#[test]
fn no_demo_token_stands_on_a_wall_line() {
    let seed = demo_seed();
    let walls = demo_walls(&seed);
    // Empty means the scene's first level, for walls and tokens alike.
    let first = seed.scenes[0].levels[0].level_id.as_str();
    let level = |id: &str| if id.is_empty() { first } else { id }.to_owned();
    for t in &seed.tokens {
        let p = t.position.expect("position");
        for w in walls
            .iter()
            .filter(|w| level(&w.level_id) == level(&t.level_id))
        {
            let (a, b) = ends(w);
            assert!(
                !on_segment(p, a, b),
                "{} at ({}, {}) stands on {}",
                t.token_id,
                p.x,
                p.y,
                w.wall_id
            );
        }
    }
}

#[test]
fn the_crypt_door_is_a_closed_door() {
    let seed = demo_seed();
    let door = demo_walls(&seed)
        .iter()
        .find(|w| w.wall_id == "wall-crypt-door")
        .expect("the crypt door");
    assert_eq!(door.kind, WallKind::Door as i32);
    assert!(!door.open, "the crypt door starts closed");
    let (a, b) = ends(door);
    assert_eq!(
        (a.x, a.y, b.x, b.y),
        (910.0, 840.0, 1050.0, 840.0),
        "the door spans cells x 13-14 on the line y = 12"
    );
}
