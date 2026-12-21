//! The pure scene model: the client's view of the world, built from decoded
//! `Snapshot`s and `Event`s, plus camera, hit-testing, drag logic and the
//! per-frame draw list. No browser and no GPU here, so all of it is tested
//! natively. Nothing in this file may panic on any input.
//!
//! Units (see README): positions, grid sizes and map sizes are scene units
//! (pixels of the source map image). `Token.position` is the token's CENTRE.
//! A token is a disc of diameter `cells * Grid.cell_size`, with `cells` from
//! its `CreatureSize`. Pointer input is in CSS pixels relative to the canvas.

use std::collections::{HashMap, HashSet};

use prost::Message as _;
use tt_contracts::v1::{
    client_message, effect_step, event, intent, server_message, ClientMessage, Creature,
    CreatureSize, Event, GridKind, HealthState, Intent, Level, MoveTokenIntent, PingIntent,
    Resolution, Role, Scene, ServerMessage, Snapshot, Token, Vec2, Wall, WallKind,
};

use crate::camera::{clamp_coord, Camera, Pt};
use crate::draw::{color_for_id, DrawItem, DrawList};
use crate::effects::{Effects, Placement, PlanInput};
use crate::walls::{self, Lattice};

/// Cell size used when a scene's grid size is missing or nonsense.
pub const DEFAULT_CELL: f64 = 70.0;
/// A move preview that the server has not answered within this long is dropped.
pub const PENDING_TIMEOUT_MS: f64 = 5000.0;
/// Most unanswered keyboard steps one token may have in flight; further steps
/// are ignored until the server catches up.
pub const MAX_PENDING_STEPS: usize = 12;
/// Most grid cells one `nudge_selected` call may move along an axis.
pub const MAX_NUDGE_CELLS: i32 = 16;
/// Pointer travel (CSS px) before a press on a token becomes a drag.
pub const DRAG_THRESHOLD_PX: f64 = 3.0;
/// Pointer travel (CSS px) a press on a token may wander while picking and still
/// count as a click. Wider than `DRAG_THRESHOLD_PX` because a finger tap moves
/// more than a mouse click; the map does not move until this is exceeded.
pub const PICK_SLOP_PX: f64 = 8.0;
/// A primary press held this long (host clock ms, read at `set_time`) without
/// wandering `PICK_SLOP_PX` pings the spot (#218).
pub const HOLD_MS: f64 = 500.0;
/// A ping is only sent for a spot within this many scene units of the origin:
/// the server refuses anything further as `bad_coordinate`.
const MAX_PING_COORD: f64 = 1.0e6;
/// Below this cell size on screen the grid is not drawn at all.
pub const MIN_GRID_CELL_PX: f64 = 6.0;
/// At or above this cell size on screen the grid is fully opaque.
pub const FULL_GRID_CELL_PX: f64 = 14.0;
/// Hard cap on grid lines per frame; over it the grid is skipped.
pub const MAX_GRID_LINES: usize = 1500;
/// Tokens are always at least this big (screen px radius) to hit-test.
pub const MIN_HIT_RADIUS_PX: f64 = 8.0;
/// Ring colour for a token the host has marked as picked: cyan, so it cannot be
/// mistaken for the yellow selection ring.
const HIGHLIGHT_COLOR: [f32; 4] = [0.3, 0.85, 1.0, 1.0];
/// The thin outline every token has, and the health rings that replace it.
/// Drawn from `Token.health_state` only, never from HP numbers, so every
/// viewer sees the same ring (ADR 0006).
const OUTLINE_COLOR: [f32; 4] = [0.0, 0.0, 0.0, 0.6];
const BLOODIED_COLOR: [f32; 4] = [1.0, 0.55, 0.1, 1.0];
const NEAR_DEATH_COLOR: [f32; 4] = [0.9, 0.12, 0.12, 1.0];
const DOWN_COLOR: [f32; 4] = [0.55, 0.55, 0.58, 1.0];
/// A downed token's disc is drawn at this fraction of its opacity.
const DOWN_FADE: f32 = 0.45;
/// The condition marker: a small disc at the token's upper right edge.
const CONDITION_MARKER_COLOR: [f32; 4] = [0.78, 0.42, 1.0, 1.0];
/// Screen radius of the condition marker, fixed so it stays visible on a
/// phone at any zoom.
pub const CONDITION_MARKER_PX: f32 = 6.0;
const BACKGROUND: [f32; 4] = [0.09, 0.09, 0.11, 1.0];
const PLACEHOLDER: [f32; 4] = [0.15, 0.16, 0.19, 1.0];
const PLACEHOLDER_FAILED: [f32; 4] = [0.26, 0.12, 0.12, 1.0];
const MAX_URL_LEN: usize = 2048;
/// Longest label text asked for (characters). Longer names are cut here, before
/// the host shortens them further to fit its maximum width.
const MAX_LABEL_CHARS: usize = 120;
/// Gap (screen px) between a token's edge and the top of its name label.
pub const LABEL_GAP_PX: f32 = 3.0;
/// A label is hidden when its token's on-screen diameter is below this (px).
pub const LABEL_MIN_TOKEN_PX: f64 = 20.0;
/// A label may be this many times its token's on-screen diameter wide, within
/// `LABEL_MIN_WIDTH_PX..=LABEL_MAX_WIDTH_PX`, rounded down to `LABEL_WIDTH_STEP_PX`.
const LABEL_WIDTH_FACTOR: f64 = 1.25;
pub const LABEL_MIN_WIDTH_PX: u32 = 40;
pub const LABEL_MAX_WIDTH_PX: u32 = 140;
pub const LABEL_WIDTH_STEP_PX: u32 = 20;
/// Prefix of a label's image key. A key is never a fetchable URL: the first
/// colon comes before any slash, so `loadable_url` refuses it.
const LABEL_KEY_PREFIX: &str = "label:";
/// Most walls of one level the renderer keeps, draws and checks moves
/// against (ADR 0021). The server caps a scene at 500; only an unvalidated
/// seed holds more, and the server still enforces the rest.
pub const MAX_WALLS_KEPT: usize = 2000;
/// Wall line widths on screen (CSS px), fixed so walls read at any zoom.
pub const WALL_WIDTH_PX: f32 = 3.0;
pub const DOOR_WIDTH_PX: f32 = 4.0;
/// Radius (CSS px) of the mark at a door's midpoint: a filled disc while the
/// door is closed, a ring while it is open.
pub const DOOR_MARK_PX: f32 = 5.0;
/// Players see plain walls (every kind but doors) at this fraction of full
/// strength, because the map art already shows them. Doors, and everything
/// the GM sees, are at full strength (ADR 0021 section 10).
pub const PLAYER_WALL_STRENGTH: f32 = 0.5;
const WALL_COLOR: [f32; 4] = [1.0, 0.6, 0.15, 1.0];
const WINDOW_COLOR: [f32; 4] = [0.45, 0.8, 1.0, 1.0];
const TERRAIN_COLOR: [f32; 4] = [0.6, 0.85, 0.35, 1.0];
const DOOR_CLOSED_COLOR: [f32; 4] = [0.95, 0.25, 0.2, 1.0];
const DOOR_OPEN_COLOR: [f32; 4] = [0.35, 0.9, 0.45, 1.0];
/// The route a player's drag would send, drawn under the dragged token.
const ROUTE_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 0.6];
pub const ROUTE_WIDTH_PX: f32 = 3.0;
/// The drop ring while dragging: white, or red when the renderer's own check
/// finds the drop blocked by a wall and no route round it.
const DROP_RING_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 0.7];
const DROP_RING_BLOCKED_COLOR: [f32; 4] = [1.0, 0.2, 0.15, 0.95];

/// Load state of an image the model wants drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImageState {
    Pending,
    Ready { width: u32, height: u32 },
    Failed,
}

/// A name label the host should render to a bitmap: `key` is the image key to
/// upload it under, `text` the name, `dpr` the device pixel ratio it is for and
/// `max_width` the widest it may be, in CSS px (the text is ellipsized to fit).
#[derive(Clone, Debug, PartialEq)]
pub struct LabelRequest {
    pub key: String,
    pub text: String,
    pub dpr: f64,
    pub max_width: u32,
}

/// The server refused an intent.
#[derive(Clone, Debug, PartialEq)]
pub struct Rejection {
    pub client_intent_id: String,
    pub code: String,
    pub message: String,
}

/// What `apply_server_message` did, for the host to react to.
#[derive(Clone, Debug, PartialEq)]
pub enum Applied {
    Snapshot,
    Event,
    Rejected(Rejection),
    /// A message kind this renderer does not use (e.g. a media token).
    Ignored,
}

