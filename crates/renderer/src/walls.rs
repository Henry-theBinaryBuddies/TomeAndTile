//! Walls (ADR 0021, #220 Part A): the movement rule and the route a player's
//! drag sends around walls. Pure, no browser; nothing here may panic on any
//! input.
//!
//! The rule is the renderer's copy of the one the server applies
//! (`crates/rules/src/walls.rs`) and the mock applies
//! (`crates/mock-server/src/walls.rs`). The renderer may depend on contracts
//! only, so the three copies share no code; all three pass the shared vectors
//! in `contracts/fixtures/walls/crossings.txt` (ADR 0021 section 8).
//!
//! Points are integer counts of 1/256 scene units, so the rule has no epsilon
//! and every copy gives the same answer.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use tt_contracts::v1::{Vec2, Wall, WallKind};

use crate::camera::{clamp_coord, Pt};

/// Largest coordinate with an integer form: the server refuses anything
/// beyond it as `bad_coordinate`.
pub const MAX_COORDINATE: f64 = 1.0e6;
/// Most points a route may hold: the server refuses longer paths
/// (`path_too_long`).
pub const MAX_ROUTE_POINTS: usize = 256;
/// Most lattice nodes one route search may cover.
pub const MAX_ROUTE_NODES: usize = 65_536;
/// The search area reaches this many cells past the map (or the walls), so a
/// route can go round a wall that ends at the map's edge.
pub const ROUTE_MARGIN_CELLS: i64 = 2;
/// Most units of work (wall-in-square entries plus touch tests) one route
/// search may spend before it gives up and reports no route. Bounds the time
/// a pathological wall list can cost on a pointer move.
pub const ROUTE_WORK_BUDGET: usize = 4_000_000;
/// Step costs: 10 for a side step, 14 for a diagonal (about 10 * sqrt 2).
const STRAIGHT_COST: u32 = 10;
const DIAGONAL_COST: u32 = 14;

/// A point in 1/256 scene units.
pub type IPt = (i64, i64);

/// The integer form of a coordinate: `round(v * 256)`, halves away from zero.
/// `None` when it is not finite or is beyond `MAX_COORDINATE`.
pub fn q(v: f32) -> Option<i64> {
    let v = f64::from(v);
    if !v.is_finite() || v.abs() > MAX_COORDINATE {
        return None;
    }
    // At most 2.56e8 in magnitude, so the cast is exact.
    Some((v * 256.0).round() as i64)
}

/// The integer form of a point, if both coordinates have one.
pub fn q_pt(v: &Vec2) -> Option<IPt> {
    Some((q(v.x)?, q(v.y)?))
}

