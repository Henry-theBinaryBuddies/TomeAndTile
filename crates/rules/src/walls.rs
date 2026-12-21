//! Walls that block token movement (ADR 0021, #220 Part A).
//!
//! Pure geometry: no I/O, no clock, no float tolerance. Coordinates become
//! whole 1/256 units ([`q`]) and every test is an exact `i64` orientation,
//! so this copy, the mock server's and the renderer's give the same answer.
//! All three are pinned by `contracts/fixtures/walls/crossings.txt`.
//!
//! - Which walls block ([`blocks_movement`]): `WALL`, `WINDOW`, `TERRAIN`,
//!   `UNSPECIFIED` and any unknown kind always; `DOOR` while closed. A wall
//!   with a missing endpoint, or a coordinate with no integer form, never
//!   blocks.
//! - Which walls apply ([`walls_on_levels`]): those of the token's scene on
//!   the given levels, an empty level id meaning the scene's first level.
//! - The rule ([`first_blocking`]): touching is crossing. Every leg of the
//!   path is refused when it [`touches`] a blocking wall, except the opening
//!   leg, which may share its start with the wall: a token standing on a
//!   wall steps off it to either side, but not along it unless it stands on
//!   one of the wall's ends and moves away from the wall.

use tt_contracts::v1::{Scene, Vec2, Wall, WallKind};

/// Largest absolute coordinate with an integer form, in scene units; the
/// server's `MAX_COORDINATE`.
pub const MAX_COORDINATE: f64 = 1_000_000.0;

/// A point in whole 1/256 units.
type Pt = (i64, i64);

/// `v` as a whole number of 1/256 units, rounding halves away from zero, or
/// `None` when `v` is not finite or beyond [`MAX_COORDINATE`].
pub fn q(v: f32) -> Option<i64> {
    let v = f64::from(v);
    if !v.is_finite() || v.abs() > MAX_COORDINATE {
        return None;
    }
    // |v * 256| <= 2.56e8, so the cast is exact.
    Some((v * 256.0).round() as i64)
}

fn point(v: &Vec2) -> Option<Pt> {
    Some((q(v.x)?, q(v.y)?))
}

/// Twice the signed area of the triangle `a`, `b`, `c`: positive when `c` is
/// to the left of `a -> b`, 0 when the three are collinear. Coordinates are
/// within 2^28, so nothing overflows.
pub fn orient(a: Pt, b: Pt, c: Pt) -> i64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Is `p` inside the bounding box of `a` and `b` (edges included)?
fn in_box(p: Pt, a: Pt, b: Pt) -> bool {
    a.0.min(b.0) <= p.0 && p.0 <= a.0.max(b.0) && a.1.min(b.1) <= p.1 && p.1 <= a.1.max(b.1)
}

/// Is `p` on the closed segment `a`-`b`?
fn on_segment(p: Pt, a: Pt, b: Pt) -> bool {
    orient(a, b, p) == 0 && in_box(p, a, b)
}

/// Do the closed segments `p`-`r` and `a`-`b` share a point? True when they
/// cross properly, or when an endpoint of one lies on the other (touching at
/// an end, collinear overlap, zero-length segments).
pub fn touches(p: Pt, r: Pt, a: Pt, b: Pt) -> bool {
    let d1 = orient(a, b, p);
    let d2 = orient(a, b, r);
    let d3 = orient(p, r, a);
    let d4 = orient(p, r, b);
    let opposite = |x: i64, y: i64| (x > 0 && y < 0) || (x < 0 && y > 0);
    if opposite(d1, d2) && opposite(d3, d4) {
        return true;
    }
    on_segment(p, a, b) || on_segment(r, a, b) || on_segment(a, p, r) || on_segment(b, p, r)
}

/// Does the opening leg `p0`-`r` share a point other than `p0` with `a`-`b`?
fn opening_leg_blocked(p0: Pt, r: Pt, a: Pt, b: Pt) -> bool {
    if !on_segment(p0, a, b) {
        return touches(p0, r, a, b);
    }
    if orient(a, b, r) != 0 {
        // Leaves the wall's line: only p0 is shared.
        return false;
    }
    // Along the wall's line: clear only from an end, pointing away from the
    // other end.
    let away_from = |other: Pt| {
        let dot = (r.0 - p0.0) * (other.0 - p0.0) + (r.1 - p0.1) * (other.1 - p0.1);
        dot <= 0
    };
    !((p0 == a && away_from(b)) || (p0 == b && away_from(a)))
}