/// The grid as the model uses it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridInfo {
    pub cell: f64,
    pub offset: Pt,
    /// True for a square grid (the only kind drawn and snapped to).
    pub square: bool,
}

#[derive(Clone, Debug)]
struct Pending {
    client_intent_id: String,
    token_id: String,
    dest: Pt,
    sent_ms: f64,
}

/// What a drop at `dest` would send, worked out once per snapped cell while a
/// token is dragged (ADR 0021 section 5).
#[derive(Clone, Debug, PartialEq)]
struct DropPlan {
    /// What the plan was made for: the token's stored position, the snapped
    /// destination and `Model::walls_rev`. Any change makes it stale.
    from: Option<Vec2>,
    dest: Pt,
    walls_rev: u64,
    /// The path to send: a route round the walls, or just `[dest]`.
    path: Vec<Pt>,
    /// The renderer's own check finds `[dest]` blocked and no route exists.
    /// The drop still sends `[dest]` and the server decides.
    blocked: bool,
}

#[derive(Clone, Debug)]
enum Interaction {
    Idle,
    Pan {
        last: Pt,
    },
    Drag {
        token_id: String,
        /// Token centre minus pointer position, in world units.
        grab_offset: Pt,
        start_screen: Pt,
        preview: Pt,
        moved: bool,
        /// Made in `pointer_move` when the snapped cell changes.
        plan: Option<DropPlan>,
    },
    /// Button 0 went down on a token while picking. A release here (with the
    /// pointer still under `PICK_SLOP_PX` from the press) picks the token; travel
    /// past the slop turns the press into a plain `Pan`. The camera stays put
    /// until then.
    PickPress {
        token_id: String,
        start_screen: Pt,
    },
}

/// A primary press that may become a ping (#218): it started on empty ground,
/// on a token the viewer may not move, or on one the viewer may move that has
/// not been dragged, and picking was off.
#[derive(Clone, Debug)]
struct Hold {
    start_screen: Pt,
    /// The spot pressed, in world units.
    world: Pt,
    start_ms: f64,
    level_id: String,
    /// The selection before the press, put back when the hold becomes a ping:
    /// a ping is not a click, so it neither selects nor clears.
    selected_before: Option<String>,
}

/// The client's whole view of one campaign.
pub struct Model {
    user_id: String,
    role: i32,
    scenes: Vec<Scene>,
    active_scene_id: String,
    tokens: Vec<Token>,
    last_seq: u64,
    camera: Camera,
    needs_fit: bool,
    images: HashMap<String, ImageState>,
    /// Name-label bitmaps by key (see `label_key`); kept apart from `images` so
    /// labels can never be mistaken for fetches.
    labels: HashMap<String, ImageState>,
    /// Creature id -> name, from snapshots and `CreatureUpserted`.
    creature_names: HashMap<String, String>,
    /// Creature id -> ability id -> the first damage type of each step (0 for
    /// a step without damage), from the sheets this viewer received. Colours
    /// effects when a resolution's applied damage is withheld.
    ability_types: HashMap<String, HashMap<String, Vec<i32>>>,
    /// Spell and attack animations playing (see `effects`).
    effects: Effects,
    /// The host clock (ms) as of the last `set_time`. Never goes backwards.
    clock_ms: f64,
    /// Device pixel ratio, for label bitmap sizes. Always finite and positive.
    dpr: f64,
    selected: Option<String>,
    interaction: Interaction,
    pending: Vec<Pending>,
    nonce: u64,
    next_intent: u64,
    last_rejection: Option<Rejection>,
    /// Host-owned: clicks on tokens are picks, not selects or drags.
    picking: bool,
    /// Host-owned: tokens marked as picked (ring drawn). Never holds "".
    highlights: HashSet<String>,
    /// Picks made by the user, waiting for the host to take them.
    picks: Vec<String>,
    /// A press that becomes a ping if it is held `HOLD_MS` (see `set_time`).
    hold: Option<Hold>,
    /// Encoded intents made outside a pointer call (a held press turning into a
    /// ping at `set_time`), waiting for the host to take them.
    outgoing: Vec<Vec<u8>>,
    /// Bumped whenever the scenes (and so the walls) may have changed, so a
    /// drag's `DropPlan` is made again.
    walls_rev: u64,
}

impl Model {
    /// `nonce` makes client intent ids unique across page loads; the host
    /// passes something random.
    pub fn new(nonce: u64) -> Self {
        Model {
            user_id: String::new(),
            role: Role::Unspecified as i32,
            scenes: Vec::new(),
            active_scene_id: String::new(),
            tokens: Vec::new(),
            last_seq: 0,
            camera: Camera::default(),
            needs_fit: false,
            images: HashMap::new(),
            labels: HashMap::new(),
            creature_names: HashMap::new(),
            ability_types: HashMap::new(),
            effects: Effects::default(),
            clock_ms: 0.0,
            dpr: 1.0,
            selected: None,
            interaction: Interaction::Idle,
            pending: Vec::new(),
            nonce,
            next_intent: 0,
            last_rejection: None,
            picking: false,
            highlights: HashSet::new(),
            picks: Vec::new(),
            hold: None,
            outgoing: Vec::new(),
            walls_rev: 0,
        }
    }

    // ------------------------------------------------------------ state in

    /// Decode a whole `ServerMessage` and apply it. Bad bytes are an error and
    /// leave the model untouched.
    pub fn apply_server_message(&mut self, bytes: &[u8]) -> Result<Applied, prost::DecodeError> {
        let msg = ServerMessage::decode(bytes)?;
        Ok(match msg.kind {
            Some(server_message::Kind::Snapshot(s)) => {
                self.apply_snapshot(s);
                Applied::Snapshot
            }
            Some(server_message::Kind::Event(e)) => {
                self.apply_event(e);
                Applied::Event
            }
            Some(server_message::Kind::IntentRejected(r)) => {
                let rej = Rejection {
                    client_intent_id: r.client_intent_id,
                    code: r.code,
                    message: r.message,
                };
                // Only a refusal of one of this renderer's own moves is reported. A
                // refusal of a chat or dice intent belongs to the chat panel; the host
                // would otherwise show it on the map as well.
                if self.apply_rejection(&rej) {
                    Applied::Rejected(rej)
                } else {
                    Applied::Ignored
                }
            }
            _ => Applied::Ignored,
        })
    }

    /// Replace everything with the viewer's state as of the snapshot.
    pub fn apply_snapshot(&mut self, s: Snapshot) {
        let scene_changed = s.active_scene_id != self.active_scene_id || self.scenes.is_empty();
        self.user_id = s.user_id;
        self.role = s.role;
        self.scenes = s
            .scenes
            .into_iter()
            .filter(|sc| !sc.scene_id.is_empty())
            .collect();
        self.walls_rev = self.walls_rev.wrapping_add(1);
        self.active_scene_id = s.active_scene_id;
        self.tokens = s.tokens.into_iter().filter_map(sanitize_token).collect();
        self.creature_names.clear();
        self.ability_types.clear();
        for c in s.creatures {
            self.remember_creature(c);
        }
        // Effects play only for live events; `history` (the chat log) is never
        // animated, and whatever was playing belongs to the replaced world.
        self.effects.clear();
        self.effects.reset_lag();
        self.last_seq = s.seq;
        self.selected = None;
        self.interaction = Interaction::Idle;
        self.hold = None;
        self.pending.clear();
        // `picking` and `highlights` belong to the host and survive; picks made
        // before the snapshot refer to a world that has been replaced.
        self.picks.clear();
        if scene_changed {
            self.needs_fit = true;
            // The viewport usually exists already (the host sizes the canvas before the
            // first Snapshot arrives), so frame the scene now, not at the next resize.
            self.apply_fit_if_needed();
        }
    }

