//! Short spell and attack animations, played when an ability resolution
//! arrives live, and the ring a ping draws (#218). Pure: a `Resolution` plus token placements and the time
//! become effect instances (`plan`), and an instance plus a time become glow
//! quads in world space (`Instance::quads_at`). The model owns an `Effects`
//! and turns the quads into draw items. No browser, no GPU; tested natively.
//!
//! Privacy: an effect is placed only at tokens the caller can place. A token
//! the renderer never received (a hidden token, for a player) has no
//! placement, so it is skipped: a target it does not have gets nothing, and a
//! source it does not have gets no projectile (the effect plays on the target
//! alone, which gives nothing away).

use std::collections::{HashMap, HashSet, VecDeque};
use std::f64::consts::{PI, TAU};

use tt_contracts::v1::{DamageType, HitOutcome, Resolution, ResolutionState, TargetOutcome};

use crate::camera::Pt;
use crate::draw::{Color, GlowShape};

/// At most this many instances play at once; more are dropped, so a flood of
/// resolutions cannot hurt the frame rate.
pub const MAX_INSTANCES: usize = 32;
/// Resolution ids remembered so a repeated `ResolutionUpdated` never plays
/// twice.
const SEEN_CAP: usize = 512;
/// Delay between the targets of one resolution, so an area spell reads as one
/// rippling burst; the total spread is capped.
pub const STAGGER_MS: f64 = 70.0;
const MAX_STAGGER_MS: f64 = 420.0;
/// A hold also catches the effects of an event whose first effect began at
/// most this long ago (or has not begun). The host learns that dice are
/// coming only after the event that throws them has planned its effects, so
/// those effects are a few ms old when the hold arrives.
pub const HOLD_GRACE_MS: f64 = 250.0;
/// An event this much older (by the server clock, after allowing for skew and
/// latency) than the freshest one seen is history being replayed, not news.
pub const STALE_MS: f64 = 4000.0;
/// Source and target edges closer than this many cells: melee (a slash on the
/// target) instead of a projectile.
const MELEE_GAP_CELLS: f64 = 0.5;

const TRAVEL_MIN_MS: f64 = 220.0;
const TRAVEL_MAX_MS: f64 = 520.0;
const TRAVEL_MS_PER_CELL: f64 = 28.0;
const IMPACT_MS: f64 = 650.0;
const CRIT_IMPACT_MS: f64 = 900.0;
const SLASH_MS: f64 = 400.0;
/// The slash arc's radius, as a multiple of the target token's radius.
const SLASH_RADIUS_FACTOR: f64 = 1.7;
/// How fast the replay guard's base lag may rise toward recent lags: ms of
/// rise per ms of host time. The rise is credited only for the time between
/// two consecutive observations that were both stale-looking, so an idle gap
/// before a resume's replay burst moves nothing; a lasting shift of the lag
/// (hotspot, clock step) is absorbed in a few minutes of events.
const LAG_RISE_PER_MS: f64 = 0.02;
const AURA_MS: f64 = 900.0;
/// How long a ping's rings play.
pub const PING_MS: f64 = 1600.0;
/// The ping's quad radius in grid cells; its rings grow to about 0.9 of it.
pub const PING_RADIUS_CELLS: f64 = 1.6;
/// The second ring of a ping starts this fraction of `PING_MS` after the first.
const PING_SECOND_RING: f64 = 0.3;
const HEAL_MS: f64 = 1000.0;
const DROP_MS: f64 = 700.0;

const HEAL_GREEN: Color = [0.45, 1.0, 0.55, 1.0];
const HEAL_GOLD: Color = [1.0, 0.85, 0.35, 1.0];
const DROP_DARK: Color = [0.05, 0.0, 0.08, 1.0];
/// A damage type the renderer could not learn: soft white.
pub const UNKNOWN_COLOR: Color = [0.92, 0.92, 1.0, 1.0];

/// Bludgeoning, piercing and slashing.
pub const PHYSICAL_COLOR: Color = [1.0, 0.74, 0.28, 1.0];