/// The wall as a segment in 1/256 units, or `None` when it blocks nothing:
/// an open door, a missing endpoint, or a coordinate with no integer form.
fn blocking_segment(w: &Wall) -> Option<(Pt, Pt)> {
    // Unknown numbers and UNSPECIFIED block like WALL; `open` counts on
    // doors only.
    if WallKind::try_from(w.kind) == Ok(WallKind::Door) && w.open {
        return None;
    }
    Some((point(w.a.as_ref()?)?, point(w.b.as_ref()?)?))
}

/// Does `w` block token movement? See the module docs.
pub fn blocks_movement(w: &Wall) -> bool {
    blocking_segment(w).is_some()
}

/// The walls of `scene` on any of `level_ids`. A wall's empty `level_id`,
/// and an empty entry of `level_ids`, both mean the scene's first level.
pub fn walls_on_levels<'a>(scene: &'a Scene, level_ids: &[&str]) -> Vec<&'a Wall> {
    let first = scene.levels.first().map_or("", |l| l.level_id.as_str());
    let resolve = |id: &'a str| if id.is_empty() { first } else { id };
    let wanted: Vec<&str> = level_ids
        .iter()
        .map(|id| if id.is_empty() { first } else { *id })
        .collect();
    scene
        .walls
        .iter()
        .filter(|w| wanted.contains(&resolve(w.level_id.as_str())))
        .collect()
}