/// Twice the signed area of the triangle `a b c`. Differences stay below 2^29
/// and products below 2^58, so nothing overflows.
pub fn orient(a: IPt, b: IPt, c: IPt) -> i64 {
    (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
}

/// Is `p` on the closed segment `a b`?
fn on_segment(p: IPt, a: IPt, b: IPt) -> bool {
    orient(a, b, p) == 0
        && a.0.min(b.0) <= p.0
        && p.0 <= a.0.max(b.0)
        && a.1.min(b.1) <= p.1
        && p.1 <= a.1.max(b.1)
}

/// Do the closed segments `p q` and `a b` share any point? Covers proper
/// crossings, touching at an end, collinear overlap and zero-length segments.
pub fn touches(p: IPt, q: IPt, a: IPt, b: IPt) -> bool {
    let (o1, o2) = (orient(a, b, p).signum(), orient(a, b, q).signum());
    let (o3, o4) = (orient(p, q, a).signum(), orient(p, q, b).signum());
    if o1 * o2 < 0 && o3 * o4 < 0 {
        return true;
    }
    on_segment(p, a, b) || on_segment(q, a, b) || on_segment(a, p, q) || on_segment(b, p, q)
}

/// Does this wall's kind (and door state) block movement? `WALL`, `WINDOW` and
/// `TERRAIN` always do, a `DOOR` while closed, and `UNSPECIFIED` or an unknown
/// number like `WALL` (fail closed). `open` matters only on a door.
pub fn blocks_movement(w: &Wall) -> bool {
    match WallKind::try_from(w.kind) {
        Ok(WallKind::Door) => !w.open,
        _ => true,
    }
}

/// The wall's ends in integer form, or `None` when an end is missing or has
/// no integer form (such a wall never blocks).
pub fn wall_segment(w: &Wall) -> Option<(IPt, IPt)> {
    Some((q_pt(w.a.as_ref()?)?, q_pt(w.b.as_ref()?)?))
}

/// The opening leg `p0 -> to` against the wall `a b`: blocked when it shares
/// any point with the wall other than `p0`.
fn opening_blocked(p0: IPt, to: IPt, a: IPt, b: IPt) -> bool {
    if !on_segment(p0, a, b) {
        return touches(p0, to, a, b);
    }
    // P0 is on the wall: leaving its line is clear.
    if orient(a, b, to) != 0 {
        return false;
    }
    // Along the line: clear only from an end, pointing away from the wall.
    let other = if p0 == a {
        b
    } else if p0 == b {
        a
    } else {
        return true;
    };
    let dot = (to.0 - p0.0) * (other.0 - p0.0) + (to.1 - p0.1) * (other.1 - p0.1);
    dot > 0
}

/// The walls that block movement, with their index in the caller's list and
/// their ends in integer form.
struct Blockers {
    walls: Vec<(usize, IPt, IPt)>,
}

impl Blockers {
    fn new(walls: &[&Wall]) -> Self {
        Blockers {
            walls: walls
                .iter()
                .enumerate()
                .filter(|(_, w)| blocks_movement(w))
                .filter_map(|(i, w)| wall_segment(w).map(|(a, b)| (i, a, b)))
                .collect(),
        }
    }

    /// The first wall (by index into `self.walls`) among `which` that blocks
    /// the leg `from -> to`. `opening` is P0 when this is the opening leg.
    fn leg(
        &self,
        from: IPt,
        to: IPt,
        opening: bool,
        which: impl IntoIterator<Item = usize>,
    ) -> Option<usize> {
        which.into_iter().find(|&k| {
            let (_, a, b) = self.walls[k];
            if opening {
                opening_blocked(from, to, a, b)
            } else {
                touches(from, to, a, b)
            }
        })
    }
}

/// The first leg of the polyline `start -> path[0] -> ... -> path[n-1]` that
/// a wall blocks, as `(leg index, index into walls)`. `start` is the token's
/// stored position; without one the path starts at `path[0]`, as the server
/// measures it. `None` means the move is clear.
///
/// Zero-length legs at the start (points equal to P0 after rounding) are
/// skipped; the first leg after them is the opening leg, which may leave a
/// wall the token stands on. A start or path point with no integer form
/// blocks whenever any blocking wall applies (fail closed).
pub fn first_blocking(
    start: Option<&Vec2>,
    path: &[Vec2],
    walls: &[&Wall],
) -> Option<(usize, usize)> {
    let blockers = Blockers::new(walls);
    let first = blockers.walls.first()?.0;
    let p0 = q_pt(start.or(path.first())?);
    let Some(p0) = p0 else {
        return Some((0, first));
    };
    let mut prev = p0;
    let mut opening = true;
    for (leg, v) in path.iter().enumerate() {
        let Some(to) = q_pt(v) else {
            return Some((leg, first));
        };
        if opening && to == p0 {
            continue;
        }
        if let Some(k) = blockers.leg(prev, to, opening, 0..blockers.walls.len()) {
            return Some((leg, blockers.walls[k].0));
        }
        opening = false;
        prev = to;
    }
    None
}

// -------------------------------------------------------------------- routes

/// The snap lattice of a square grid for one token size: node `k` on an axis
/// sits at `offset + (k + 0.5) * cell` for odd sizes (cell centres) and
/// `offset + k * cell` for even sizes (grid corners), computed exactly as the
/// model's `snap` does, so a snapped point is a node bit for bit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lattice {
    pub cell: f64,
    pub offset: Pt,
    /// True for odd sizes: nodes at cell centres.
    pub centred: bool,
}