/// Glow colour for a damage type (`DamageType` as i32; unknown values give
/// soft white).
pub fn damage_color(damage_type: i32) -> Color {
    match DamageType::try_from(damage_type) {
        Ok(DamageType::Fire) => [1.0, 0.52, 0.12, 1.0],
        Ok(DamageType::Cold) => [0.62, 0.86, 1.0, 1.0],
        Ok(DamageType::Lightning) => [0.86, 0.8, 1.0, 1.0],
        Ok(DamageType::Acid) => [0.45, 1.0, 0.22, 1.0],
        Ok(DamageType::Poison) => [0.62, 0.8, 0.18, 1.0],
        Ok(DamageType::Necrotic) => [0.6, 0.22, 0.85, 1.0],
        Ok(DamageType::Radiant) => [1.0, 0.93, 0.62, 1.0],
        Ok(DamageType::Thunder) => [0.35, 0.55, 1.0, 1.0],
        Ok(DamageType::Force) => [1.0, 0.3, 0.85, 1.0],
        Ok(DamageType::Psychic) => [1.0, 0.5, 0.75, 1.0],
        // Warm amber, not near-white: it stays visible over bright map art.
        Ok(DamageType::Bludgeoning | DamageType::Piercing | DamageType::Slashing) => PHYSICAL_COLOR,
        _ => UNKNOWN_COLOR,
    }
}

/// Where a token is, as the viewer sees it: centre and radius, world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub center: Pt,
    pub radius: f64,
}

/// What a target's outcome looked like, for the impact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Impact {
    Hit,
    Critical,
    Miss,
    /// Saved: a smaller, dimmer burst.
    Resisted,
}

impl Impact {
    fn of(outcome: i32) -> Impact {
        match HitOutcome::try_from(outcome) {
            Ok(HitOutcome::CriticalHit) => Impact::Critical,
            Ok(HitOutcome::Miss) => Impact::Miss,
            Ok(HitOutcome::SaveSucceeded) => Impact::Resisted,
            _ => Impact::Hit,
        }
    }
}

/// The kind of one playing effect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// A bolt from `from` to `to`, then the impact (none on a miss: the bolt
    /// flies past `to` and fades).
    Projectile { from: Pt, to: Pt, impact: Impact },
    /// A slash arc across the target, then the impact. `angle` is the
    /// direction from source to target (radians, y down).
    Melee { at: Pt, angle: f64, impact: Impact },
    /// A rising ring and sparkles: a self-buff or an effect with no distinct
    /// source.
    Aura { at: Pt },
    /// Green and gold sparkles rising.
    Heal { at: Pt },
    /// A short dark pulse: the target dropped to 0 HP.
    Drop { at: Pt },
    /// Someone pinged this spot: two rings in their colour grow from it and
    /// fade, over a soft dot.
    Ping { at: Pt },
}

/// One effect on one target.
#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub kind: Kind,
    /// Milliseconds on the host clock when it starts (may be in the future,
    /// for staggered and follow-up effects).
    pub start_ms: f64,
    pub duration_ms: f64,
    /// World radius of the target token (sizes scale with it).
    pub radius: f64,
    /// World size of one grid cell.
    pub cell: f64,
    pub color: Color,
    /// `seq` of the event that started it, so an undo can cancel it before
    /// it begins.
    pub seq: u64,
    /// Set while the effects are held back: the host time the hold counts
    /// from (when it was planned while held, or its event's first start when
    /// a hold caught it). It is not drawn, and on release it starts that much
    /// later than planned, so its stagger and follow-ups keep their spacing.
    pub held_from: Option<f64>,
}

/// One glow quad, in world space. `half_len` runs along `angle`; for round
/// shapes it equals `half_width`. `color` alpha is the quad's opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub shape: GlowShape,
    pub center: Pt,
    pub half_len: f64,
    pub half_width: f64,
    pub angle: f64,
    pub color: Color,
    pub param: f32,
    /// Added to what is beneath (light), or drawn over it (the dark pulse).
    pub additive: bool,
}

/// The inputs `plan` needs from the scene.
pub struct PlanInput<'a> {
    /// Placement of a token the viewer may see on the current view, or None.
    pub place: &'a dyn Fn(&str) -> Option<Placement>,
    /// Damage type of the source's ability step `step_index` from its sheet,
    /// when the viewer has the sheet; None otherwise.
    pub sheet_type: &'a dyn Fn(u32) -> Option<i32>,
    pub cell: f64,
    pub now_ms: f64,
    pub seq: u64,
}