    /// Apply one event. Events that do not affect what is drawn, events for
    /// unknown tokens and events with bad numbers are ignored.
    ///
    /// Events are applied in arrival order whatever their `seq`: the server
    /// sends a snapshot and then each event once, in order (ADR 0004), and a
    /// reconnect starts from a fresh snapshot. `seq` is only recorded.
    pub fn apply_event(&mut self, e: Event) {
        // An event at or before the newest seq already seen is history coming
        // round again (a resume): a ping in it must not play twice.
        let fresh = e.seq == 0 || e.seq > self.last_seq;
        self.last_seq = self.last_seq.max(e.seq);
        let intent_id = e.client_intent_id.clone();
        let live = self.effects.observe(e.at_ms, self.clock_ms);
        match e.kind {
            Some(event::Kind::TokenUpserted(u)) => {
                if let Some(t) = u.token.and_then(sanitize_token) {
                    self.pending.retain(|p| p.token_id != t.token_id);
                    match self.tokens.iter_mut().find(|x| x.token_id == t.token_id) {
                        Some(slot) => *slot = t,
                        None => self.tokens.push(t),
                    }
                }
            }
            Some(event::Kind::TokenRemoved(r)) => {
                self.tokens.retain(|t| t.token_id != r.token_id);
                self.pending.retain(|p| p.token_id != r.token_id);
                if self.selected.as_deref() == Some(r.token_id.as_str()) {
                    self.selected = None;
                }
                if matches!(&self.interaction, Interaction::Drag { token_id, .. } | Interaction::PickPress { token_id, .. } if *token_id == r.token_id)
                {
                    self.interaction = Interaction::Idle;
                }
            }
            Some(event::Kind::TokenMoved(m)) => {
                let Some(dest) = m.path.last().and_then(vec2_to_pt) else {
                    return;
                };
                if let Some(t) = self.tokens.iter_mut().find(|t| t.token_id == m.token_id) {
                    t.position = Some(pt_to_vec2(dest));
                    if !m.level_id.is_empty() {
                        t.level_id = m.level_id;
                    }
                    // The server has answered for this token. Keyboard steps can
                    // leave several moves in flight. If the answer echoes one of
                    // this renderer's own steps, that step and every older one
                    // for the token are done and newer steps keep their preview.
                    // Any other answer (a move by the GM or another client, or a
                    // step that already timed out) clears every preview, as the
                    // real position is the best thing to draw then.
                    let own = if intent_id.is_empty() {
                        None
                    } else {
                        self.pending.iter().position(|p| {
                            p.token_id == t.token_id && p.client_intent_id == intent_id
                        })
                    };
                    let mut idx = 0usize;
                    self.pending.retain(|p| {
                        let i = idx;
                        idx += 1;
                        p.token_id != t.token_id || own.is_some_and(|o| i > o)
                    });
                }
            }
            Some(event::Kind::CreatureUpserted(u)) => {
                if let Some(c) = u.creature {
                    self.remember_creature(c);
                }
            }
            Some(event::Kind::ResolutionUpdated(u)) => {
                if let Some(r) = u.resolution {
                    self.start_effects(&r, e.seq, live);
                }
            }
            Some(event::Kind::Pinged(p)) => {
                // Only a ping on the drawn scene and level is shown.
                let shown = self
                    .active_scene()
                    .is_some_and(|sc| e.scene_id.is_empty() || e.scene_id == sc.scene_id)
                    && self
                        .current_level()
                        .is_some_and(|l| l.level_id == p.level_id);
                if let Some(at) = p.position.as_ref().and_then(vec2_to_pt).filter(|_| shown) {
                    self.effects.on_ping(
                        at,
                        color_for_id(&e.actor_user_id),
                        self.grid().cell,
                        self.clock_ms,
                        e.seq,
                        live && fresh,
                    );
                }
            }
            Some(event::Kind::EventUndone(u)) => {
                self.effects.on_undone(u.undone_seq, self.clock_ms);
            }
            Some(event::Kind::SceneUpserted(u)) => {
                if let Some(sc) = u.scene.filter(|s| !s.scene_id.is_empty()) {
                    match self.scenes.iter_mut().find(|x| x.scene_id == sc.scene_id) {
                        Some(slot) => *slot = sc,
                        None => self.scenes.push(sc),
                    }
                    self.walls_rev = self.walls_rev.wrapping_add(1);
                }
            }
            _ => {}
        }
        // A wall edit, a door, or the dragged token moved under the pointer:
        // the drop may now send something else.
        self.refresh_drop_plan();
    }

    fn remember_creature(&mut self, c: Creature) {
        if c.creature_id.is_empty() {
            return;
        }
        let types = c
            .abilities
            .iter()
            .filter(|a| !a.ability_id.is_empty())
            .map(|a| {
                let steps = a
                    .steps
                    .iter()
                    .map(|s| {
                        let parts = match &s.step {
                            Some(effect_step::Step::Attack(x)) => x.damage.as_slice(),
                            Some(effect_step::Step::Save(x)) => x.damage.as_slice(),
                            Some(effect_step::Step::Flat(x)) => x.damage.as_slice(),
                            _ => &[],
                        };
                        parts.first().map_or(0, |p| p.r#type)
                    })
                    .collect();
                (a.ability_id.clone(), steps)
            })
            .collect();
        self.ability_types.insert(c.creature_id.clone(), types);
        self.creature_names.insert(c.creature_id, c.name);
    }

    /// Plan the effects of a resolution from what this viewer can see: tokens
    /// on the current view, where they are drawn, and the source's sheet if the
    /// viewer has it.
    fn start_effects(&mut self, r: &Resolution, seq: u64, live: bool) {
        let mut effects = std::mem::take(&mut self.effects);
        {
            let place = |id: &str| -> Option<Placement> {
                let t = self.tokens.iter().find(|t| t.token_id == id)?;
                self.on_view(t).then(|| Placement {
                    center: self.display_pos(t),
                    radius: self.token_diameter(t) * 0.5,
                })
            };
            let steps = self
                .token(&r.source_token_id)
                .and_then(|t| self.ability_types.get(&t.creature_id))
                .and_then(|abilities| abilities.get(&r.ability_id));
            let sheet_type =
                |step: u32| -> Option<i32> { steps.and_then(|s| s.get(step as usize).copied()) };
            let input = PlanInput {
                place: &place,
                sheet_type: &sheet_type,
                cell: self.grid().cell,
                now_ms: self.clock_ms,
                seq,
            };
            effects.on_resolution(r, live, &input);
        }
        self.effects = effects;
    }

    /// An intent was refused: drop its preview and remember why. Returns true if the
    /// refused intent was one of this renderer's own moves (it had a preview).
    pub fn apply_rejection(&mut self, r: &Rejection) -> bool {
        let before = self.pending.len();
        self.pending
            .retain(|p| p.client_intent_id != r.client_intent_id);
        self.last_rejection = Some(r.clone());
        self.pending.len() != before
    }

    /// Drop previews the server never answered. Call once per frame.
    pub fn expire_pending(&mut self, now_ms: f64) {
        self.pending
            .retain(|p| now_ms - p.sent_ms <= PENDING_TIMEOUT_MS);
    }

    /// Advance the host clock (ms; `Date.now()` in the browser) and drop
    /// finished effects. Call before applying server messages, so effects
    /// start when they arrive, and once per frame before `draw_list`.
    pub fn set_time(&mut self, now_ms: f64) {
        if now_ms.is_finite() && now_ms > self.clock_ms {
            self.clock_ms = now_ms;
        }
        self.effects.prune(self.clock_ms);
        if self
            .hold
            .as_ref()
            .is_some_and(|h| self.clock_ms - h.start_ms >= HOLD_MS)
        {
            self.fire_hold();
        }
    }

    /// The held press has lasted `HOLD_MS`: queue a `PingIntent` for the spot,
    /// put the selection back as it was before the press, and spend the press
    /// (the rest of it neither drags, pans nor selects).
    fn fire_hold(&mut self) {
        let Some(h) = self.hold.take() else { return };
        let client_intent_id = format!("ci-{:x}-{}", self.nonce, self.next_intent);
        self.next_intent += 1;
        self.outgoing
            .push(encode_ping(client_intent_id, h.level_id, h.world));
        self.selected = h.selected_before.filter(|id| self.token(id).is_some());
        self.interaction = Interaction::Idle;
    }

    /// Intents made outside a pointer call (a ping from a held press), oldest
    /// first. The host sends each like the bytes `pointer_up` returns.
    pub fn take_intents(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.outgoing)
    }

    /// Is a press being held that may still become a ping?
    pub fn is_holding(&self) -> bool {
        self.hold.is_some()
    }

    /// Spell and attack effects on or off (off for reduced motion). Off also
    /// stops the ones playing. On by default.
    pub fn set_effects_enabled(&mut self, enabled: bool) {
        self.effects.set_enabled(enabled);
    }

    /// Hold effects back (while something else is drawn over the map, such as
    /// 3D dice) or release them; held ones start on release. A hold also
    /// catches effects planned at most `HOLD_GRACE_MS` before it (the event
    /// that threw the dice); effects well under way are not stopped.
    pub fn set_effects_held(&mut self, held: bool) {
        self.effects.set_held(held, self.clock_ms);
    }

    pub fn effects_enabled(&self) -> bool {
        self.effects.enabled()
    }

    /// True while an effect is playing or waiting to start, or a press is held
    /// that may still become a ping: the host must keep drawing frames (which
    /// call `set_time`) until it turns false.
    pub fn is_animating(&self) -> bool {
        self.effects.is_active() || self.hold.is_some()
    }

    pub fn effects(&self) -> &Effects {
        &self.effects
    }

    // ------------------------------------------------------------- queries

    pub fn user_id(&self) -> &str {
        &self.user_id
    }