impl Lattice {
    fn index(&self, v: f64, o: f64) -> f64 {
        let u = (v - o) / self.cell;
        if self.centred {
            u.floor()
        } else {
            u.round()
        }
    }

    fn coord(&self, k: i64, o: f64) -> f64 {
        let s = k as f64 + if self.centred { 0.5 } else { 0.0 };
        clamp_coord(o + s * self.cell)
    }
}

/// One axis of the search area: node indices `lo..=hi`, with each node's
/// coordinate and its integer form (`None` past `MAX_COORDINATE`).
struct Axis {
    lo: i64,
    coords: Vec<f64>,
    ints: Vec<Option<i64>>,
}

impl Axis {
    fn new(lat: &Lattice, o: f64, min: f64, max: f64) -> Option<Axis> {
        let lo = lat.index(min, o) - ROUTE_MARGIN_CELLS as f64;
        let hi = lat.index(max, o) + ROUTE_MARGIN_CELLS as f64;
        if !(lo.is_finite() && hi.is_finite()) || hi < lo || hi - lo >= MAX_ROUTE_NODES as f64 {
            return None;
        }
        let (lo, hi) = (lo as i64, hi as i64);
        let coords: Vec<f64> = (lo..=hi).map(|k| lat.coord(k, o)).collect();
        let ints = coords.iter().map(|&c| q(c as f32)).collect();
        Some(Axis { lo, coords, ints })
    }

    fn len(&self) -> usize {
        self.coords.len()
    }

    /// The node index (from `lo`) of a coordinate, if it is in the area.
    fn slot(&self, lat: &Lattice, v: f64, o: f64) -> Option<usize> {
        let k = lat.index(v, o) - self.lo as f64;
        (k.is_finite() && k >= 0.0 && k < self.len() as f64).then_some(k as usize)
    }

    /// The node range (from `lo`) whose squares a wall spanning lattice
    /// coordinates `min..=max` may reach, one square of slack on each side.
    fn span(&self, lat: &Lattice, min: f64, max: f64, o: f64) -> Option<(usize, usize)> {
        let half = if lat.centred { 0.5 } else { 0.0 };
        let u = |v: f64| ((v - o) / lat.cell - half).floor() - self.lo as f64;
        let (a, b) = (u(min) - 1.0, u(max) + 1.0);
        let top = self.len() as f64 - 1.0;
        if !(a.is_finite() && b.is_finite()) || b < 0.0 || a > top {
            return None;
        }
        Some((a.max(0.0) as usize, b.min(top) as usize))
    }
}

/// Octile distance in step costs, a lower bound on the cost between nodes.
fn octile(dx: usize, dy: usize) -> u32 {
    let (lo, hi) = (dx.min(dy) as u32, dx.max(dy) as u32);
    DIAGONAL_COST * lo + STRAIGHT_COST * (hi - lo)
}