/// The effects for one finished resolution. Targets the input cannot place
/// are skipped; an unplaceable source means no projectile.
pub fn plan(res: &Resolution, input: &PlanInput) -> Vec<Instance> {
    let cell = if input.cell.is_finite() && input.cell > 0.0 {
        input.cell
    } else {
        1.0
    };
    let source = (!res.source_token_id.is_empty())
        .then(|| (input.place)(&res.source_token_id))
        .flatten();
    let mut out = Vec::new();
    let mut index = 0usize;
    for o in &res.outcomes {
        let Some(target) = (input.place)(&o.token_id) else {
            continue;
        };
        let start = input.now_ms + (index as f64 * STAGGER_MS).min(MAX_STAGGER_MS);
        index += 1;
        let base = Instance {
            kind: Kind::Aura { at: target.center },
            start_ms: start,
            duration_ms: AURA_MS,
            radius: target.radius.max(cell * 0.25),
            cell,
            color: color_of(o, input),
            seq: input.seq,
            held_from: None,
        };
        let healing_only = o.healing > 0 && o.damage.is_empty() && o.damage_rolls.is_empty();
        let distinct = source.filter(|_| o.token_id != res.source_token_id);
        // When the hit lands, for the follow-ups.
        let mut landed = start;
        if healing_only {
            // Healing is shown by the sparkles alone.
        } else if let Some(src) = distinct {
            let impact = Impact::of(o.outcome);
            let (dx, dy) = (
                target.center.x - src.center.x,
                target.center.y - src.center.y,
            );
            let dist = (dx * dx + dy * dy).sqrt();
            let gap = dist - src.radius - target.radius;
            if gap <= MELEE_GAP_CELLS * cell {
                let angle = if dist > 1e-6 { dy.atan2(dx) } else { 0.0 };
                landed = start + SLASH_MS;
                out.push(Instance {
                    kind: Kind::Melee {
                        at: target.center,
                        angle,
                        impact,
                    },
                    duration_ms: SLASH_MS + impact_ms(impact),
                    ..base.clone()
                });
            } else {
                let travel = travel_ms(dist / cell);
                landed = start + travel;
                out.push(Instance {
                    kind: Kind::Projectile {
                        from: src.center,
                        to: target.center,
                        impact,
                    },
                    duration_ms: travel + impact_ms(impact),
                    ..base.clone()
                });
            }
        } else {
            out.push(base.clone());
        }
        if o.healing > 0 {
            out.push(Instance {
                kind: Kind::Heal { at: target.center },
                start_ms: landed,
                duration_ms: HEAL_MS,
                color: HEAL_GREEN,
                ..base.clone()
            });
        }
        if o.dropped_to_zero {
            out.push(Instance {
                kind: Kind::Drop { at: target.center },
                start_ms: landed,
                duration_ms: DROP_MS,
                color: DROP_DARK,
                ..base
            });
        }
    }
    out
}