/// The first leg of a move that a wall blocks, as `(leg, wall)`: `leg`
/// indexes the leg's end point in `path`, `wall` indexes `walls`. `None`
/// when the move is clear.
///
/// The path is the polyline from `start` (or `path[0]` when there is none)
/// through every point of `path`. Leading points equal to the start (after
/// rounding to 1/256 units) are skipped, and the first leg after them is the
/// opening leg, which is blocked only by a wall it shares a point with other
/// than the start, and not by a wall it leaves sideways or, from the wall's
/// end, along the line away from it. Every later leg is blocked by any
/// blocking wall it touches. Fails closed: when any blocking wall applies, a
/// start or path point with no integer form blocks, naming the first
/// blocking wall.
pub fn first_blocking(
    start: Option<&Vec2>,
    path: &[Vec2],
    walls: &[&Wall],
) -> Option<(usize, usize)> {
    let segments: Vec<(usize, Pt, Pt)> = walls
        .iter()
        .enumerate()
        .filter_map(|(i, w)| blocking_segment(w).map(|(a, b)| (i, a, b)))
        .collect();
    let first_wall = segments.first()?.0;
    let p0 = start.or(path.first())?;
    let Some(p0) = point(p0) else {
        return Some((0, first_wall));
    };
    let mut prev = p0;
    let mut opening = true;
    for (leg, v) in path.iter().enumerate() {
        let Some(r) = point(v) else {
            return Some((leg, first_wall));
        };
        if opening && r == p0 {
            continue;
        }
        for &(i, a, b) in &segments {
            let blocked = if opening {
                opening_leg_blocked(p0, r, a, b)
            } else {
                touches(prev, r, a, b)
            };
            if blocked {
                return Some((leg, i));
            }
        }
        opening = false;
        prev = r;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tt_contracts::v1::Level;

    const VECTORS: &str = include_str!("../../../contracts/fixtures/walls/crossings.txt");

    fn v(x: f32, y: f32) -> Vec2 {
        Vec2 { x, y }
    }

    fn wall(id: &str, level: &str, a: (f32, f32), b: (f32, f32), kind: WallKind) -> Wall {
        Wall {
            wall_id: id.into(),
            level_id: level.into(),
            a: Some(v(a.0, a.1)),
            b: Some(v(b.0, b.1)),
            kind: kind as i32,
            open: false,
        }
    }

    fn kind_of(s: &str) -> i32 {
        match s {
            "WALL" => WallKind::Wall as i32,
            "DOOR" => WallKind::Door as i32,
            "WINDOW" => WallKind::Window as i32,
            "TERRAIN" => WallKind::Terrain as i32,
            "UNSPECIFIED" => WallKind::Unspecified as i32,
            n => n.parse().expect("a kind name or number"),
        }
    }

    #[test]
    fn every_shared_vector_gives_its_answer() {
        let mut cases = 0;
        let mut wrong = Vec::new();
        for line in VECTORS.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split_whitespace().collect();
            let num = |s: &str| -> f32 { s.parse().expect("an f32") };
            let w = Wall {
                wall_id: f[0].into(),
                level_id: String::new(),
                a: Some(v(num(f[3]), num(f[4]))),
                b: Some(v(num(f[5]), num(f[6]))),
                kind: kind_of(f[1]),
                open: f[2] == "1",
            };
            let points: Vec<Vec2> = f[8..].chunks(2).map(|c| v(num(c[0]), num(c[1]))).collect();
            let blocked = first_blocking(Some(&points[0]), &points[1..], &[&w]).is_some();
            if blocked != (f[7] == "blocked") {
                wrong.push(f[0]);
            }
            cases += 1;
        }
        assert!(cases >= 60, "only {cases} vectors read");
        assert!(wrong.is_empty(), "wrong answers: {wrong:?}");
    }

    #[test]
    fn rounding_is_half_away_from_zero_and_bounded() {
        assert_eq!(q(0.001_953_125), Some(1));
        assert_eq!(q(-0.001_953_125), Some(-1));
        assert_eq!(q(1_000_000.0), Some(256_000_000));
        assert_eq!(q(-1_000_000.0), Some(-256_000_000));
        // The next f32 above 1,000,000 (1000000.0625).
        assert_eq!(q(f32::from_bits(1_000_000.0_f32.to_bits() + 1)), None);
        assert_eq!(q(f32::NAN), None);
        assert_eq!(q(f32::NEG_INFINITY), None);
    }

    #[test]
    fn orient_reaches_the_far_corners_without_overflow() {
        let m = 256_000_000;
        assert_eq!(orient((-m, -m), (m, -m), (-m, m)), 4 * m * m);
        assert!(touches((-m, -m), (m, m), (-m, m), (m, -m)));
    }

    /// An L: (100,100)-(200,100) and (200,100)-(200,200).
    fn l_corner() -> Vec<Wall> {
        vec![
            wall("top", "", (100.0, 100.0), (200.0, 100.0), WallKind::Wall),
            wall("side", "", (200.0, 100.0), (200.0, 200.0), WallKind::Wall),
        ]
    }

    #[test]
    fn a_diagonal_through_an_l_corner_is_blocked() {
        let walls = l_corner();
        let refs: Vec<&Wall> = walls.iter().collect();
        // From inside the L's angle to outside, through the corner.
        let hit = first_blocking(Some(&v(150.0, 150.0)), &[v(250.0, 50.0)], &refs);
        assert_eq!(hit, Some((0, 0)));
        // Around the corner on the outside: clear.
        let clear = [v(250.0, 150.0), v(250.0, 50.0)];
        assert_eq!(
            first_blocking(Some(&v(150.0, 50.0)), &clear[1..], &refs),
            None
        );
        assert_eq!(first_blocking(Some(&v(250.0, 150.0)), &clear, &refs), None);
    }

    #[test]
    fn a_diagonal_through_a_t_junction_is_blocked() {
        // A T: the bar (100,100)-(300,100) and the stem (200,100)-(200,200).
        let walls = [
            wall("bar", "", (100.0, 100.0), (300.0, 100.0), WallKind::Wall),
            wall("stem", "", (200.0, 100.0), (200.0, 200.0), WallKind::Wall),
        ];
        let refs: Vec<&Wall> = walls.iter().collect();
        // Under the bar, from one side of the stem to the other through the
        // junction point.
        let hit = first_blocking(Some(&v(150.0, 150.0)), &[v(250.0, 50.0)], &refs);
        assert_eq!(hit, Some((0, 0)));
        // Under the bar, crossing the stem only.
        let hit = first_blocking(Some(&v(150.0, 150.0)), &[v(250.0, 150.0)], &refs);
        assert_eq!(hit, Some((0, 1)));
        // Under the bar, below the stem's end: clear.
        assert_eq!(
            first_blocking(Some(&v(150.0, 250.0)), &[v(250.0, 250.0)], &refs),
            None
        );
    }

    #[test]
    fn the_leg_index_names_the_leg_and_its_end_point() {
        let walls = l_corner();
        let refs: Vec<&Wall> = walls.iter().collect();
        let path = [
            v(150.0, 50.0),
            v(250.0, 50.0),
            v(250.0, 150.0),
            v(150.0, 150.0),
        ];
        // The last leg crosses the side wall.
        assert_eq!(
            first_blocking(Some(&v(100.0, 50.0)), &path, &refs),
            Some((3, 1))
        );
        // No start: path[0] is the start.
        assert_eq!(first_blocking(None, &path, &refs), Some((3, 1)));
        assert_eq!(first_blocking(None, &path[..3], &refs), None);
        assert_eq!(first_blocking(None, &[], &refs), None);
    }

    #[test]
    fn a_path_point_with_no_integer_form_blocks_when_a_wall_applies() {
        let walls = l_corner();
        let refs: Vec<&Wall> = walls.iter().collect();
        let start = v(0.0, 0.0);
        let path = [v(10.0, 0.0), v(f32::NAN, 0.0)];
        assert_eq!(first_blocking(Some(&start), &path, &refs), Some((1, 0)));
        assert_eq!(first_blocking(Some(&start), &path, &[]), None);
    }

    #[test]
    fn blocks_movement_by_kind_door_state_and_shape() {
        let mut w = wall("d", "", (0.0, 0.0), (10.0, 0.0), WallKind::Door);
        assert!(blocks_movement(&w));
        w.open = true;
        assert!(!blocks_movement(&w));
        w.kind = WallKind::Window as i32;
        assert!(blocks_movement(&w));
        w.a = None;
        assert!(!blocks_movement(&w));
    }

    fn two_level_scene() -> Scene {
        Scene {
            scene_id: "s".into(),
            levels: vec![
                Level {
                    level_id: "ground".into(),
                    ..Default::default()
                },
                Level {
                    level_id: "upper".into(),
                    ..Default::default()
                },
            ],
            walls: vec![
                wall("g-empty", "", (0.0, 0.0), (1.0, 0.0), WallKind::Wall),
                wall("g-named", "ground", (0.0, 1.0), (1.0, 1.0), WallKind::Wall),
                wall("u", "upper", (0.0, 2.0), (1.0, 2.0), WallKind::Wall),
            ],
            ..Default::default()
        }
    }

    fn ids(walls: &[&Wall]) -> Vec<String> {
        walls.iter().map(|w| w.wall_id.clone()).collect()
    }

    #[test]
    fn an_empty_level_means_the_first_level() {
        let s = two_level_scene();
        assert_eq!(ids(&walls_on_levels(&s, &[""])), ["g-empty", "g-named"]);
        assert_eq!(
            ids(&walls_on_levels(&s, &["ground"])),
            ["g-empty", "g-named"]
        );
    }

    #[test]
    fn walls_on_another_level_do_not_apply() {
        let s = two_level_scene();
        assert_eq!(ids(&walls_on_levels(&s, &["upper"])), ["u"]);
        assert!(walls_on_levels(&s, &["cellar"]).is_empty());
        // The wall on the upper level does not stop a move on the ground.
        let walls = walls_on_levels(&s, &["ground"]);
        assert_eq!(
            first_blocking(Some(&v(0.5, 1.5)), &[v(0.5, 2.5)], &walls),
            None
        );
    }

    #[test]
    fn both_levels_apply_when_a_move_names_another() {
        let s = two_level_scene();
        assert_eq!(
            ids(&walls_on_levels(&s, &["ground", "upper"])),
            ["g-empty", "g-named", "u"]
        );
        let walls = walls_on_levels(&s, &["upper", "ground"]);
        assert_eq!(
            first_blocking(Some(&v(0.5, -0.5)), &[v(0.5, 0.5)], &walls),
            Some((0, 0))
        );
    }

    #[test]
    fn a_scene_with_no_levels_matches_empty_level_ids_only() {
        let mut s = two_level_scene();
        s.levels.clear();
        assert_eq!(ids(&walls_on_levels(&s, &[""])), ["g-empty"]);
    }
}