/// A route on `lattice` from the token at `start` (its stored position) to
/// the lattice node `dest`, round the walls that block movement, as the path
/// to send: waypoints in order, the last being `dest`. `area` is the map
/// rectangle when its size is known; otherwise the walls' bounding box is
/// used. Start and destination are always inside the area, which reaches
/// `ROUTE_MARGIN_CELLS` further.
///
/// The search is A* over the 8 neighbours with integer costs 10 and 14, ties
/// broken on (estimated cost, node index), so the same input always gives the
/// same route. Runs of steps in one direction are merged. `None` when there
/// is no route, the area holds more than `MAX_ROUTE_NODES` nodes, the search
/// runs past `ROUTE_WORK_BUDGET`, the route needs more than
/// `MAX_ROUTE_POINTS` points, or the finished path (as the `Vec2`s that would
/// be sent) is not clear under `first_blocking`.
pub fn route(
    lattice: &Lattice,
    start: &Vec2,
    dest: Pt,
    walls: &[&Wall],
    area: Option<(Pt, Pt)>,
) -> Option<Vec<Pt>> {
    if !(lattice.cell.is_finite() && lattice.cell >= 1.0 && lattice.offset.is_finite()) {
        return None;
    }
    let p0 = q_pt(start)?;
    let from = Pt::new(f64::from(start.x), f64::from(start.y));
    if !dest.is_finite() {
        return None;
    }
    let blockers = Blockers::new(walls);

    // The search area.
    let (mut min, mut max) = match area {
        Some(r) => r,
        None => {
            let mut b: Option<(Pt, Pt)> = None;
            for w in walls {
                let (Some(a), Some(c)) = (w.a.as_ref(), w.b.as_ref()) else {
                    continue;
                };
                if wall_segment(w).is_none() {
                    continue;
                }
                for v in [a, c] {
                    let p = Pt::new(f64::from(v.x), f64::from(v.y));
                    b = Some(match b {
                        None => (p, p),
                        Some((lo, hi)) => (
                            Pt::new(lo.x.min(p.x), lo.y.min(p.y)),
                            Pt::new(hi.x.max(p.x), hi.y.max(p.y)),
                        ),
                    });
                }
            }
            b.unwrap_or((from, from))
        }
    };
    for p in [from, dest] {
        min = Pt::new(min.x.min(p.x), min.y.min(p.y));
        max = Pt::new(max.x.max(p.x), max.y.max(p.y));
    }
    let o = lattice.offset;
    let xs = Axis::new(lattice, o.x, min.x, max.x)?;
    let ys = Axis::new(lattice, o.y, min.y, max.y)?;
    let (w, h) = (xs.len(), ys.len());
    if w.checked_mul(h)? > MAX_ROUTE_NODES {
        return None;
    }
    let node = |ix: usize, iy: usize| iy * w + ix;
    let point = |n: usize| -> Option<IPt> { Some((xs.ints[n % w]?, ys.ints[n / w]?)) };

    let source = node(
        xs.slot(lattice, from.x, o.x)?,
        ys.slot(lattice, from.y, o.y)?,
    );
    let target = node(
        xs.slot(lattice, dest.x, o.x)?,
        ys.slot(lattice, dest.y, o.y)?,
    );
    // The destination must be a node exactly, as it is what will be sent.
    let target_pt = Pt::new(xs.coords[target % w], ys.coords[target / w]);
    if crate::model::pt_to_vec2(target_pt) != crate::model::pt_to_vec2(dest) {
        return None;
    }
    let source_pt = point(source)?;
    point(target)?;

    // Each wall goes in the bucket of every square (named by its lowest
    // corner node) it may reach. A lattice step lies in the closed square of
    // its lower corner, so only that bucket's walls can block it.
    let mut work = 0usize;
    let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); w * h];
    for (k, &(i, _, _)) in blockers.walls.iter().enumerate() {
        let (Some(a), Some(b)) = (walls[i].a.as_ref(), walls[i].b.as_ref()) else {
            continue;
        };
        let (ax, bx) = (f64::from(a.x), f64::from(b.x));
        let (ay, by) = (f64::from(a.y), f64::from(b.y));
        let Some((x0, x1)) = xs.span(lattice, ax.min(bx), ax.max(bx), o.x) else {
            continue;
        };
        let Some((y0, y1)) = ys.span(lattice, ay.min(by), ay.max(by), o.y) else {
            continue;
        };
        work += (x1 - x0 + 1) * (y1 - y0 + 1);
        if work > ROUTE_WORK_BUDGET {
            return None;
        }
        for iy in y0..=y1 {
            for ix in x0..=x1 {
                buckets[node(ix, iy)].push(k as u32);
            }
        }
    }

    // The leg from the token to its own lattice node, when it is not on one.
    // It is the opening leg; every lattice step after it is an ordinary leg.
    let source_is_p0 = source_pt == p0;
    if !source_is_p0
        && blockers
            .leg(p0, source_pt, true, 0..blockers.walls.len())
            .is_some()
    {
        return None;
    }

    // A* from source to target.
    let (tx, ty) = (target % w, target / w);
    let estimate = |n: usize| octile((n % w).abs_diff(tx), (n / w).abs_diff(ty));
    let mut cost = vec![u32::MAX; w * h];
    let mut came: Vec<u32> = vec![u32::MAX; w * h];
    let mut closed = vec![false; w * h];
    let mut open: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
    cost[source] = 0;
    open.push(Reverse((estimate(source), source as u32)));
    let mut found = false;
    while let Some(Reverse((_, n))) = open.pop() {
        let n = n as usize;
        if closed[n] {
            continue;
        }
        closed[n] = true;
        if n == target {
            found = true;
            break;
        }
        let Some(here) = point(n) else { continue };
        let (nx, ny) = (n % w, n / w);
        for (dx, dy) in [
            (1i64, 0i64),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let (mx, my) = (nx as i64 + dx, ny as i64 + dy);
            if mx < 0 || my < 0 || mx >= w as i64 || my >= h as i64 {
                continue;
            }
            let m = node(mx as usize, my as usize);
            let step = if dx != 0 && dy != 0 {
                DIAGONAL_COST
            } else {
                STRAIGHT_COST
            };
            let g = cost[n].saturating_add(step);
            if closed[m] || g >= cost[m] {
                continue;
            }
            let Some(there) = point(m) else { continue };
            let square = node(nx.min(mx as usize), ny.min(my as usize));
            let candidates = &buckets[square];
            work += candidates.len() + 1;
            if work > ROUTE_WORK_BUDGET {
                return None;
            }
            let opening = source_is_p0 && n == source;
            if blockers
                .leg(here, there, opening, candidates.iter().map(|&k| k as usize))
                .is_some()
            {
                continue;
            }
            cost[m] = g;
            came[m] = n as u32;
            open.push(Reverse((g.saturating_add(estimate(m)), m as u32)));
        }
    }
    if !found {
        return None;
    }

    // Walk back, then keep only the nodes where the direction changes.
    let mut nodes = vec![target];
    let mut n = target;
    while n != source {
        n = came[n] as usize;
        if n >= w * h || nodes.len() > w * h {
            return None;
        }
        nodes.push(n);
    }
    nodes.reverse();
    let dir = |a: usize, b: usize| {
        (
            (b % w) as i64 - (a % w) as i64,
            (b / w) as i64 - (a / w) as i64,
        )
    };
    let mut kept: Vec<usize> = Vec::new();
    for (i, &n) in nodes.iter().enumerate() {
        let turn = i == 0 || i + 1 == nodes.len() || dir(nodes[i - 1], n) != dir(n, nodes[i + 1]);
        if turn {
            kept.push(n);
        }
    }
    if source_is_p0 {
        // The token is on the source node: the path starts with the next point.
        kept.retain(|&n| n != source);
    }
    if kept.is_empty() || kept.len() > MAX_ROUTE_POINTS {
        return None;
    }
    let out: Vec<Pt> = kept
        .iter()
        .map(|&n| Pt::new(xs.coords[n % w], ys.coords[n / w]))
        .collect();
    let sent: Vec<Vec2> = out.iter().map(|&p| crate::model::pt_to_vec2(p)).collect();
    first_blocking(Some(start), &sent, walls)
        .is_none()
        .then_some(out)
}