    pub fn last_seq(&self) -> u64 {
        self.last_seq
    }

    pub fn last_rejection(&self) -> Option<&Rejection> {
        self.last_rejection.as_ref()
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn token(&self, id: &str) -> Option<&Token> {
        self.tokens.iter().find(|t| t.token_id == id)
    }

    pub fn token_count(&self) -> usize {
        self.tokens.len()
    }

    pub fn has_pending(&self, token_id: &str) -> bool {
        self.pending.iter().any(|p| p.token_id == token_id)
    }

    pub fn is_dragging(&self) -> bool {
        matches!(self.interaction, Interaction::Drag { moved: true, .. })
    }

    /// Is picking mode on?
    pub fn picking(&self) -> bool {
        self.picking
    }

    /// Has the host marked this token as picked?
    pub fn is_highlighted(&self, id: &str) -> bool {
        self.highlights.contains(id)
    }

    /// The scene being drawn: the snapshot's active scene, else the first.
    pub fn active_scene(&self) -> Option<&Scene> {
        self.scenes
            .iter()
            .find(|s| s.scene_id == self.active_scene_id)
            .or_else(|| self.scenes.first())
    }

    /// The one level drawn: the scene's first level.
    pub fn current_level(&self) -> Option<&Level> {
        self.active_scene().and_then(|s| s.levels.first())
    }

    pub fn grid(&self) -> GridInfo {
        let Some(g) = self.active_scene().and_then(|s| s.grid.as_ref()) else {
            return GridInfo {
                cell: DEFAULT_CELL,
                offset: Pt::default(),
                square: false,
            };
        };
        let cell = f64::from(g.cell_size);
        let cell = if cell.is_finite() && (1.0..=1.0e6).contains(&cell) {
            cell
        } else {
            DEFAULT_CELL
        };
        let offset = g.offset.as_ref().and_then(vec2_to_pt).unwrap_or_default();
        GridInfo {
            cell,
            offset,
            square: GridKind::try_from(g.kind) == Ok(GridKind::Square),
        }
    }

    /// Is this token on the active scene and level?
    fn on_view(&self, t: &Token) -> bool {
        let Some(scene) = self.active_scene() else {
            return false;
        };
        if !t.scene_id.is_empty() && t.scene_id != scene.scene_id {
            return false;
        }
        match scene.levels.first() {
            Some(l) => t.level_id.is_empty() || t.level_id == l.level_id,
            None => true,
        }
    }

    /// Token diameter in world units.
    pub fn token_diameter(&self, t: &Token) -> f64 {
        size_cells(t.size) * self.grid().cell
    }

    /// May this viewer move this token? The GM may move any; players only
    /// tokens that list them as a controller. Spectators never.
    pub fn can_move(&self, t: &Token) -> bool {
        if self.role == Role::Gm as i32 {
            return true;
        }
        self.role == Role::Player as i32
            && !self.user_id.is_empty()
            && t.controller_user_ids.contains(&self.user_id)
    }

    /// Where a token is drawn: the drag preview, the pending destination, or
    /// its real position.
    fn display_pos(&self, t: &Token) -> Pt {
        if let Interaction::Drag {
            token_id,
            preview,
            moved: true,
            ..
        } = &self.interaction
        {
            if *token_id == t.token_id {
                return *preview;
            }
        }
        if let Some(p) = self.pending.iter().rfind(|p| p.token_id == t.token_id) {
            return p.dest;
        }
        t.position.as_ref().and_then(vec2_to_pt).unwrap_or_default()
    }

    /// The topmost token whose disc contains `world`, if any. Tokens drawn
    /// later are on top, so the search runs from the end. Tiny discs get a
    /// minimum on-screen radius so they can still be grabbed.
    pub fn hit_test(&self, world: Pt) -> Option<&str> {
        if !world.is_finite() {
            return None;
        }
        let min_r = MIN_HIT_RADIUS_PX / self.camera.zoom;
        self.tokens
            .iter()
            .rev()
            .filter(|t| self.on_view(t))
            .find(|t| {
                let c = self.display_pos(t);
                let r = (self.token_diameter(t) * 0.5).max(min_r);
                let (dx, dy) = (world.x - c.x, world.y - c.y);
                dx * dx + dy * dy <= r * r
            })
            .map(|t| t.token_id.as_str())
    }

    /// Snap a world point to the grid for a token of `cells` cells across:
    /// odd sizes centre in a cell, even sizes (2, 4) sit on grid corners.
    /// With no square grid the point is returned unchanged.
    pub fn snap(&self, p: Pt, cells: f64) -> Pt {
        let g = self.grid();
        if !g.square || !p.is_finite() {
            return p;
        }
        let even = even_size(cells);
        let axis = |v: f64, o: f64| {
            let u = (v - o) / g.cell;
            let s = if even { u.round() } else { u.floor() + 0.5 };
            clamp_coord(o + s * g.cell)
        };
        Pt::new(axis(p.x, g.offset.x), axis(p.y, g.offset.y))
    }

    // --------------------------------------------------------------- walls

    /// The walls of the drawn scene on `level_id` (a wall with an empty level
    /// belongs to the scene's first level), in scene order. Walls whose ends
    /// are missing, not finite or beyond 1,000,000 units are left out (they
    /// never block), and at most `MAX_WALLS_KEPT` are kept.
    pub fn walls_on(&self, level_id: &str) -> Vec<&Wall> {
        let Some(scene) = self.active_scene() else {
            return Vec::new();
        };
        let first = scene.levels.first().map_or("", |l| l.level_id.as_str());
        scene
            .walls
            .iter()
            .filter(|w| {
                let level = if w.level_id.is_empty() {
                    first
                } else {
                    w.level_id.as_str()
                };
                level == level_id && walls::wall_segment(w).is_some()
            })
            .take(MAX_WALLS_KEPT)
            .collect()
    }

    /// The level a move of `t` names: its own, or the drawn level when it has
    /// none (the renderer always sends one).
    fn move_level_id(&self, t: &Token) -> String {
        if t.level_id.is_empty() {
            self.current_level()
                .map(|l| l.level_id.clone())
                .unwrap_or_default()
        } else {
            t.level_id.clone()
        }
    }

    /// What dropping `t` at the snapped point `dest` sends (ADR 0021 section
    /// 5). The GM always sends `[dest]`. For a player the same check the
    /// server runs is run on the exact `Vec2`s that would be sent: when the
    /// straight move is blocked and the grid is square, a lattice route round
    /// the walls is sent instead. With no route (or no square grid) the plan
    /// still sends `[dest]`, marked blocked; the renderer never refuses a
    /// drag itself.
    fn plan_drop(&self, t: &Token, dest: Pt) -> DropPlan {
        let mut plan = DropPlan {
            from: t.position,
            dest,
            walls_rev: self.walls_rev,
            path: vec![dest],
            blocked: false,
        };
        if self.role == Role::Gm as i32 {
            return plan;
        }
        let level = self.move_level_id(t);
        let walls = self.walls_on(&level);
        if walls::first_blocking(t.position.as_ref(), &[pt_to_vec2(dest)], &walls).is_none() {
            return plan;
        }
        let g = self.grid();
        if g.square {
            let lattice = Lattice {
                cell: g.cell,
                offset: g.offset,
                centred: !even_size(size_cells(t.size)),
            };
            let area = self
                .map_size()
                .map(|(w, h)| (Pt::new(0.0, 0.0), Pt::new(w, h)));
            if let Some(path) = t
                .position
                .as_ref()
                .and_then(|start| walls::route(&lattice, start, dest, &walls, area))
            {
                plan.path = path;
                return plan;
            }
        }
        plan.blocked = true;
        plan
    }

    /// Is `plan` still right for dropping `t` at `dest`?
    fn plan_is_current(&self, plan: &DropPlan, t: &Token, dest: Pt) -> bool {
        plan.dest == dest && plan.from == t.position && plan.walls_rev == self.walls_rev
    }

    /// Make the drag's `DropPlan` again if it is missing or stale.
    fn refresh_drop_plan(&mut self) {
        let Interaction::Drag {
            token_id,
            preview,
            moved: true,
            plan,
            ..
        } = &self.interaction
        else {
            return;
        };
        let Some(t) = self.token(token_id) else {
            return;
        };
        let dest = self.snap(*preview, size_cells(t.size));
        if plan
            .as_ref()
            .is_some_and(|p| self.plan_is_current(p, t, dest))
        {
            return;
        }
        let fresh = self.plan_drop(t, dest);
        if let Interaction::Drag { plan, .. } = &mut self.interaction {
            *plan = Some(fresh);
        }
    }

    // -------------------------------------------------------------- camera

    /// Set the device pixel ratio name labels are rendered for. Anything not
    /// finite and positive is ignored; the value is kept within 0.25..8.
    pub fn set_device_pixel_ratio(&mut self, dpr: f64) {
        if dpr.is_finite() && dpr > 0.0 {
            self.dpr = dpr.clamp(0.25, 8.0);
        }
    }

    pub fn resize(&mut self, width: f64, height: f64) {
        self.camera.set_viewport(width, height);
        self.apply_fit_if_needed();
    }

    /// Frame the map (or, with no map, the tokens) once the viewport and
    /// scene both exist. User pan and zoom cancel a pending fit.
    fn apply_fit_if_needed(&mut self) {
        if !self.needs_fit
            || self.camera.width <= 0.0
            || self.camera.height <= 0.0
            || self.active_scene().is_none()
            || self.waiting_for_map_size()
        {
            return;
        }
        let (min, max) = self.content_bounds();
        self.camera.fit(min, max, 24.0);
        self.needs_fit = false;
    }

    /// The map's size is not in the scene and its image has not loaded (or failed)
    /// yet, so framing now would use the tokens instead of the map.
    fn waiting_for_map_size(&self) -> bool {
        let Some(bg) = self.current_level().and_then(|l| l.background.as_ref()) else {
            return false;
        };
        if (bg.width > 0 && bg.height > 0) || !loadable_url(&bg.url) {
            return false;
        }
        !matches!(
            self.images.get(&bg.url),
            Some(ImageState::Ready { .. } | ImageState::Failed)
        )
    }

    fn map_size(&self) -> Option<(f64, f64)> {
        let bg = self.current_level()?.background.as_ref()?;
        if bg.width > 0 && bg.height > 0 {
            return Some((f64::from(bg.width), f64::from(bg.height)));
        }
        match self.images.get(&bg.url) {
            Some(ImageState::Ready { width, height }) => {
                Some((f64::from(*width), f64::from(*height)))
            }
            _ => None,
        }
    }

    fn content_bounds(&self) -> (Pt, Pt) {
        if let Some((w, h)) = self.map_size() {
            return (Pt::new(0.0, 0.0), Pt::new(w, h));
        }
        let cell = self.grid().cell;
        let mut min = Pt::new(0.0, 0.0);
        let mut max = Pt::new(cell * 12.0, cell * 8.0);
        for t in self.tokens.iter().filter(|t| self.on_view(t)) {
            let p = self.display_pos(t);
            min.x = min.x.min(p.x - 2.0 * cell);
            min.y = min.y.min(p.y - 2.0 * cell);
            max.x = max.x.max(p.x + 2.0 * cell);
            max.y = max.y.max(p.y + 2.0 * cell);
        }
        (min, max)
    }

    /// Zoom by a wheel movement about a screen point. `delta` is in pixels,
    /// positive = away from the user = zoom out.
    pub fn wheel(&mut self, x: f64, y: f64, delta: f64) {
        if !(x.is_finite() && y.is_finite() && delta.is_finite()) {
            return;
        }
        let factor = (-delta * 0.0015).exp().clamp(0.5, 2.0);
        self.camera.zoom_about(Pt::new(x, y), factor);
        self.needs_fit = false;
    }

    // -------------------------------------------------------------- picking

    /// Turn picking mode on or off. Turning it on abandons a drag in progress
    /// (no intent is sent); turning it off turns a press on a token into a plain
    /// pan, so the release picks nothing.
    pub fn set_picking(&mut self, enabled: bool) {
        self.picking = enabled;
        if enabled {
            // Never ping while picking targets.
            self.hold = None;
        }
        match &self.interaction {
            Interaction::Drag { .. } if enabled => self.interaction = Interaction::Idle,
            Interaction::PickPress { start_screen, .. } if !enabled => {
                self.interaction = Interaction::Pan {
                    last: *start_screen,
                };
            }
            _ => {}
        }
    }

    /// Replace the whole set of highlighted tokens. Empty ids are dropped; ids
    /// that are not on the map are kept but draw nothing.
    pub fn set_highlights(&mut self, ids: impl IntoIterator<Item = String>) {
        self.highlights = ids.into_iter().filter(|id| !id.is_empty()).collect();
    }

    /// The tokens the user has picked since the last call, oldest first.
    pub fn take_picks(&mut self) -> Vec<String> {
        std::mem::take(&mut self.picks)
    }

    // ---------------------------------------------------------------- input

    /// Pointer pressed at screen `(x, y)`. Button 0 on a token selects it and,
    /// if the viewer may move it, starts a drag. Anything else pans. While
    /// picking, button 0 on a token starts a pick press instead (no select, no
    /// drag) and the selection is left alone.
    pub fn pointer_down(&mut self, x: f64, y: f64, button: i16) {
        let s = Pt::new(x, y);
        if !s.is_finite() {
            return;
        }
        let world = self.camera.screen_to_world(s);
        let hit = if button == 0 {
            self.hit_test(world).map(str::to_owned)
        } else {
            None
        };
        self.hold = None;
        if self.picking {
            self.interaction = match hit {
                Some(token_id) => Interaction::PickPress {
                    token_id,
                    start_screen: s,
                },
                None => Interaction::Pan { last: s },
            };
            return;
        }
        let selected_before = std::mem::replace(&mut self.selected, hit.clone());
        self.interaction = Interaction::Pan { last: s };
        // A primary press may become a ping (#218): on empty ground or a token
        // the viewer may not move it is a pan press, on one the viewer may move
        // it is a drag press that has not moved yet. Travel ends it.
        let level_id = self
            .current_level()
            .map(|l| l.level_id.clone())
            .filter(|l| !l.is_empty());
        if let Some(level_id) = level_id.filter(|_| button == 0) {
            if world.x.abs() <= MAX_PING_COORD && world.y.abs() <= MAX_PING_COORD {
                self.hold = Some(Hold {
                    start_screen: s,
                    world,
                    start_ms: self.clock_ms,
                    level_id,
                    selected_before,
                });
            }
        }
        let Some(id) = hit else { return };
        let Some(t) = self.token(&id) else { return };
        if self.can_move(t) && !self.has_pending(&id) {
            let c = self.display_pos(t);
            self.interaction = Interaction::Drag {
                token_id: id,
                grab_offset: Pt::new(c.x - world.x, c.y - world.y),
                start_screen: s,
                preview: c,
                moved: false,
                plan: None,
            };
        }
        // A token the viewer cannot move is selected, and the press pans.
    }

    pub fn pointer_move(&mut self, x: f64, y: f64) {
        let s = Pt::new(x, y);
        if !s.is_finite() {
            return;
        }
        let world = self.camera.screen_to_world(s);
        if let Some(h) = &self.hold {
            let (tx, ty) = (s.x - h.start_screen.x, s.y - h.start_screen.y);
            if tx * tx + ty * ty >= PICK_SLOP_PX * PICK_SLOP_PX {
                self.hold = None;
            }
        }
        match &mut self.interaction {
            Interaction::Idle => {}
            Interaction::Pan { last } => {
                let (dx, dy) = (s.x - last.x, s.y - last.y);
                *last = s;
                self.camera.pan_by_screen(dx, dy);
                self.needs_fit = false;
            }
            Interaction::PickPress { start_screen, .. } => {
                let (tx, ty) = (s.x - start_screen.x, s.y - start_screen.y);
                if tx * tx + ty * ty >= PICK_SLOP_PX * PICK_SLOP_PX {
                    // Too far to be a click: the user is panning, not picking.
                    // Catch the map up with the whole travel so far.
                    self.camera.pan_by_screen(tx, ty);
                    self.needs_fit = false;
                    self.interaction = Interaction::Pan { last: s };
                }
            }
            Interaction::Drag {
                grab_offset,
                start_screen,
                preview,
                moved,
                ..
            } => {
                if !*moved {
                    let (dx, dy) = (s.x - start_screen.x, s.y - start_screen.y);
                    if dx * dx + dy * dy < DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX {
                        return;
                    }
                    *moved = true;
                    // The token has moved: this press is a drag, not a ping.
                    self.hold = None;
                }
                *preview = Pt::new(
                    clamp_coord(world.x + grab_offset.x),
                    clamp_coord(world.y + grab_offset.y),
                );
            }
        }
        self.refresh_drop_plan();
    }

    /// Pointer released. If a drag ended on a different spot, returns the
    /// encoded `ClientMessage` carrying a `MoveTokenIntent` for the host to
    /// send: its path is `[destination]`, or for a player whose straight move
    /// a wall blocks, a route round the walls (see `plan_drop`). The token
    /// itself does not move until the server's event arrives
    /// (ADR 0004); until then (or a rejection, or the timeout) it is drawn at
    /// the snapped destination. A release that ends a pick press queues the
    /// token for `take_picks` and returns `None`.
    pub fn pointer_up(&mut self, x: f64, y: f64, now_ms: f64) -> Option<Vec<u8>> {
        self.pointer_move(x, y);
        // Released before `HOLD_MS`: an ordinary click, pan or drag.
        self.hold = None;
        let interaction = std::mem::replace(&mut self.interaction, Interaction::Idle);
        if let Interaction::PickPress { token_id, .. } = &interaction {
            // Still received and still on the drawn scene and level.
            if self.token(token_id).is_some_and(|t| self.on_view(t)) {
                self.picks.push(token_id.clone());
            }
            return None;
        }
        let Interaction::Drag {
            token_id,
            preview,
            moved: true,
            plan,
            ..
        } = interaction
        else {
            return None;
        };
        let t = self.token(&token_id)?;
        if !self.can_move(t) {
            return None;
        }
        let dest = self.snap(preview, size_cells(t.size));
        let here = t.position.as_ref().and_then(vec2_to_pt).unwrap_or_default();
        if (dest.x - here.x).abs() < 1e-3 && (dest.y - here.y).abs() < 1e-3 {
            return None;
        }
        let path = match plan {
            Some(p) if self.plan_is_current(&p, t, dest) => p.path,
            _ => self.plan_drop(t, dest).path,
        };
        let level_id = self.move_level_id(t);
        let client_intent_id = format!("ci-{:x}-{}", self.nonce, self.next_intent);
        self.next_intent += 1;
        self.pending.retain(|p| p.token_id != token_id);
        self.pending.push(Pending {
            client_intent_id: client_intent_id.clone(),
            token_id: token_id.clone(),
            dest,
            sent_ms: now_ms,
        });
        Some(encode_move(client_intent_id, token_id, level_id, &path))
    }

    /// Move the selected token `dx` columns and `dy` rows (positive is right and
    /// down; each clamped to +-`MAX_NUDGE_CELLS`) from where it is drawn, so steps
    /// sent before the server answers add up. Returns the encoded `ClientMessage`
    /// for the host to send, like `pointer_up`. Its path is `[destination]`, or
    /// `[from, destination]` for a chained step (one taken while an earlier step
    /// is unanswered), so the server checks the step from where the player saw
    /// the token (ADR 0021 section 5). The token itself does not move
    /// until the server's event arrives (ADR 0004). Returns `None`, sending
    /// nothing, when target picking is on, nothing is selected, the viewer may not move the token, it is
    /// off the drawn scene or level, a drag is under way, it already has
    /// `MAX_PENDING_STEPS` unanswered moves, or the step lands where it already is.
    pub fn nudge_selected(&mut self, dx: i32, dy: i32, now_ms: f64) -> Option<Vec<u8>> {
        if (dx == 0 && dy == 0) || !now_ms.is_finite() || self.picking {
            return None;
        }
        if matches!(self.interaction, Interaction::Drag { moved: true, .. }) {
            return None;
        }
        let token_id = self.selected.clone()?;
        let t = self.token(&token_id)?;
        if !self.can_move(t) || !self.on_view(t) {
            return None;
        }
        if self
            .pending
            .iter()
            .filter(|p| p.token_id == token_id)
            .count()
            >= MAX_PENDING_STEPS
        {
            return None;
        }
        let cell = self.grid().cell;
        let chained = self.has_pending(&token_id);
        let from = self.display_pos(t);
        let step = |d: i32| f64::from(d.clamp(-MAX_NUDGE_CELLS, MAX_NUDGE_CELLS)) * cell;
        let dest = self.snap(
            Pt::new(
                clamp_coord(from.x + step(dx)),
                clamp_coord(from.y + step(dy)),
            ),
            size_cells(t.size),
        );
        if (dest.x - from.x).abs() < 1e-3 && (dest.y - from.y).abs() < 1e-3 {
            return None;
        }
        let level_id = self.move_level_id(t);
        let path = if chained {
            vec![from, dest]
        } else {
            vec![dest]
        };
        let client_intent_id = format!("ci-{:x}-{}", self.nonce, self.next_intent);
        self.next_intent += 1;
        self.pending.push(Pending {
            client_intent_id: client_intent_id.clone(),
            token_id: token_id.clone(),
            dest,
            sent_ms: now_ms,
        });
        Some(encode_move(client_intent_id, token_id, level_id, &path))
    }

    /// The pointer was cancelled (focus lost, capture lost): abandon any drag.
    pub fn pointer_cancel(&mut self) {
        self.interaction = Interaction::Idle;
        self.hold = None;
    }

    // --------------------------------------------------------------- images

    /// URLs the model wants loaded and has not asked for before. Marks them
    /// pending, so each URL is returned once.
    pub fn take_image_requests(&mut self) -> Vec<String> {
        let mut want: Vec<String> = Vec::new();
        if let Some(bg) = self.current_level().and_then(|l| l.background.as_ref()) {
            want.push(bg.url.clone());
        }
        for t in self.tokens.iter().filter(|t| self.on_view(t)) {
            if let Some(img) = &t.image {
                want.push(img.url.clone());
            }
        }
        let mut out = Vec::new();
        for url in want {
            if loadable_url(&url) && !self.images.contains_key(&url) {
                self.images.insert(url.clone(), ImageState::Pending);
                out.push(url);
            }
        }
        out
    }

    pub fn mark_image_loaded(&mut self, url: &str, width: u32, height: u32) {
        self.images
            .insert(url.to_owned(), ImageState::Ready { width, height });
        self.apply_fit_if_needed();
    }

    pub fn mark_image_failed(&mut self, url: &str) {
        self.images.insert(url.to_owned(), ImageState::Failed);
        // A map whose size was being waited for is framed by its tokens instead.
        self.apply_fit_if_needed();
    }

    pub fn image_state(&self, url: &str) -> Option<ImageState> {
        self.images.get(url).copied()
    }

    fn ready_image(&self, url: &str) -> Option<String> {
        matches!(self.images.get(url), Some(ImageState::Ready { .. })).then(|| url.to_owned())
    }

    // --------------------------------------------------------------- labels

    /// The name to show under a token: its creature's name when the viewer has
    /// received that creature, else the token's own name, else none. Control
    /// characters and surrounding space are dropped; long names are cut.
    pub fn label_text(&self, t: &Token) -> Option<String> {
        let from_creature = self
            .creature_names
            .get(&t.creature_id)
            .and_then(|n| clean_label(n));
        from_creature.or_else(|| clean_label(&t.name))
    }

    fn label_key(&self, text: &str, width: u32) -> String {
        format!("{LABEL_KEY_PREFIX}{:.2}:{width}:{text}", self.dpr)
    }

    /// The label width step (CSS px) for a token drawn `diameter_px` across, or
    /// `None` when the token is too small on screen to label.
    pub fn label_width_for(diameter_px: f64) -> Option<u32> {
        if !diameter_px.is_finite() || diameter_px < LABEL_MIN_TOKEN_PX {
            return None;
        }
        let w = (diameter_px * LABEL_WIDTH_FACTOR)
            .clamp(f64::from(LABEL_MIN_WIDTH_PX), f64::from(LABEL_MAX_WIDTH_PX))
            as u32;
        Some(w / LABEL_WIDTH_STEP_PX * LABEL_WIDTH_STEP_PX)
    }

    /// Label text and width step for a token at the current zoom.
    fn label_spec(&self, t: &Token) -> Option<(String, u32)> {
        let width = Self::label_width_for(self.token_diameter(t) * self.camera.zoom)?;
        Some((self.label_text(t)?, width))
    }

    /// Labels the model wants rendered and has not asked for before (one per
    /// distinct text, device pixel ratio and width step, for tokens on the drawn
    /// scene and level that are big enough on screen). Marks them pending, so
    /// each is returned once.
    pub fn take_label_requests(&mut self) -> Vec<LabelRequest> {
        let mut out = Vec::new();
        let specs: Vec<(String, u32)> = self
            .tokens
            .iter()
            .filter(|t| self.on_view(t))
            .filter_map(|t| self.label_spec(t))
            .collect();
        for (text, max_width) in specs {
            let key = self.label_key(&text, max_width);
            if !self.labels.contains_key(&key) {
                self.labels.insert(key.clone(), ImageState::Pending);
                out.push(LabelRequest {
                    key,
                    text,
                    dpr: self.dpr,
                    max_width,
                });
            }
        }
        out
    }

    pub fn mark_label_loaded(&mut self, key: &str, width: u32, height: u32) {
        self.labels
            .insert(key.to_owned(), ImageState::Ready { width, height });
    }

    pub fn mark_label_failed(&mut self, key: &str) {
        self.labels.insert(key.to_owned(), ImageState::Failed);
    }

    pub fn label_state(&self, key: &str) -> Option<ImageState> {
        self.labels.get(key).copied()
    }

    /// The label of `t`, centred under its disc, at a fixed screen size
    /// (bitmap pixels over the device pixel ratio). Nothing until it is ready.
    fn push_label(&self, items: &mut Vec<DrawItem>, t: &Token) {
        let Some((text, width_step)) = self.label_spec(t) else {
            return;
        };
        let key = self.label_key(&text, width_step);
        let Some(ImageState::Ready { width, height }) = self.labels.get(&key).copied() else {
            return;
        };
        if width == 0 || height == 0 {
            return;
        }
        let cam = &self.camera;
        let s = cam.world_to_screen(self.display_pos(t));
        let r = (self.token_diameter(t) * 0.5 * cam.zoom).max(3.0) as f32;
        let (w, h) = (
            width as f32 / self.dpr as f32,
            height as f32 / self.dpr as f32,
        );
        let x0 = s.x as f32 - w * 0.5;
        let y0 = s.y as f32 + r + LABEL_GAP_PX;
        items.push(DrawItem::Image {
            url: key,
            x0,
            y0,
            x1: x0 + w,
            y1: y0 + h,
        });
    }

    // ------------------------------------------------------------ draw list

    /// What to draw this frame. Pure: depends only on the model.
    pub fn draw_list(&self) -> DrawList {
        let mut items = Vec::new();
        if self.active_scene().is_none() {
            return DrawList {
                background: BACKGROUND,
                items,
            };
        }
        let cam = &self.camera;
        let map = self.map_size();

        // Map image, or a placeholder of the same size until it is ready.
        if let (Some((w, h)), Some(bg)) = (
            map,
            self.current_level().and_then(|l| l.background.as_ref()),
        ) {
            let a = cam.world_to_screen(Pt::new(0.0, 0.0));
            let b = cam.world_to_screen(Pt::new(w, h));
            let (x0, y0, x1, y1) = (a.x as f32, a.y as f32, b.x as f32, b.y as f32);
            match self.images.get(&bg.url) {
                Some(ImageState::Ready { .. }) => items.push(DrawItem::Image {
                    url: bg.url.clone(),
                    x0,
                    y0,
                    x1,
                    y1,
                }),
                state => items.push(DrawItem::Rect {
                    x0,
                    y0,
                    x1,
                    y1,
                    color: if state == Some(&ImageState::Failed) {
                        PLACEHOLDER_FAILED
                    } else {
                        PLACEHOLDER
                    },
                }),
            }
        }

        self.push_grid(&mut items, map);
        // Walls above the grid and below every token.
        self.push_walls(&mut items);

        // Tokens in order, the dragged one last so it is on top.
        let dragged = match &self.interaction {
            Interaction::Drag {
                token_id,
                moved: true,
                ..
            } => Some(token_id.as_str()),
            _ => None,
        };
        let visible: Vec<&Token> = self.tokens.iter().filter(|t| self.on_view(t)).collect();
        for t in visible
            .iter()
            .filter(|t| Some(t.token_id.as_str()) != dragged)
        {
            self.push_token(&mut items, t);
        }
        if let Some(t) = visible
            .iter()
            .find(|t| Some(t.token_id.as_str()) == dragged)
        {
            // The route a drop would send, then the ring where it would land if
            // released now: red when no route gets past the walls.
            if let Interaction::Drag { preview, plan, .. } = &self.interaction {
                let dest = self.snap(*preview, size_cells(t.size));
                let plan = plan.as_ref().filter(|p| self.plan_is_current(p, t, dest));
                if let (Some(p), Some(start)) = (
                    plan.filter(|p| p.path.len() > 1),
                    t.position.as_ref().and_then(vec2_to_pt),
                ) {
                    let mut prev = cam.world_to_screen(start);
                    for &q in &p.path {
                        let next = cam.world_to_screen(q);
                        items.push(DrawItem::Line {
                            x0: prev.x as f32,
                            y0: prev.y as f32,
                            x1: next.x as f32,
                            y1: next.y as f32,
                            width: ROUTE_WIDTH_PX,
                            color: ROUTE_COLOR,
                        });
                        prev = next;
                    }
                }
                let s = cam.world_to_screen(dest);
                items.push(DrawItem::Ring {
                    cx: s.x as f32,
                    cy: s.y as f32,
                    r: (self.token_diameter(t) * 0.5 * cam.zoom).max(3.0) as f32,
                    thickness: 2.0,
                    color: if plan.is_some_and(|p| p.blocked) {
                        DROP_RING_BLOCKED_COLOR
                    } else {
                        DROP_RING_COLOR
                    },
                });
            }
            self.push_token(&mut items, t);
        }
        // Effects above the tokens, below the labels.
        self.push_effects(&mut items);
        // Name labels last, so they stay readable over every token and ring.
        // Same order as the tokens: the dragged one, and so its label, last.
        for t in visible
            .iter()
            .filter(|t| Some(t.token_id.as_str()) != dragged)
        {
            self.push_label(&mut items, t);
        }
        if let Some(t) = visible
            .iter()
            .find(|t| Some(t.token_id.as_str()) == dragged)
        {
            self.push_label(&mut items, t);
        }
        DrawList {
            background: BACKGROUND,
            items,
        }
    }

    fn push_effects(&self, items: &mut Vec<DrawItem>) {
        let cam = &self.camera;
        for q in self.effects.quads_at(self.clock_ms) {
            if q.color[3] <= 0.0 {
                continue;
            }
            let c = cam.world_to_screen(q.center);
            // Never smaller than a couple of pixels, so far zoom still shows a spark.
            let half_width = (q.half_width * cam.zoom).max(2.0);
            let half_len = (q.half_len * cam.zoom).max(half_width);
            items.push(DrawItem::Glow {
                shape: q.shape,
                cx: c.x as f32,
                cy: c.y as f32,
                half_len: half_len as f32,
                half_width: half_width as f32,
                angle: q.angle as f32,
                color: q.color,
                param: q.param,
                additive: q.additive,
            });
        }
    }

    /// Every wall of the drawn level as a line (ADR 0021 section 10). Players
    /// see plain walls at `PLAYER_WALL_STRENGTH`, as the map art already shows
    /// them; doors are at full strength for everyone, with a mark at the
    /// midpoint (filled while closed, a ring while open). The GM sees every
    /// wall at full strength.
    fn push_walls(&self, items: &mut Vec<DrawItem>) {
        let cam = &self.camera;
        let gm = self.role == Role::Gm as i32;
        let level = self.current_level().map_or("", |l| l.level_id.as_str());
        for w in self.walls_on(level) {
            let (Some(a), Some(b)) = (
                w.a.as_ref().and_then(vec2_to_pt),
                w.b.as_ref().and_then(vec2_to_pt),
            ) else {
                continue;
            };
            let kind = WallKind::try_from(w.kind);
            let door = kind == Ok(WallKind::Door);
            let mut color = match kind {
                Ok(WallKind::Door) if w.open => DOOR_OPEN_COLOR,
                Ok(WallKind::Door) => DOOR_CLOSED_COLOR,
                Ok(WallKind::Window) => WINDOW_COLOR,
                Ok(WallKind::Terrain) => TERRAIN_COLOR,
                _ => WALL_COLOR,
            };
            if !door && !gm {
                color[3] *= PLAYER_WALL_STRENGTH;
            }
            let (sa, sb) = (cam.world_to_screen(a), cam.world_to_screen(b));
            items.push(DrawItem::Line {
                x0: sa.x as f32,
                y0: sa.y as f32,
                x1: sb.x as f32,
                y1: sb.y as f32,
                width: if door { DOOR_WIDTH_PX } else { WALL_WIDTH_PX },
                color,
            });
            if door {
                let (cx, cy) = (((sa.x + sb.x) * 0.5) as f32, ((sa.y + sb.y) * 0.5) as f32);
                items.push(if w.open {
                    DrawItem::Ring {
                        cx,
                        cy,
                        r: DOOR_MARK_PX,
                        thickness: 2.0,
                        color,
                    }
                } else {
                    DrawItem::Disc {
                        cx,
                        cy,
                        r: DOOR_MARK_PX,
                        color,
                        image: None,
                    }
                });
            }
        }
    }

    fn push_grid(&self, items: &mut Vec<DrawItem>, map: Option<(f64, f64)>) {
        let g = self.grid();
        let cam = &self.camera;
        let cell_px = g.cell * cam.zoom;
        if !g.square || cell_px < MIN_GRID_CELL_PX || cam.width <= 0.0 || cam.height <= 0.0 {
            return;
        }
        // Visible world area, clipped to the map when its size is known.
        let (mut min, mut max) = cam.visible_world();
        if let Some((w, h)) = map {
            min = Pt::new(min.x.max(0.0), min.y.max(0.0));
            max = Pt::new(max.x.min(w), max.y.min(h));
        }
        if min.x >= max.x || min.y >= max.y {
            return;
        }
        let k = |v: f64, o: f64| (v - o) / g.cell;
        let (kx0, kx1) = (k(min.x, g.offset.x).ceil(), k(max.x, g.offset.x).floor());
        let (ky0, ky1) = (k(min.y, g.offset.y).ceil(), k(max.y, g.offset.y).floor());
        let count = (kx1 - kx0 + 1.0).max(0.0) + (ky1 - ky0 + 1.0).max(0.0);
        if count.is_nan() || count > MAX_GRID_LINES as f64 {
            return;
        }
        let fade = ((cell_px - MIN_GRID_CELL_PX) / (FULL_GRID_CELL_PX - MIN_GRID_CELL_PX))
            .clamp(0.0, 1.0) as f32;
        let color = [0.55, 0.55, 0.6, 0.5 * fade];
        let a = cam.world_to_screen(min);
        let b = cam.world_to_screen(max);
        let mut kx = kx0;
        while kx <= kx1 {
            let sx = cam
                .world_to_screen(Pt::new(g.offset.x + kx * g.cell, 0.0))
                .x;
            let (x0, x1) = grid_line_span(sx, self.dpr);
            items.push(DrawItem::Rect {
                x0,
                y0: a.y as f32,
                x1,
                y1: b.y as f32,
                color,
            });
            kx += 1.0;
        }
        let mut ky = ky0;
        while ky <= ky1 {
            let sy = cam
                .world_to_screen(Pt::new(0.0, g.offset.y + ky * g.cell))
                .y;
            let (y0, y1) = grid_line_span(sy, self.dpr);
            items.push(DrawItem::Rect {
                x0: a.x as f32,
                y0,
                x1: b.x as f32,
                y1,
                color,
            });
            ky += 1.0;
        }
    }

    fn push_token(&self, items: &mut Vec<DrawItem>, t: &Token) {
        let cam = &self.camera;
        let s = cam.world_to_screen(self.display_pos(t));
        let r = (self.token_diameter(t) * 0.5 * cam.zoom).max(3.0) as f32;
        let (cx, cy) = (s.x as f32, s.y as f32);
        let mut color = color_for_id(&t.token_id);
        if t.hidden {
            color[3] = 0.5;
        }
        let health = HealthState::try_from(t.health_state).unwrap_or(HealthState::Unspecified);
        if health == HealthState::Down {
            color[3] *= DOWN_FADE;
        }
        let image = t.image.as_ref().and_then(|i| self.ready_image(&i.url));
        items.push(DrawItem::Disc {
            cx,
            cy,
            r,
            color: if image.is_some() {
                [1.0, 1.0, 1.0, color[3]]
            } else {
                color
            },
            image,
        });
        // The health ring takes the outline's place at the token's edge.
        let (thickness, ring_color) = match health {
            HealthState::Bloodied => (3.0, BLOODIED_COLOR),
            HealthState::NearDeath => (3.0, NEAR_DEATH_COLOR),
            HealthState::Down => (3.0, DOWN_COLOR),
            HealthState::Healthy | HealthState::Unspecified => (2.0, OUTLINE_COLOR),
        };
        items.push(DrawItem::Ring {
            cx,
            cy,
            r,
            thickness,
            color: ring_color,
        });
        let dragging = matches!(&self.interaction, Interaction::Drag { token_id, moved: true, .. } if *token_id == t.token_id);
        if dragging || self.selected.as_deref() == Some(t.token_id.as_str()) {
            items.push(DrawItem::Ring {
                cx,
                cy,
                r: r + 4.0,
                thickness: 3.0,
                color: [1.0, 0.85, 0.2, 1.0],
            });
        }
        if self.highlights.contains(&t.token_id) {
            items.push(DrawItem::Ring {
                cx,
                cy,
                r: r + 8.0,
                thickness: 3.0,
                color: HIGHLIGHT_COLOR,
            });
        }
        if !t.conditions.is_empty() {
            // Upper right, on the edge (45 degrees from the centre).
            let d = r * std::f32::consts::FRAC_1_SQRT_2;
            let (mx, my) = (cx + d, cy - d);
            items.push(DrawItem::Disc {
                cx: mx,
                cy: my,
                r: CONDITION_MARKER_PX,
                color: CONDITION_MARKER_COLOR,
                image: None,
            });
            items.push(DrawItem::Ring {
                cx: mx,
                cy: my,
                r: CONDITION_MARKER_PX,
                thickness: 1.5,
                color: OUTLINE_COLOR,
            });
        }
    }
}

// ------------------------------------------------------------------ helpers

/// The CSS-px span of a grid line centred at `center` (CSS px), snapped to
/// whole device pixels: always `round(dpr)` device pixels wide (at least 1),
/// starting on a device-pixel edge. Without the snap, a 1-CSS-px line on a
/// scaled display (125 %, 150 %) covers one or two device pixels depending on
/// where it falls, so neighbouring cells look different sizes and shimmer as
/// the map zooms.
fn grid_line_span(center: f64, dpr: f64) -> (f32, f32) {
    let width = dpr.round().max(1.0);
    let start = (center * dpr - width / 2.0).round();
    ((start / dpr) as f32, ((start + width) / dpr) as f32)
}

/// Do tokens this many cells across sit on grid corners (2 and 4) rather than
/// in cell centres?
fn even_size(cells: f64) -> bool {
    cells >= 2.0 && (cells.round() as i64) % 2 == 0
}

/// Token width in grid cells for a creature size. `Unspecified` and unknown
/// values count as one cell; Tiny is half a cell.
pub fn size_cells(size: i32) -> f64 {
    match CreatureSize::try_from(size) {
        Ok(CreatureSize::Tiny) => 0.5,
        Ok(CreatureSize::Large) => 2.0,
        Ok(CreatureSize::Huge) => 3.0,
        Ok(CreatureSize::Gargantuan) => 4.0,
        _ => 1.0,
    }
}

/// Only http(s) and relative URLs of sane length are fetched.
pub fn loadable_url(url: &str) -> bool {
    if url.is_empty() || url.len() > MAX_URL_LEN || url.chars().any(char::is_control) {
        return false;
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return true;
    }
    // Anything else with a scheme (javascript:, data:, file:) is refused.
    match url.find([':', '/', '?', '#']) {
        Some(i) => url.as_bytes()[i] != b':',
        None => true,
    }
}

/// Label text: control characters removed, trimmed, at most `MAX_LABEL_CHARS`
/// characters; `None` if nothing is left.
fn clean_label(name: &str) -> Option<String> {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).collect();
    let cleaned: String = cleaned.trim().chars().take(MAX_LABEL_CHARS).collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn vec2_to_pt(v: &Vec2) -> Option<Pt> {
    let p = Pt::new(f64::from(v.x), f64::from(v.y));
    p.is_finite()
        .then(|| Pt::new(clamp_coord(p.x), clamp_coord(p.y)))
}

/// The `Vec2` sent for a point. Moves are checked against walls on exactly
/// these values (ADR 0021 section 5).
pub(crate) fn pt_to_vec2(p: Pt) -> Vec2 {
    Vec2 {
        x: p.x as f32,
        y: p.y as f32,
    }
}

/// Drop tokens with no id or a non-finite position; clamp the rest.
fn sanitize_token(mut t: Token) -> Option<Token> {
    if t.token_id.is_empty() {
        return None;
    }
    let pos = match t.position.take() {
        Some(v) => vec2_to_pt(&v)?,
        None => Pt::default(),
    };
    t.position = Some(pt_to_vec2(pos));
    Some(t)
}

/// A `MoveTokenIntent` along `path`: waypoints in order, the last being the
/// destination.
fn encode_move(
    client_intent_id: String,
    token_id: String,
    level_id: String,
    path: &[Pt],
) -> Vec<u8> {
    ClientMessage {
        kind: Some(client_message::Kind::Intent(Intent {
            client_intent_id,
            kind: Some(intent::Kind::MoveToken(MoveTokenIntent {
                token_id,
                path: path.iter().map(|&p| pt_to_vec2(p)).collect(),
                level_id,
            })),
        })),
    }
    .encode_to_vec()
}

fn encode_ping(client_intent_id: String, level_id: String, at: Pt) -> Vec<u8> {
    ClientMessage {
        kind: Some(client_message::Kind::Intent(Intent {
            client_intent_id,
            kind: Some(intent::Kind::Ping(PingIntent {
                level_id,
                position: Some(pt_to_vec2(at)),
            })),
        })),
    }
    .encode_to_vec()
}

#[cfg(test)]
mod tests;