/// The colour for one outcome: the applied damage's type when the viewer got
/// it, else the source sheet's type for that step, else soft white.
fn color_of(o: &TargetOutcome, input: &PlanInput) -> Color {
    let known = |t: &i32| *t != DamageType::Unspecified as i32;
    let ty = o
        .damage
        .iter()
        .map(|d| d.r#type)
        .find(known)
        .or_else(|| (input.sheet_type)(o.step_index).filter(known));
    ty.map_or(UNKNOWN_COLOR, damage_color)
}

fn travel_ms(cells: f64) -> f64 {
    let ms = TRAVEL_MIN_MS + cells.max(0.0) * TRAVEL_MS_PER_CELL;
    if ms.is_finite() {
        ms.clamp(TRAVEL_MIN_MS, TRAVEL_MAX_MS)
    } else {
        TRAVEL_MAX_MS
    }
}

fn impact_ms(impact: Impact) -> f64 {
    match impact {
        Impact::Critical => CRIT_IMPACT_MS,
        // The miss still needs time to fly on and fade.
        _ => IMPACT_MS,
    }
}

fn lerp(a: Pt, b: Pt, t: f64) -> Pt {
    Pt::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
}

fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

fn with_alpha(c: Color, a: f64) -> Color {
    [
        c[0],
        c[1],
        c[2],
        (f64::from(c[3]) * a.clamp(0.0, 1.0)) as f32,
    ]
}

/// Mix towards white, for hot cores.
fn whiter(c: Color, k: f32) -> Color {
    [
        c[0] + (1.0 - c[0]) * k,
        c[1] + (1.0 - c[1]) * k,
        c[2] + (1.0 - c[2]) * k,
        c[3],
    ]
}

fn glow(center: Pt, r: f64, color: Color) -> Quad {
    Quad {
        shape: GlowShape::Glow,
        center,
        half_len: r,
        half_width: r,
        angle: 0.0,
        color,
        param: 0.0,
        additive: true,
    }
}

impl Instance {
    pub fn end_ms(&self) -> f64 {
        self.start_ms + self.duration_ms
    }

    /// The quads for this instance at `now_ms` (none before it starts or
    /// after it ends).
    pub fn quads_at(&self, now_ms: f64) -> Vec<Quad> {
        let u = now_ms - self.start_ms;
        let mut q = Vec::new();
        if !(0.0..self.duration_ms).contains(&u) {
            return q;
        }
        let cell = self.cell;
        match self.kind {
            Kind::Projectile { from, to, impact } => {
                let travel = self.duration_ms - impact_ms(impact);
                let dx = to.x - from.x;
                let dy = to.y - from.y;
                let dist = (dx * dx + dy * dy).sqrt().max(1e-6);
                let (ux, uy) = (dx / dist, dy / dist);
                let width = cell * 0.11;
                if impact == Impact::Miss {
                    // Aim a little aside and fly past, fading over the second half.
                    let aside = Pt::new(
                        to.x - uy * self.radius * 0.9 + ux * cell * 1.2,
                        to.y + ux * self.radius * 0.9 + uy * cell * 1.2,
                    );
                    let p = (u / self.duration_ms).clamp(0.0, 1.0);
                    let fade = 1.0 - ((p - 0.5) / 0.5).clamp(0.0, 1.0);
                    push_bolt(&mut q, from, aside, p, width, self.color, fade);
                    return q;
                }
                if u < travel {
                    let p = u / travel.max(1.0);
                    push_bolt(&mut q, from, to, p, width, self.color, 1.0);
                } else {
                    push_impact(&mut q, to, (u - travel) / impact_ms(impact), self, impact);
                }
            }
            Kind::Melee { at, angle, impact } => {
                let v = u / SLASH_MS;
                if u < SLASH_MS || impact == Impact::Miss {
                    let dim = if impact == Impact::Miss { 0.55 } else { 1.0 };
                    let fade = if u < SLASH_MS {
                        1.0
                    } else {
                        1.0 - (u - SLASH_MS) / (self.duration_ms - SLASH_MS).max(1.0)
                    };
                    let r = self.radius * SLASH_RADIUS_FACTOR;
                    // A hot core under the arc makes the strike brighter.
                    q.push(glow(
                        at,
                        r * 0.45,
                        with_alpha(whiter(self.color, 0.6), dim * fade * 0.8),
                    ));
                    q.push(Quad {
                        shape: GlowShape::Arc,
                        center: at,
                        half_len: r,
                        half_width: r,
                        // The arc sweeps across the line of attack.
                        angle: angle + PI * 0.5,
                        color: with_alpha(whiter(self.color, 0.25), dim * fade),
                        param: v.clamp(0.0, 1.0) as f32,
                        additive: true,
                    });
                } else {
                    let impact_t = (u - SLASH_MS) / (self.duration_ms - SLASH_MS).max(1.0);
                    push_impact(&mut q, at, impact_t, self, impact);
                }
            }
            Kind::Aura { at } => {
                let v = u / self.duration_ms;
                let fade = 1.0 - v;
                q.push(Quad {
                    shape: GlowShape::Ring,
                    center: Pt::new(at.x, at.y - self.radius * 0.3 * v),
                    half_len: self.radius * 1.3,
                    half_width: self.radius * 1.3,
                    angle: 0.0,
                    color: with_alpha(self.color, fade * 0.9),
                    param: (0.35 + 0.6 * ease_out(v)) as f32,
                    additive: true,
                });
                q.push(glow(
                    at,
                    self.radius * 1.1,
                    with_alpha(self.color, fade * 0.35),
                ));
                push_sparkles(&mut q, at, v, self.radius, 6, |_| self.color, cell);
            }
            Kind::Heal { at } => {
                let v = u / self.duration_ms;
                q.push(glow(
                    at,
                    self.radius * 1.2,
                    with_alpha(HEAL_GREEN, (1.0 - v) * 0.35),
                ));
                push_sparkles(
                    &mut q,
                    at,
                    v,
                    self.radius,
                    8,
                    |i| if i % 2 == 0 { HEAL_GREEN } else { HEAL_GOLD },
                    cell,
                );
            }
            Kind::Drop { at } => {
                let v = u / self.duration_ms;
                q.push(Quad {
                    additive: false,
                    ..glow(
                        at,
                        self.radius * (1.0 + 0.5 * v),
                        with_alpha(DROP_DARK, 0.8 * (PI * v).sin()),
                    )
                });
            }
            Kind::Ping { at } => {
                let v = u / self.duration_ms;
                // Drawn over the map, not added to it, so the pinger's colour
                // reads true on bright map art.
                q.push(Quad {
                    additive: false,
                    ..glow(at, cell * 0.3, with_alpha(self.color, 0.8 * (1.0 - v)))
                });
                for lag in [0.0, PING_SECOND_RING] {
                    let w = (v - lag) / (1.0 - lag);
                    if w < 0.0 {
                        continue;
                    }
                    q.push(Quad {
                        shape: GlowShape::Ring,
                        center: at,
                        half_len: self.radius,
                        half_width: self.radius,
                        angle: 0.0,
                        color: with_alpha(self.color, 0.95 * (1.0 - w)),
                        param: (0.12 + 0.78 * ease_out(w)) as f32,
                        additive: false,
                    });
                }
            }
        }
        q
    }
}

/// A streak whose head is `p` of the way from `from` to `to`, with a short
/// tail and a bright head.
fn push_bolt(q: &mut Vec<Quad>, from: Pt, to: Pt, p: f64, width: f64, color: Color, alpha: f64) {
    let p = p.clamp(0.0, 1.0);
    let head = lerp(from, to, p);
    let tail = lerp(from, to, (p - 0.3).max(0.0));
    let (dx, dy) = (head.x - tail.x, head.y - tail.y);
    let len = (dx * dx + dy * dy).sqrt();
    let angle = if len > 1e-6 {
        dy.atan2(dx)
    } else {
        (to.y - from.y).atan2(to.x - from.x)
    };
    q.push(Quad {
        shape: GlowShape::Streak,
        center: lerp(tail, head, 0.5),
        half_len: len * 0.5 + width,
        half_width: width,
        angle,
        color: with_alpha(color, 0.95 * alpha),
        param: 0.0,
        additive: true,
    });
    q.push(glow(
        head,
        width * 2.4,
        with_alpha(whiter(color, 0.5), alpha),
    ));
}

/// The burst where a hit lands; `v` runs 0..1 over the impact.
fn push_impact(q: &mut Vec<Quad>, at: Pt, v: f64, inst: &Instance, impact: Impact) {
    let v = v.clamp(0.0, 1.0);
    let (scale, dim) = match impact {
        Impact::Critical => (2.0, 1.0),
        Impact::Resisted => (0.6, 0.55),
        Impact::Hit | Impact::Miss => (1.35, 1.0),
    };
    let r = inst.radius.max(inst.cell * 0.3) * scale;
    let fade = (1.0 - v).powf(1.5) * dim;
    q.push(glow(
        at,
        r * (0.45 + 0.85 * ease_out(v)),
        with_alpha(inst.color, fade),
    ));
    if v < 0.35 {
        q.push(glow(
            at,
            r * 0.5,
            with_alpha(whiter(inst.color, 0.7), dim * (1.0 - v / 0.35)),
        ));
    }
    // Sparks thrown outward.
    let sparks = if impact == Impact::Resisted { 4 } else { 6 };
    for i in 0..sparks {
        let a = TAU * f64::from(i) / f64::from(sparks) + 0.4;
        let d = r * (0.3 + 0.9 * ease_out(v));
        let c = Pt::new(at.x + a.cos() * d, at.y + a.sin() * d);
        q.push(glow(
            c,
            inst.cell * 0.08,
            with_alpha(whiter(inst.color, 0.4), fade),
        ));
    }
    if impact == Impact::Critical {
        q.push(Quad {
            shape: GlowShape::Ring,
            center: at,
            half_len: r * 1.3,
            half_width: r * 1.3,
            angle: 0.0,
            color: with_alpha(whiter(inst.color, 0.3), (1.0 - v) * 0.9),
            param: (0.3 + 0.65 * ease_out(v)) as f32,
            additive: true,
        });
    }
}

/// `n` small glows rising over the token, staggered; `v` runs 0..1.
fn push_sparkles(
    q: &mut Vec<Quad>,
    at: Pt,
    v: f64,
    radius: f64,
    n: u32,
    color: impl Fn(u32) -> Color,
    cell: f64,
) {
    for i in 0..n {
        let phase = f64::from(i) / f64::from(n);
        let local = (v * 1.4 - phase * 0.4).clamp(0.0, 1.0);
        if local <= 0.0 || local >= 1.0 {
            continue;
        }
        // Spread across the token by a fixed scatter, not randomness, so a
        // frame is reproducible.
        let x = at.x + radius * 0.75 * ((f64::from(i) * 2.399).sin());
        let y = at.y + radius * 0.4 - radius * 1.5 * local;
        let alpha = (PI * local).sin();
        q.push(glow(
            Pt::new(x, y),
            cell * 0.12,
            with_alpha(color(i), alpha),
        ));
    }
}

/// The playing effects plus what is needed to start each resolution once.
pub struct Effects {
    instances: Vec<Instance>,
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
    enabled: bool,
    /// Effects planned now wait (do not draw) until released.
    held: bool,
    /// Smallest (host clock - server `at_ms`) seen: clock skew plus the best
    /// latency, so `lag - min_lag` is how late an event is.
    min_lag: Option<f64>,
    /// Host time of the last observation whose lag was stale-looking (more
    /// than `STALE_MS` above the base); None when the last one was in range.
    /// The base rises only over the time between two such observations.
    elevated_at: Option<f64>,
}

impl Default for Effects {
    fn default() -> Self {
        Effects {
            instances: Vec::new(),
            seen: HashSet::new(),
            seen_order: VecDeque::new(),
            enabled: true,
            held: false,
            min_lag: None,
            elevated_at: None,
        }
    }
}

impl Effects {
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Turn effects on or off (off for reduced motion). Off also stops the
    /// ones playing.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.instances.clear();
        }
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// Hold effects back, or release them. While held, an effect that is
    /// planned waits instead of playing (the host shows something else, such
    /// as 3D dice, over the map). A hold also catches the effects already
    /// planned for an event whose first effect has not begun or began at most
    /// `HOLD_GRACE_MS` ago, since the host raises the hold just after the
    /// event that throws the dice; an event whose effects are well under way
    /// carries on, follow-ups included. On release the waiting ones start, an
    /// event's first effect at the release time and the rest keeping their
    /// spacing. A Snapshot or an undo still drops waiting effects, and the cap
    /// still applies.
    pub fn set_held(&mut self, held: bool, now_ms: f64) {
        if self.held == held {
            return;
        }
        self.held = held;
        if !now_ms.is_finite() {
            return;
        }
        if held {
            // The first start of each event's effects that are not held yet.
            let mut first: HashMap<u64, f64> = HashMap::new();
            for inst in self.instances.iter().filter(|i| i.held_from.is_none()) {
                first
                    .entry(inst.seq)
                    .and_modify(|s| *s = s.min(inst.start_ms))
                    .or_insert(inst.start_ms);
            }
            for inst in &mut self.instances {
                if inst.held_from.is_some() {
                    continue;
                }
                let Some(&start) = first.get(&inst.seq) else {
                    continue;
                };
                if now_ms - start <= HOLD_GRACE_MS {
                    inst.held_from = Some(start);
                }
            }
            return;
        }
        for inst in &mut self.instances {
            if let Some(from) = inst.held_from.take() {
                inst.start_ms += (now_ms - from).max(0.0);
            }
        }
    }

    /// Note an event's server time. Returns true if it is live, false if it
    /// is much older than the freshest seen (a replay). An event without a
    /// time counts as live.
    pub fn observe(&mut self, at_ms: i64, now_ms: f64) -> bool {
        if at_ms <= 0 || !now_ms.is_finite() {
            return true;
        }
        let lag = now_ms - at_ms as f64;
        // The base lag drops at once to a smaller lag and rises only slowly
        // toward a larger one, so a lasting change of lag (a clock step, a
        // slow link) stops looking like a replay after a while. The rise is
        // credited only while lags stay high: the gap before the first high
        // observation (a quiet spell, then a resume burst) earns nothing.
        let min = match self.min_lag {
            Some(m) if lag > m && lag - m > STALE_MS => {
                let credit = self.elevated_at.map_or(0.0, |t| (now_ms - t).max(0.0));
                let risen = (m + credit * LAG_RISE_PER_MS).min(lag);
                self.elevated_at = (lag - risen > STALE_MS).then_some(now_ms);
                risen
            }
            Some(m) if lag > m => {
                self.elevated_at = None;
                m
            }
            _ => {
                self.elevated_at = None;
                lag
            }
        };
        self.min_lag = Some(min);
        lag - min <= STALE_MS
    }

    /// Start the effects for `res` if it is finished and has not been seen.
    /// `live` false (a replay) records it without playing.
    pub fn on_resolution(&mut self, res: &Resolution, live: bool, input: &PlanInput) {
        if res.state != ResolutionState::Done as i32 || res.resolution_id.is_empty() {
            return;
        }
        if !self.seen.insert(res.resolution_id.clone()) {
            return;
        }
        self.seen_order.push_back(res.resolution_id.clone());
        if self.seen_order.len() > SEEN_CAP {
            if let Some(old) = self.seen_order.pop_front() {
                self.seen.remove(&old);
            }
        }
        if !live || !self.enabled {
            return;
        }
        for mut inst in plan(res, input) {
            if self.instances.len() >= MAX_INSTANCES {
                break;
            }
            if self.held {
                inst.held_from = Some(input.now_ms);
            }
            self.instances.push(inst);
        }
    }

    /// Someone pinged `at` (world units): play the ping's rings in `color`,
    /// sized from the grid `cell`. `live` false (a replayed or already seen
    /// event) plays nothing, as does a disabled `Effects` (reduced motion). A
    /// hold and the cap apply as to any effect.
    pub fn on_ping(&mut self, at: Pt, color: Color, cell: f64, now_ms: f64, seq: u64, live: bool) {
        if !live || !self.enabled || !now_ms.is_finite() || !at.is_finite() {
            return;
        }
        if self.instances.len() >= MAX_INSTANCES {
            return;
        }
        let cell = if cell.is_finite() && cell > 0.0 {
            cell
        } else {
            1.0
        };
        self.instances.push(Instance {
            kind: Kind::Ping { at },
            start_ms: now_ms,
            duration_ms: PING_MS,
            radius: cell * PING_RADIUS_CELLS,
            cell,
            color,
            seq,
            held_from: self.held.then_some(now_ms),
        });
    }

    /// The event `seq` was undone: drop its effects that have not begun.
    /// Ones already playing finish.
    pub fn on_undone(&mut self, seq: u64, now_ms: f64) {
        self.instances
            .retain(|i| i.seq != seq || (i.held_from.is_none() && i.start_ms <= now_ms));
    }

    /// Drop finished effects. Call once per frame.
    pub fn prune(&mut self, now_ms: f64) {
        self.instances
            .retain(|i| i.held_from.is_some() || i.end_ms() > now_ms);
    }

    /// Stop everything playing (a new snapshot). What was seen stays seen.
    pub fn clear(&mut self) {
        self.instances.clear();
    }

    /// Forget the lag base (a new snapshot): the next live event sets it
    /// again, so a clock step or a slower link cannot silence effects.
    pub fn reset_lag(&mut self) {
        self.min_lag = None;
        self.elevated_at = None;
    }

    /// Is anything playing or waiting to start? The host keeps drawing frames
    /// while this is true.
    pub fn is_active(&self) -> bool {
        !self.instances.is_empty()
    }

    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// Every quad to draw at `now_ms`, in start order.
    pub fn quads_at(&self, now_ms: f64) -> Vec<Quad> {
        self.instances
            .iter()
            .filter(|i| i.held_from.is_none())
            .flat_map(|i| i.quads_at(now_ms))
            .collect()
    }
}

#[cfg(test)]
mod tests;
