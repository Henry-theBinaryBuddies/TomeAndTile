//! The wall rule for `MoveTokenIntent` (ADR 0021, #220 Part A): the mock's
//! own copy, kept for parity (#135). The mock may not depend on `tt-rules`,
//! so this repeats `tt_rules::walls` and is held to the same shared vectors,
//! `contracts/fixtures/walls/crossings.txt`. Any change here must change
//! that file and every copy together.
//!
//! Coordinates become whole 1/256 units (halves away from zero; none beyond
//! 1,000,000) and every test is exact `i64` geometry. Touching is crossing,
//! except that the opening leg (after leading points equal to the start) may
//! share its start with a wall: off it to either side, or along it away from
//! the wall from one of its ends. `WALL`, `WINDOW`, `TERRAIN`, `UNSPECIFIED`
//! and unknown kinds block; `DOOR` blocks while closed; a wall with no
//! integer form blocks nothing. A start or path point with no integer form
//! blocks when any blocking wall applies.

use tt_contracts::v1::{Scene, Vec2, Wall, WallKind};

type Pt = (i64, i64);

/// `v` in whole 1/256 units, or `None` when not finite or beyond 1,000,000.
pub(crate) fn q(v: f32) -> Option<i64> {
    let v = f64::from(v);
    if !v.is_finite() || v.abs() > 1_000_000.0 {
        return None;
    }
    Some((v * 256.0).round() as i64)
}

fn point(v: &Vec2) -> Option<Pt> {
    Some((q(v.x)?, q(v.y)?))
}

fn orient(a: Pt, b: Pt, c: Pt) -> i64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// `p` is on the closed segment `a`-`b`.
fn on_segment(p: Pt, a: Pt, b: Pt) -> bool {
    orient(a, b, p) == 0
        && a.0.min(b.0) <= p.0
        && p.0 <= a.0.max(b.0)
        && a.1.min(b.1) <= p.1
        && p.1 <= a.1.max(b.1)
}

/// The closed segments `p`-`r` and `a`-`b` share a point.
fn touches(p: Pt, r: Pt, a: Pt, b: Pt) -> bool {
    let (d1, d2) = (orient(a, b, p), orient(a, b, r));
    let (d3, d4) = (orient(p, r, a), orient(p, r, b));
    let proper = d1.signum() * d2.signum() < 0 && d3.signum() * d4.signum() < 0;
    proper
        || on_segment(p, a, b)
        || on_segment(r, a, b)
        || on_segment(a, p, r)
        || on_segment(b, p, r)
}

/// The opening leg `p0`-`r` shares a point other than `p0` with `a`-`b`.
fn opening_blocked(p0: Pt, r: Pt, a: Pt, b: Pt) -> bool {
    if !on_segment(p0, a, b) {
        return touches(p0, r, a, b);
    }
    if orient(a, b, r) != 0 {
        return false;
    }
    let dot = |o: Pt| (r.0 - p0.0) * (o.0 - p0.0) + (r.1 - p0.1) * (o.1 - p0.1);
    !((p0 == a && dot(b) <= 0) || (p0 == b && dot(a) <= 0))
}

/// The wall's segment when it blocks movement.
fn blocking(w: &Wall) -> Option<(Pt, Pt)> {
    if w.kind == WallKind::Door as i32 && w.open {
        return None;
    }
    Some((point(w.a.as_ref()?)?, point(w.b.as_ref()?)?))
}

/// The walls of `scene` on `level_ids`; an empty id on either side is the
/// scene's first level.
pub(crate) fn walls_on_levels<'a>(scene: &'a Scene, level_ids: &[&str]) -> Vec<&'a Wall> {
    let first = scene.levels.first().map_or("", |l| l.level_id.as_str());
    let resolve = |id: &str| {
        if id.is_empty() {
            first.to_string()
        } else {
            id.to_string()
        }
    };
    let wanted: Vec<String> = level_ids.iter().map(|id| resolve(id)).collect();
    scene
        .walls
        .iter()
        .filter(|w| wanted.contains(&resolve(&w.level_id)))
        .collect()
}

/// The first `(leg, wall)` that blocks the path from `start` (or `path[0]`)
/// through `path`; `leg` is the index of the leg's end point in `path`.
pub(crate) fn first_blocking(
    start: Option<&Vec2>,
    path: &[Vec2],
    walls: &[&Wall],
) -> Option<(usize, usize)> {
    let segments: Vec<(usize, Pt, Pt)> = walls
        .iter()
        .enumerate()
        .filter_map(|(i, w)| blocking(w).map(|(a, b)| (i, a, b)))
        .collect();
    let any = segments.first()?.0;
    let Some(p0) = point(start.or(path.first())?) else {
        return Some((0, any));
    };
    let mut prev: Option<Pt> = None;
    for (leg, v) in path.iter().enumerate() {
        let Some(r) = point(v) else {
            return Some((leg, any));
        };
        let hit = match prev {
            None if r == p0 => continue,
            None => segments
                .iter()
                .find(|&&(_, a, b)| opening_blocked(p0, r, a, b)),
            Some(p) => segments.iter().find(|&&(_, a, b)| touches(p, r, a, b)),
        };
        if let Some(&(i, _, _)) = hit {
            return Some((leg, i));
        }
        prev = Some(r);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTORS: &str = include_str!("../../../contracts/fixtures/walls/crossings.txt");

    #[test]
    fn every_shared_vector_gives_its_answer() {
        let mut cases = 0;
        let mut wrong = Vec::new();
        for line in VECTORS.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let f: Vec<&str> = line.split_whitespace().collect();
            let n = |s: &str| -> f32 { s.parse().expect("an f32") };
            let kind = match f[1] {
                "WALL" => WallKind::Wall as i32,
                "DOOR" => WallKind::Door as i32,
                "WINDOW" => WallKind::Window as i32,
                "TERRAIN" => WallKind::Terrain as i32,
                "UNSPECIFIED" => WallKind::Unspecified as i32,
                other => other.parse().expect("a kind name or number"),
            };
            let w = Wall {
                wall_id: f[0].into(),
                level_id: String::new(),
                a: Some(Vec2 {
                    x: n(f[3]),
                    y: n(f[4]),
                }),
                b: Some(Vec2 {
                    x: n(f[5]),
                    y: n(f[6]),
                }),
                kind,
                open: f[2] == "1",
            };
            let points: Vec<Vec2> = f[8..]
                .chunks(2)
                .map(|c| Vec2 {
                    x: n(c[0]),
                    y: n(c[1]),
                })
                .collect();
            let blocked = first_blocking(Some(&points[0]), &points[1..], &[&w]).is_some();
            if blocked != (f[7] == "blocked") {
                wrong.push(f[0]);
            }
            cases += 1;
        }
        assert!(cases >= 60, "only {cases} vectors read");
        assert!(wrong.is_empty(), "wrong answers: {wrong:?}");
    }
}
