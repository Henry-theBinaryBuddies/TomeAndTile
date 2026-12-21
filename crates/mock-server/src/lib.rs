//! Mock game server: speaks the real game-socket protocol from recorded data.
//!
//! It applies simplified rules and checks only the GM role and token control
//! (the README lists everything it skips). It redacts token hit points and
//! result cards (monster rolls, damage, sheet warnings) per
//! viewer, filters the creature sheets in the Snapshot and withholds hidden
//! tokens and GM-only rolls from players, so the UI can exercise the
//! health-state view, the gaps in `seq` and the refusal paths; none of that
//! is security. It exists so the web UI and importers can be built before the
//! real server does, and `tt-server`'s `tests/parity.rs` keeps it honest. See
//! the crate README.
//!
//! Besides the socket it serves a small HTTP asset surface (ADR 0014):
//! `POST /campaigns/{campaign_id}/assets` stores an image in memory and
//! `GET /assets/{asset_id}.{ext}` serves it back, both with CORS enabled. The
//! mock sniffs magic bytes only (PNG, JPEG, WebP); it does NOT run the real
//! pipeline's other checks (decoding, dimension limits, re-encoding, scanning),
//! so width and height are always 0. Ids are FNV-1a, not SHA-256; clients must
//! treat `asset_id` as opaque.

pub mod dice;
#[doc(hidden)]
pub mod parity;

mod encounter;
mod tokens;
mod undo;
mod use_ability;
mod walls;

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, PathRejection};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path, State as AxumState};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use prost::Message as _;
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tt_contracts::v1::{
    client_message, event, intent, server_message, AssetRef, ChatPosted, ClientMessage, Creature,
    DiceRolled, Encounter, EncounterUpdated, Event, Heartbeat, Hello, Intent, IntentRejected, Role,
    RollResult, RollVisibility, SceneUpserted, ServerMessage, Snapshot, Token, TokenMoved,
    TokenUpserted, Vec2, WallKind, Warning,
};

use dice::{Rng, XorShift64Star};
use undo::{Before, GroupRange, UndoGroup, UndoRecord};

/// The recorded game state every connection starts from: the pregen table seed.
const FIXTURE: &str = include_str!("../../../contracts/fixtures/seeds/pregen-table.json");

/// Largest accepted WebSocket message.
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// Longest accepted chat text, in characters.
pub const MAX_CHAT_CHARS: usize = 2000;
/// Longest accepted roll label, in characters.
pub const MAX_LABEL_CHARS: usize = 120;
/// Most points in a `MoveTokenIntent` path.
pub const MAX_PATH_POINTS: usize = 256;
/// Largest absolute coordinate accepted for a token position or path point.
pub const MAX_COORDINATE: f32 = 1_000_000.0;
/// Most walls `SetWallsIntent` accepts on one scene, as in `tt-server`
/// (ADR 0021).
pub const MAX_WALLS: usize = 500;
/// Most pings one user may send in [`PING_WINDOW_MS`], as in `tt-server`
/// (#218); more are refused with `ping_throttled`.
pub const PING_BURST: usize = 3;
/// The window [`PING_BURST`] counts over, in milliseconds.
pub const PING_WINDOW_MS: i64 = 1_000;
/// Largest accepted asset upload; matches `tt_asset_pipeline::MAX_FILE_BYTES`.
pub const MAX_ASSET_BYTES: usize = 20 * 1024 * 1024;
/// Most distinct assets kept in memory; a new one beyond this is refused.
pub const MAX_STORED_ASSETS: usize = 32;
/// Events buffered per receiver before a slow client is dropped.
const BROADCAST_CAPACITY: usize = 256;
/// How often a joined connection gets a Heartbeat, the first right after the
/// Snapshot; the same as the real server (#209), so development exercises
/// the client's silence timeout.
pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(2);

/// Parse the embedded fixture. Panics only if the committed fixture is broken,
/// which a unit test guards against.
pub fn fixture_snapshot() -> Snapshot {
    serde_json::from_str(FIXTURE)
        .expect("contracts/fixtures/seeds/pregen-table.json parses as Snapshot")
}

/// State shared by every connection in the process.
struct Game {
    /// The fixture, kept for scene data and members.
    template: Snapshot,
    tokens: Vec<Token>,
    /// Running encounters, at most one per scene.
    encounters: Vec<Encounter>,
    /// Sequence of the last event emitted; 0 before any.
    seq: u64,
    /// Count of resolutions so far; numbers `resolution_id` and `roll_id`.
    resolutions: u64,
    /// Count of tokens made by `CreateTokenIntent`; numbers `token-new-<n>`.
    next_token: u64,
    /// Count of encounters started; numbers `encounter-<n>`.
    next_encounter: u64,
    /// Count of walls minted by `SetWallsIntent`; numbers `wall-<n>`.
    next_wall: u64,
    rng: Box<dyn Rng + Send>,
    /// Uploaded assets by id; memory only.
    assets: HashMap<String, StoredAsset>,
    /// The event group of every accepted intent, in seq order.
    groups: Vec<GroupRange>,
    /// Undoable groups not yet undone, oldest first. Only the last can be undone.
    undo_stack: Vec<UndoGroup>,
    /// For each token removed by an intent: whether it was hidden. The token
    /// is gone when `TokenRemoved` is filtered, so this keeps the answer
    /// (as `removed_token_hidden` in `tt-server`). Undo deletes the entry when
    /// it puts a token back.
    removed_token_hidden: HashMap<String, bool>,
    /// For each encounter ended by an intent: whether players had a copy of
    /// it (at least one visible combatant).
    removed_encounter_visible: HashMap<String, bool>,
    /// Seqs of the `EncounterUpdated` events that left the players' copy
    /// unchanged; players are not sent them (as `withheld_from_players` in
    /// `tt-server`, #207).
    withheld_from_players: HashSet<u64>,
    /// Clock time of each user's accepted pings within the last
    /// [`PING_WINDOW_MS`], for `ping_throttled` (#218).
    recent_pings: HashMap<String, Vec<i64>>,
    /// Every event so far, unfiltered, in seq order: an `EventUndone` is
    /// filtered like the event it undid.
    log: Vec<Event>,
}

impl Game {
    fn new(template: Snapshot, rng: Box<dyn Rng + Send>) -> Self {
        // Seed tokens get their live resources from their creature, as the
        // real server does at load.
        let mut tokens = template.tokens.clone();
        for t in &mut tokens {
            let sheet = template
                .creatures
                .iter()
                .find(|c| !t.creature_id.is_empty() && c.creature_id == t.creature_id);
            if let Some(c) = sheet {
                tokens::fill_live_state(t, c);
            }
        }
        Self {
            tokens,
            template,
            encounters: Vec::new(),
            seq: 0,
            resolutions: 0,
            next_token: 0,
            next_encounter: 0,
            next_wall: 0,
            rng,
            assets: HashMap::new(),
            groups: Vec::new(),
            undo_stack: Vec::new(),
            removed_token_hidden: HashMap::new(),
            removed_encounter_visible: HashMap::new(),
            withheld_from_players: HashSet::new(),
            recent_pings: HashMap::new(),
            log: Vec::new(),
        }
    }
}

struct StoredAsset {
    bytes: Bytes,
    media_type: &'static str,
    ext: &'static str,
    asset_ref: AssetRef,
}

struct Shared {
    // A std mutex is enough: it is never held across an await.
    game: Mutex<Game>,
    /// Events as the game made them, before per-viewer filtering.
    tx: broadcast::Sender<Arc<Event>>,
    /// Listener address, the fallback for building asset URLs.
    local_addr: Option<SocketAddr>,
    /// `Snapshot.server_instance`: differs per run, as in `tt-server`.
    instance: String,
}

/// Most events in `Snapshot.history`, as in `tt-server`.
const HISTORY_LIMIT: usize = 200;

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Game> {
        // Handlers do not panic while holding the lock; recover anyway.
        self.game.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Serve the mock protocol on `listener` until the task is dropped or the
/// listener fails. Randomness is seeded from the system clock.
pub async fn serve(listener: TcpListener) -> std::io::Result<()> {
    serve_with_rng(listener, Box::new(XorShift64Star::from_clock())).await
}

/// Like [`serve`] but with an injected random source, so tests are repeatable.
pub async fn serve_with_rng(
    listener: TcpListener,
    rng: Box<dyn Rng + Send>,
) -> std::io::Result<()> {
    let template = fixture_snapshot();
    let local_addr = listener.local_addr().ok();
    let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
    let shared = Arc::new(Shared {
        game: Mutex::new(Game::new(template, rng)),
        tx,
        local_addr,
        instance: format!(
            "mock-{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ),
    });
    let app = Router::new()
        .route(
            "/",
            get(|| async { "Tome & Tile mock server. WebSocket endpoint: /ws\n" }),
        )
        .route("/ws", get(ws_upgrade))
        .route(
            "/campaigns/{campaign_id}/assets",
            post(upload_asset)
                .options(preflight)
                .fallback(method_not_allowed)
                .layer(DefaultBodyLimit::max(MAX_ASSET_BYTES)),
        )
        .route(
            "/assets/{*file}",
            get(get_asset)
                .options(preflight)
                .fallback(method_not_allowed),
        )
        .with_state(shared);
    axum::serve(listener, app).await
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    AxumState(shared): AxumState<Arc<Shared>>,
) -> axum::response::Response {
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| connection(socket, shared))
}

/// Build a JSON error response with CORS.
fn http_error(status: StatusCode, code: &str, message: &str) -> Response {
    let body = serde_json::json!({ "code": code, "message": message }).to_string();
    let mut response = Response::new(axum::body::Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    cors(response)
}

/// JSON 405 for unsupported methods on the asset routes.
async fn method_not_allowed() -> Response {
    http_error(
        StatusCode::METHOD_NOT_ALLOWED,
        "method_not_allowed",
        "this route does not support that method",
    )
}

/// Allow any origin to read this response.
fn cors(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    response
}

/// Answer a CORS preflight for the asset routes.
async fn preflight() -> Response {
    let mut response = Response::new(axum::body::Body::empty());
    *response.status_mut() = StatusCode::NO_CONTENT;
    let h = response.headers_mut();
    h.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, OPTIONS"),
    );
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Authorization, Content-Type"),
    );
    h.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from_static("600"),
    );
    cors(response)
}

/// The bearer token from `Authorization: Bearer <token>`, scheme case-insensitive.
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, rest) = value.split_once(' ')?;
    let token = rest.trim();
    if !scheme.eq_ignore_ascii_case("bearer")
        || token.is_empty()
        || token.contains(char::is_whitespace)
    {
        return None;
    }
    Some(token)
}

/// Media type and file extension from the leading magic bytes.
fn sniff(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some(("image/png", "png"))
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(("image/jpeg", "jpg"))
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(("image/webp", "webp"))
    } else {
        None
    }
}

/// FNV-1a 64-bit. The real server uses SHA-256; this is only a mock id.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Base URL for asset links: the request's Host header, else the listener.
fn base_url(headers: &HeaderMap, local_addr: Option<SocketAddr>) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .filter(|h| {
            !h.is_empty()
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
        });
    match (host, local_addr) {
        (Some(host), _) => format!("http://{host}"),
        (None, Some(addr)) => format!("http://{addr}"),
        (None, None) => "http://127.0.0.1".to_string(),
    }
}

async fn upload_asset(
    AxumState(shared): AxumState<Arc<Shared>>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return http_error(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "send Authorization: Bearer <token>",
        );
    };
    if token != "gm" {
        return http_error(
            StatusCode::FORBIDDEN,
            "not_permitted",
            "only the GM may upload assets",
        );
    }
    let bytes = match body {
        Ok(bytes) => bytes,
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return http_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "file_too_large",
                &format!("file is larger than {MAX_ASSET_BYTES} bytes"),
            );
        }
        Err(_) => {
            return http_error(
                StatusCode::BAD_REQUEST,
                "bad_body",
                "could not read the request body",
            );
        }
    };
    if bytes.is_empty() {
        return http_error(StatusCode::BAD_REQUEST, "empty_file", "the file is empty");
    }
    let Some((media_type, ext)) = sniff(&bytes) else {
        return http_error(
            StatusCode::BAD_REQUEST,
            "unknown_format",
            "the mock accepts PNG, JPEG and WebP only",
        );
    };
    let asset_id = format!("mock-{:016x}", fnv1a64(&bytes));
    let url = format!(
        "{}/assets/{asset_id}.{ext}",
        base_url(&headers, shared.local_addr)
    );
    let asset_ref = {
        let mut game = shared.lock();
        if let Some(existing) = game.assets.get(&asset_id) {
            existing.asset_ref.clone()
        } else if game.assets.len() >= MAX_STORED_ASSETS {
            drop(game);
            return http_error(
                StatusCode::INSUFFICIENT_STORAGE,
                "storage_full",
                &format!("the mock keeps at most {MAX_STORED_ASSETS} assets; restart it to reset"),
            );
        } else {
            let asset_ref = AssetRef {
                asset_id: asset_id.clone(),
                media_type: media_type.to_string(),
                url,
                width: 0,
                height: 0,
            };
            game.assets.insert(
                asset_id,
                StoredAsset {
                    bytes,
                    media_type,
                    ext,
                    asset_ref: asset_ref.clone(),
                },
            );
            asset_ref
        }
    };
    let mut response = Response::new(axum::body::Body::from(asset_ref.encode_to_vec()));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/x-protobuf"),
    );
    cors(response)
}

async fn get_asset(
    AxumState(shared): AxumState<Arc<Shared>>,
    file: Result<Path<String>, PathRejection>,
) -> Response {
    let Ok(Path(file)) = file else {
        return http_error(StatusCode::NOT_FOUND, "unknown_asset", "no such asset");
    };
    let found = file.split_once('.').and_then(|(id, ext)| {
        let game = shared.lock();
        game.assets
            .get(id)
            .filter(|a| a.ext == ext)
            .map(|a| (a.bytes.clone(), a.media_type))
    });
    let Some((bytes, media_type)) = found else {
        return http_error(StatusCode::NOT_FOUND, "unknown_asset", "no such asset");
    };
    let mut response = Response::new(axum::body::Body::from(bytes));
    let h = response.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(media_type));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    cors(response)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn server_bytes(kind: server_message::Kind) -> Bytes {
    Bytes::from(ServerMessage { kind: Some(kind) }.encode_to_vec())
}

fn rejected(intent_id: &str, code: &str, message: &str) -> Bytes {
    server_bytes(server_message::Kind::IntentRejected(IntentRejected {
        client_intent_id: intent_id.to_string(),
        code: code.to_string(),
        message: message.to_string(),
    }))
}

/// Decode a binary frame as a `ClientMessage`; `None` means "close".
fn decode_client(bytes: &[u8]) -> Option<ClientMessage> {
    ClientMessage::decode(bytes).ok()
}

async fn close(mut socket: WebSocket) {
    let _ = socket.send(Message::Close(None)).await;
}

/// Who is on the other end of a socket.
#[derive(Clone, Copy)]
struct Viewer {
    user_id: &'static str,
    role: Role,
}

impl Viewer {
    /// The GM controls every token; a player the tokens that list them.
    fn controls(&self, token: &Token) -> bool {
        match self.role {
            Role::Gm => true,
            Role::Player => token.controller_user_ids.iter().any(|u| u == self.user_id),
            _ => false,
        }
    }
}

/// A copy of `token` with the hit points `viewer` may not see left unset.
/// Mirrors `redact_token` in `tt-server`; `health_state` and `conditions` stay.
fn redact_token(token: &Token, viewer: Viewer) -> Token {
    let mut t = token.clone();
    if !viewer.controls(token) {
        t.hp_current = None;
        t.hp_max = None;
        t.hp_temp = None;
        // Live resources and spent recharge abilities follow hp (#134).
        t.resources.clear();
        t.recharge_spent_ability_ids.clear();
    }
    t
}

/// Encode `event` for `viewer`: `None` when they may not receive it.
fn encode_event(shared: &Shared, event: &Event, viewer: Viewer) -> Option<Bytes> {
    let out = shared.lock().event_for(event, viewer)?;
    Some(server_bytes(server_message::Kind::Event(out)))
}

async fn connection(mut socket: WebSocket, shared: Arc<Shared>) {
    // Phase 1: the first binary frame must be Hello.
    let hello = loop {
        match socket.recv().await {
            Some(Ok(Message::Binary(bytes))) => match decode_client(&bytes) {
                Some(ClientMessage {
                    kind: Some(client_message::Kind::Hello(hello)),
                }) => break hello,
                _ => return close(socket).await,
            },
            Some(Ok(Message::Text(_) | Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return,
        }
    };
    let (viewer, snapshot, mut rx) = join(&shared, &hello);
    if socket.send(Message::Binary(snapshot)).await.is_err() {
        return;
    }

    // Phase 2: intents up, broadcast events down, a Heartbeat every
    // HEARTBEAT_EVERY. Its first tick fires at once, after the Snapshot.
    let mut heartbeat = tokio::time::interval(HEARTBEAT_EVERY);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                let bytes = server_bytes(server_message::Kind::Heartbeat(Heartbeat {}));
                if socket.send(Message::Binary(bytes)).await.is_err() {
                    return;
                }
            }
            incoming = socket.recv() => {

                let bytes = match incoming {
                    Some(Ok(Message::Binary(bytes))) => bytes,
                    Some(Ok(Message::Text(_) | Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => return,
                };
                let Some(message) = decode_client(&bytes) else {
                    return close(socket).await;
                };
                let reply = match message.kind {
                    Some(client_message::Kind::Intent(intent)) => {
                        handle_intent(&shared, viewer.user_id, intent)
                    }
                    // No media server here: refuse as the real server does
                    // when media is off. The request has no id, so the
                    // refusal has an empty `client_intent_id`.
                    Some(client_message::Kind::MediaTokenRequest(_)) => Some(rejected(
                        "",
                        "media_not_configured",
                        "the mock server has no media server",
                    )),
                    // Hello after Hello is ignored.
                    _ => None,
                };
                if let Some(reply) = reply {
                    if socket.send(Message::Binary(reply)).await.is_err() {
                        return;
                    }
                }
            }
            outgoing = rx.recv() => match outgoing {
                Ok(event) => {
                    if let Some(bytes) = encode_event(&shared, &event, viewer) {
                        if socket.send(Message::Binary(bytes)).await.is_err() {
                            return;
                        }
                    }
                }
                // A client too slow to keep up is dropped; it can reconnect
                // and get a fresh Snapshot instead of a gapped event stream.
                Err(broadcast::error::RecvError::Lagged(_)) => return close(socket).await,
                Err(broadcast::error::RecvError::Closed) => return,
            },
        }
    }
}

/// Complete `Hello`: build the Snapshot and subscribe to events under one lock
/// so the client sees neither a gap nor a duplicate between the two.
fn join(shared: &Shared, hello: &Hello) -> (Viewer, Bytes, broadcast::Receiver<Arc<Event>>) {
    let game = shared.lock();
    let rx = shared.tx.subscribe();
    let (user_id, role) = identity(hello);
    let viewer = Viewer { user_id, role };
    let mut snapshot = game.template.clone();
    snapshot.seq = game.seq;
    snapshot.user_id = user_id.to_string();
    snapshot.role = role as i32;
    game.fill_snapshot(&mut snapshot, viewer);
    snapshot.server_instance = shared.instance.clone();
    let bytes = server_bytes(server_message::Kind::Snapshot(snapshot));
    (viewer, bytes, rx)
}

/// Mock identity rule: session token "gm" is the GM, anything else a player.
fn identity(hello: &Hello) -> (&'static str, Role) {
    if hello.session_token == "gm" {
        ("mock-gm", Role::Gm)
    } else {
        ("mock-player", Role::Player)
    }
}

/// Apply one intent. Returns a direct reply (a rejection) for the sender, or
/// `None` when the outcome was broadcast as events.
fn handle_intent(shared: &Shared, user_id: &str, intent: Intent) -> Option<Bytes> {
    let id = intent.client_intent_id.clone();
    let mut game = shared.lock();
    match game.apply_intent(user_id, intent) {
        Ok(events) => {
            // Sent while the lock is held so every client sees events in seq
            // order, and one intent's events stay consecutive. No receivers
            // (nobody joined) is not an error.
            for event in events {
                let _ = shared.tx.send(Arc::new(event));
            }
            None
        }
        Err((code, message)) => Some(rejected(&id, code, &message)),
    }
}

impl Game {
    /// Run `kind` and return what it did, before any event is numbered.
    fn dispatch(&mut self, user_id: &str, kind: Option<&intent::Kind>) -> Result<Group, Rejection> {
        match kind {
            Some(intent::Kind::MoveToken(m)) => self.move_token(user_id, m),
            Some(intent::Kind::Chat(c)) => self.chat(user_id, c.text.as_str()).map(Group::one),
            Some(intent::Kind::RollDice(r)) => self.roll_dice(user_id, r).map(Group::one),
            Some(intent::Kind::UseAbility(u)) => self.use_ability(user_id, u),
            Some(intent::Kind::StartEncounter(s)) => self.start_encounter(user_id, s),
            Some(intent::Kind::EndTurn(e)) => self.end_turn(user_id, e),
            Some(intent::Kind::SetInitiative(s)) => self.set_initiative(user_id, s),
            Some(intent::Kind::Undo(u)) => self.undo(user_id, u),
            Some(intent::Kind::SetHitPoints(s)) => self.set_hit_points(user_id, s),
            Some(intent::Kind::SetLevelBackground(b)) => {
                self.set_level_background(user_id, b).map(Group::one)
            }
            Some(intent::Kind::CreateToken(c)) => self.create_token(user_id, c),
            Some(intent::Kind::RemoveToken(r)) => self.remove_token(user_id, r),
            Some(intent::Kind::SetConditions(c)) => self.set_conditions(user_id, c),
            Some(intent::Kind::EndEncounter(e)) => self.end_encounter(user_id, e),
            Some(intent::Kind::Ping(p)) => self.ping(user_id, p, now_ms()).map(Group::one),
            Some(intent::Kind::SetWalls(w)) => self.set_walls(user_id, w).map(Group::one),
            Some(intent::Kind::SetDoor(d)) => self.set_door(user_id, d).map(Group::one),
            None => Err(("malformed_intent", "the intent has no kind".to_string())),
            Some(intent::Kind::SetControllers(_)) => Err((
                "not_supported_by_mock",
                "the mock server does not support this intent".to_string(),
            )),
        }
    }

    /// Apply one intent and number its events (unfiltered, as the log would
    /// hold them). A rejection changes nothing.
    fn apply_intent(&mut self, user_id: &str, intent: Intent) -> Result<Vec<Event>, Rejection> {
        // The players' copy of each running encounter before the intent, to
        // withhold an update that leaves it unchanged (#207).
        let mut players_copies: HashMap<String, Option<Encounter>> = self
            .encounters
            .iter()
            .map(|e| (e.encounter_id.clone(), self.encounter_for_players(e)))
            .collect();
        let group = self.dispatch(user_id, intent.kind.as_ref())?;
        let id = intent.client_intent_id;
        let first = self.seq + 1;
        let mut events = Vec::with_capacity(group.events.len());
        for (kind, warnings) in group.events {
            self.seq += 1;
            let scene_id = match &kind {
                event::Kind::SceneUpserted(u) => u
                    .scene
                    .as_ref()
                    .map(|s| s.scene_id.clone())
                    .unwrap_or_default(),
                // The scene of the pinged level, as in `tt-server`.
                event::Kind::Pinged(p) => self
                    .template
                    .scenes
                    .iter()
                    .find(|s| s.levels.iter().any(|l| l.level_id == p.level_id))
                    .map(|s| s.scene_id.clone())
                    .unwrap_or_default(),
                _ => self
                    .template
                    .scenes
                    .first()
                    .map(|s| s.scene_id.clone())
                    .unwrap_or_default(),
            };
            if let event::Kind::EncounterUpdated(u) = &kind {
                if let Some(enc) = u.encounter.as_ref() {
                    let copy = self.encounter_for_players(enc);
                    let before = players_copies.insert(enc.encounter_id.clone(), copy.clone());
                    if before.flatten() == copy {
                        self.withheld_from_players.insert(self.seq);
                    }
                }
            }
            events.push(Event {
                seq: self.seq,
                at_ms: now_ms(),
                scene_id,
                actor_user_id: user_id.to_string(),
                client_intent_id: id.clone(),
                warnings,
                kind: Some(kind),
            });
        }
        let last = self.seq;
        self.groups.push(GroupRange {
            first,
            last,
            undoable: group.undo.is_some(),
            undone: false,
        });
        if let Some(record) = group.undo {
            self.undo_stack.push(UndoGroup {
                first_seq: first,
                record,
            });
        }
        self.log.extend(events.iter().cloned());
        Ok(events)
    }
}

type Rejection = (&'static str, String);

/// An event body plus the warnings that ride on `Event.warnings`.
type Outcome = (event::Kind, Vec<Warning>);

/// The events one intent produced, in order, and what undoing them restores.
struct Group {
    events: Vec<Outcome>,
    /// `Some` for an undoable group (`UndoIntent` in session.proto).
    undo: Option<UndoRecord>,
}

impl Group {
    /// A single event with no warnings, not undoable.
    fn one(kind: event::Kind) -> Self {
        Self {
            events: vec![(kind, Vec::new())],
            undo: None,
        }
    }
}

/// The GM's mock user id; any other user is a player.
const GM_USER: &str = "mock-gm";

fn warning(code: &str, message: String) -> Warning {
    Warning {
        code: code.to_string(),
        message,
    }
}

fn not_permitted(message: &str) -> Rejection {
    ("not_permitted", message.to_string())
}

impl Game {
    /// Refuse anyone but the GM.
    fn gm_only(&self, user_id: &str, message: &str) -> Result<(), Rejection> {
        if user_id == GM_USER {
            Ok(())
        } else {
            Err(not_permitted(message))
        }
    }

    /// Index of a token the sender may act with: any token for the GM, a
    /// visible token that lists them as a controller for a player. A player
    /// naming a missing token gets `not_permitted`, the GM `unknown_token`.
    fn controlled_token(&self, user_id: &str, token_id: &str) -> Result<usize, Rejection> {
        let found = self.tokens.iter().position(|t| t.token_id == token_id);
        match found {
            Some(i)
                if user_id == GM_USER
                    || (!self.tokens[i].hidden
                        && self.tokens[i]
                            .controller_user_ids
                            .iter()
                            .any(|c| c == user_id)) =>
            {
                Ok(i)
            }
            Some(_) => Err(not_permitted("you do not control that token")),
            None if user_id == GM_USER => Err(("unknown_token", format!("no token {token_id:?}"))),
            None => Err(not_permitted("you do not control that token")),
        }
    }
    /// May this viewer receive the full sheet of `creature`? Mirrors
    /// `creature_visible` in `tt-server`: the GM; the owner; and controllers of
    /// a visible token linked to it.
    fn creature_visible(&self, creature: &Creature, user_id: &str, role: Role) -> bool {
        match role {
            Role::Gm => true,
            Role::Player => {
                (!creature.owner_user_id.is_empty() && creature.owner_user_id == user_id)
                    || self.tokens.iter().any(|t| {
                        !t.hidden
                            && !t.creature_id.is_empty()
                            && t.creature_id == creature.creature_id
                            && t.controller_user_ids.iter().any(|u| u == user_id)
                    })
            }
            _ => false,
        }
    }

    /// Mirrors `token_sheet_visible` in `tt-server`.
    fn token_sheet_visible(&self, token_id: &str, viewer: Viewer) -> bool {
        self.tokens
            .iter()
            .find(|t| t.token_id == token_id)
            .and_then(|t| {
                self.template
                    .creatures
                    .iter()
                    .find(|c| c.creature_id == t.creature_id)
            })
            .is_some_and(|c| self.creature_visible(c, viewer.user_id, viewer.role))
    }

    /// Mirrors `redact_roll` in `tt-server`: a roll by a creature the viewer
    /// cannot see keeps its total and flags but loses dice, modifiers and
    /// notation.
    fn redact_roll(&self, roll: &mut RollResult, viewer: Viewer) {
        if roll.roller_creature_id.is_empty() {
            return;
        }
        let visible = self
            .template
            .creatures
            .iter()
            .find(|c| c.creature_id == roll.roller_creature_id)
            .is_some_and(|c| self.creature_visible(c, viewer.user_id, viewer.role));
        if !visible {
            roll.dice.clear();
            roll.modifiers.clear();
            roll.notation.clear();
        }
    }

    /// Is the token there and not hidden?
    fn token_visible(&self, token_id: &str) -> bool {
        self.tokens
            .iter()
            .any(|t| t.token_id == token_id && !t.hidden)
    }

    /// Players see an encounter (their copy of it) if at least one of its
    /// combatants is a known, non-hidden token (as in `tt-server`, #207).
    fn encounter_visible_to_players(&self, encounter: &Encounter) -> bool {
        encounter
            .combatants
            .iter()
            .any(|c| self.token_visible(&c.token_id))
    }

    /// The players' copy of `encounter`, as `encounter_for_players` in
    /// `tt-server` (#207, ADR 0019): visible combatants only, `order`
    /// renumbered, `turn_index` remapped or one past the end while a left-out
    /// combatant has the turn; `None` when every combatant is hidden.
    fn encounter_for_players(&self, encounter: &Encounter) -> Option<Encounter> {
        let cur = encounter.turn_index as usize;
        let mut turn_index = None;
        let mut kept = Vec::with_capacity(encounter.combatants.len());
        for (i, c) in encounter.combatants.iter().enumerate() {
            if !self.token_visible(&c.token_id) {
                continue;
            }
            if i == cur {
                turn_index = Some(kept.len());
            }
            let mut c = c.clone();
            c.order = u32::try_from(kept.len()).unwrap_or(u32::MAX);
            kept.push(c);
        }
        if kept.is_empty() {
            return None;
        }
        let turn_index = turn_index.unwrap_or(kept.len());
        Some(Encounter {
            turn_index: u32::try_from(turn_index).unwrap_or(u32::MAX),
            combatants: kept,
            ..encounter.clone()
        })
    }

    /// Fill the per-viewer parts of a Snapshot: tokens (hidden ones only for
    /// the GM, hit points per `redact_token`), encounters and creature sheets.
    fn fill_snapshot(&self, snapshot: &mut Snapshot, viewer: Viewer) {
        let gm = viewer.role == Role::Gm;
        snapshot.tokens = self
            .tokens
            .iter()
            .filter(|t| gm || !t.hidden)
            .map(|t| redact_token(t, viewer))
            .collect();
        snapshot.encounters = if gm {
            self.encounters.clone()
        } else {
            self.encounters
                .iter()
                .filter_map(|e| self.encounter_for_players(e))
                .collect()
        };
        snapshot.creatures = self
            .template
            .creatures
            .iter()
            .filter(|c| self.creature_visible(c, viewer.user_id, viewer.role))
            .cloned()
            .collect();
        snapshot.history = self.history_for(viewer);
    }

    /// The chat log as this viewer would have received it live: the last
    /// `HISTORY_LIMIT` chat, dice, result and undo-of-those events, oldest
    /// first, each through `event_for` (the shape of `history_for` in
    /// `tt-server`).
    fn history_for(&self, viewer: Viewer) -> Vec<Event> {
        let chat_kind = |k: &Option<event::Kind>| {
            matches!(
                k,
                Some(
                    event::Kind::ChatPosted(_)
                        | event::Kind::DiceRolled(_)
                        | event::Kind::ResolutionUpdated(_)
                )
            )
        };
        let mut out: Vec<Event> = self
            .log
            .iter()
            .rev()
            .filter(|e| match &e.kind {
                Some(event::Kind::EventUndone(u)) => self
                    .log
                    .iter()
                    .find(|o| o.seq == u.undone_seq)
                    .is_some_and(|o| chat_kind(&o.kind)),
                k => chat_kind(k),
            })
            .filter_map(|e| self.event_for(e, viewer))
            .take(HISTORY_LIMIT)
            .collect();
        out.reverse();
        out
    }

    /// The version of `event` this viewer may receive, or `None`. The shape
    /// of `tt-server`'s `event_for`, for the hidden-information rules the mock
    /// mimics (the README lists them): hidden tokens and their moves, removal
    /// and resolutions; GM-only rolls; hidden combatants in encounters.
    /// This is for the UI to see the real gaps in `seq`, not security.
    fn event_for(&self, event: &Event, viewer: Viewer) -> Option<Event> {
        let gm = viewer.role == Role::Gm;
        let mut out = event.clone();
        match &event.kind {
            Some(event::Kind::TokenUpserted(u)) => {
                let token = u.token.as_ref()?;
                if token.hidden && !gm {
                    return None;
                }
                out.kind = Some(event::Kind::TokenUpserted(TokenUpserted {
                    token: Some(redact_token(token, viewer)),
                }));
                // Warnings on a token event describe the creature's sheet:
                // only for viewers who may see it (mirrors `tt-server`, #133).
                if !gm && !self.token_sheet_visible(&token.token_id, viewer) {
                    out.warnings.clear();
                }
            }
            // The token is gone, so the game kept whether it was hidden.
            Some(event::Kind::TokenRemoved(r)) => {
                if !(gm || self.removed_token_hidden.get(&r.token_id) == Some(&false)) {
                    return None;
                }
            }
            Some(event::Kind::TokenMoved(m)) => {
                if !(gm || self.token_visible(&m.token_id)) {
                    return None;
                }
            }
            // Only an explicit PUBLIC roll is shared; a public roll of a
            // creature the viewer cannot see loses its dice and modifiers.
            Some(event::Kind::DiceRolled(d)) if !gm => {
                let roll = d.roll.as_ref()?;
                if roll.visibility != RollVisibility::Public as i32 {
                    return None;
                }
                if let Some(event::Kind::DiceRolled(d)) = out.kind.as_mut() {
                    if let Some(roll) = d.roll.as_mut() {
                        self.redact_roll(roll, viewer);
                    }
                }
            }
            // Players get their copy, or nothing when they have none or the
            // update left it unchanged (#207).
            Some(event::Kind::EncounterUpdated(u)) if !gm => {
                if self.withheld_from_players.contains(&event.seq) {
                    return None;
                }
                let copy = self.encounter_for_players(u.encounter.as_ref()?)?;
                out.kind = Some(event::Kind::EncounterUpdated(EncounterUpdated {
                    encounter: Some(copy),
                }));
            }
            Some(event::Kind::EncounterEnded(e)) => {
                if !(gm || self.removed_encounter_visible.get(&e.encounter_id) == Some(&true)) {
                    return None;
                }
            }
            // Everyone sees a resolution unless its source or a target token
            // is hidden (or unknown); result cards never show a stat block
            // the viewer cannot see (mirrors `tt-server`, #133).
            Some(event::Kind::ResolutionUpdated(u)) if !gm => {
                let r = u.resolution.as_ref()?;
                if !(self.token_visible(&r.source_token_id)
                    && r.outcomes.iter().all(|o| self.token_visible(&o.token_id)))
                {
                    return None;
                }
                self.redact_resolution_event(&mut out, viewer);
            }
            // Exactly the viewers who may receive the undone original,
            // judged now. An original not in the log is GM only.
            Some(event::Kind::EventUndone(u)) if !gm => {
                let original = self.log.iter().find(|e| e.seq == u.undone_seq)?;
                let visible = match &original.kind {
                    // A removed token that undo put back is judged by the
                    // restored token, not by the flag kept for removed ones.
                    Some(event::Kind::TokenRemoved(r))
                        if self.tokens.iter().any(|t| t.token_id == r.token_id) =>
                    {
                        self.token_visible(&r.token_id)
                    }
                    _ => self.event_for(original, viewer).is_some(),
                };
                if !visible {
                    return None;
                }
            }
            // Sheets go only to viewers who may see them, as in the Snapshot.
            Some(event::Kind::CreatureUpserted(c)) => {
                let creature = c.creature.as_ref()?;
                if !self.creature_visible(creature, viewer.user_id, viewer.role) {
                    return None;
                }
            }
            _ => {}
        }
        Some(out)
    }

    /// Mirrors `redact_resolution_event` in `tt-server` (#133): rolls by
    /// unseen creatures lose their dice; a target whose sheet is unseen
    /// loses `damage`; source-sheet warnings (`not_enough_resource`,
    /// `too_many_targets`, `out_of_range`, `ability_recharging`) need the
    /// source's sheet and `condition_immune` the named target's.
    fn redact_resolution_event(&self, out: &mut Event, viewer: Viewer) {
        let Some(event::Kind::ResolutionUpdated(ru)) = out.kind.as_mut() else {
            return;
        };
        let Some(res) = ru.resolution.as_mut() else {
            return;
        };
        let source_visible = self.token_sheet_visible(&res.source_token_id, viewer);
        for outcome in &mut res.outcomes {
            for roll in outcome
                .roll
                .iter_mut()
                .chain(outcome.damage_rolls.iter_mut())
                .chain(outcome.healing_rolls.iter_mut())
            {
                self.redact_roll(roll, viewer);
            }
            let has_sheet = self
                .tokens
                .iter()
                .find(|t| t.token_id == outcome.token_id)
                .is_some_and(|t| !t.creature_id.is_empty());
            if has_sheet && !self.token_sheet_visible(&outcome.token_id, viewer) {
                outcome.damage.clear();
            }
        }
        let outcomes = res.outcomes.clone();
        let keep = |w: &Warning| match w.code.as_str() {
            "not_enough_resource" | "too_many_targets" | "out_of_range" | "ability_recharging" => {
                source_visible
            }
            "condition_immune" => outcomes
                .iter()
                .find(|o| w.message.starts_with(&format!("token {} ", o.token_id)))
                .is_some_and(|o| self.token_sheet_visible(&o.token_id, viewer)),
            _ => true,
        };
        res.warnings.retain(keep);
        out.warnings.retain(keep);
    }

    /// Checks in the real server's order: permission (a player moves only a
    /// visible token that lists them; a missing one is `not_permitted` too),
    /// `unknown_token` (GM), `not_your_turn` (a player's combatant off its
    /// turn, #208), `empty_path`, `path_too_long`, `bad_coordinate`,
    /// `unknown_level`, `blocked_by_wall` (a player's path touches a wall
    /// that blocks movement, ADR 0021; `mock-gm` is never checked).
    fn move_token(
        &mut self,
        user_id: &str,
        m: &tt_contracts::v1::MoveTokenIntent,
    ) -> Result<Group, Rejection> {
        let index = self.controlled_token(user_id, &m.token_id)?;
        self.check_move_turn(user_id, &m.token_id)?;
        if m.path.is_empty() {
            return Err(("empty_path", "path has no waypoints".to_string()));
        }
        if m.path.len() > MAX_PATH_POINTS {
            return Err((
                "path_too_long",
                format!("path has more than {MAX_PATH_POINTS} waypoints"),
            ));
        }
        let in_range = |v: f32| v.is_finite() && v.abs() <= MAX_COORDINATE;
        if !m.path.iter().all(|p| in_range(p.x) && in_range(p.y)) {
            return Err((
                "bad_coordinate",
                format!("coordinates must be finite and within {MAX_COORDINATE} units"),
            ));
        }
        let scene = self
            .template
            .scenes
            .iter()
            .find(|s| s.scene_id == self.tokens[index].scene_id);
        if !m.level_id.is_empty() {
            if let Some(scene) = scene {
                if !scene.levels.iter().any(|l| l.level_id == m.level_id) {
                    return Err((
                        "unknown_level",
                        format!("no level {:?} in this scene", m.level_id),
                    ));
                }
            }
        }
        let start = self.tokens[index].position.unwrap_or(m.path[0]);
        // The wall check (ADR 0021), kept for parity: the second named
        // exception to "no rules in the mock", after the turn check.
        if user_id != GM_USER {
            if let Some(scene) = scene {
                let mut levels = vec![self.tokens[index].level_id.as_str()];
                if !m.level_id.is_empty() {
                    levels.push(m.level_id.as_str());
                }
                let applying = walls::walls_on_levels(scene, &levels);
                if let Some((leg, wall)) = walls::first_blocking(Some(&start), &m.path, &applying) {
                    return Err((
                        "blocked_by_wall",
                        format!(
                            "wall {:?} blocks leg {leg} of the path",
                            applying[wall].wall_id
                        ),
                    ));
                }
            }
        }
        let (cell_size, feet_per_cell) = scene
            .and_then(|s| s.grid.as_ref())
            .map(|g| (g.cell_size, g.feet_per_cell))
            .unwrap_or((0.0, 0.0));
        let destination = m.path[m.path.len() - 1];
        let token = &mut self.tokens[index];
        let before = token.clone();
        let distance_feet = path_distance_feet(&start, &m.path, cell_size, feet_per_cell);
        token.position = Some(destination);
        if !m.level_id.is_empty() {
            token.level_id = m.level_id.clone();
        }
        let mut group = Group::one(event::Kind::TokenMoved(TokenMoved {
            token_id: m.token_id.clone(),
            path: m.path.clone(),
            level_id: m.level_id.clone(),
            distance_feet,
        }));
        group.undo = Some(UndoRecord {
            moved: true,
            before: vec![Before {
                token_id: m.token_id.clone(),
                token: Some(before),
            }],
        });
        Ok(group)
    }

    /// The text is trimmed; nothing left is `empty_chat`; the length limit
    /// counts the text as sent.
    fn chat(&mut self, user_id: &str, text: &str) -> Result<event::Kind, Rejection> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(("empty_chat", "chat text is empty".to_string()));
        }
        if text.chars().count() > MAX_CHAT_CHARS {
            return Err((
                "chat_too_long",
                format!("chat text is longer than {MAX_CHAT_CHARS} characters"),
            ));
        }
        Ok(event::Kind::ChatPosted(ChatPosted {
            user_id: user_id.to_string(),
            text: trimmed.to_string(),
        }))
    }

    /// `PingIntent` (#218), for the GM and the player alike (the mock has no
    /// spectators). Refusals in the real server's order: `unknown_level` (no
    /// scene has it), `bad_coordinate` (no position, or not finite and within
    /// [`MAX_COORDINATE`]), `ping_throttled` (already [`PING_BURST`] pings in
    /// the last [`PING_WINDOW_MS`] by `now_ms`). Not undoable.
    fn ping(
        &mut self,
        user_id: &str,
        p: &tt_contracts::v1::PingIntent,
        now_ms: i64,
    ) -> Result<event::Kind, Rejection> {
        let known = self
            .template
            .scenes
            .iter()
            .any(|s| s.levels.iter().any(|l| l.level_id == p.level_id));
        if !known {
            return Err(("unknown_level", format!("no level {:?}", p.level_id)));
        }
        let in_range = |v: f32| v.is_finite() && v.abs() <= MAX_COORDINATE;
        let position = match p.position {
            Some(v) if in_range(v.x) && in_range(v.y) => v,
            _ => {
                return Err((
                    "bad_coordinate",
                    format!("the position must be finite and within {MAX_COORDINATE} units"),
                ))
            }
        };
        let recent = |t: &i64| now_ms.saturating_sub(*t) < PING_WINDOW_MS;
        let count = self
            .recent_pings
            .get(user_id)
            .map_or(0, |ts| ts.iter().filter(|t| recent(t)).count());
        if count >= PING_BURST {
            return Err((
                "ping_throttled",
                format!("at most {PING_BURST} pings per {PING_WINDOW_MS} ms"),
            ));
        }
        let stamps = self.recent_pings.entry(user_id.to_string()).or_default();
        stamps.retain(recent);
        stamps.push(now_ms);
        Ok(event::Kind::Pinged(tt_contracts::v1::Pinged {
            level_id: p.level_id.clone(),
            position: Some(position),
        }))
    }

    fn set_level_background(
        &mut self,
        user_id: &str,
        b: &tt_contracts::v1::SetLevelBackgroundIntent,
    ) -> Result<event::Kind, Rejection> {
        if user_id != "mock-gm" {
            return Err((
                "not_permitted",
                "only the GM may set a level background".to_string(),
            ));
        }
        let Some(scene) = self
            .template
            .scenes
            .iter_mut()
            .find(|s| s.scene_id == b.scene_id)
        else {
            return Err(("unknown_scene", format!("no scene {:?}", b.scene_id)));
        };
        let Some(level) = scene.levels.iter_mut().find(|l| l.level_id == b.level_id) else {
            return Err(("unknown_level", format!("no level {:?}", b.level_id)));
        };
        let background = if b.asset_id.is_empty() {
            None
        } else {
            match self.assets.get(&b.asset_id) {
                Some(asset) => Some(asset.asset_ref.clone()),
                None => return Err(("unknown_asset", format!("no asset {:?}", b.asset_id))),
            }
        };
        level.background = background;
        Ok(event::Kind::SceneUpserted(SceneUpserted {
            scene: Some(scene.clone()),
        }))
    }

    /// GM only (ADR 0021): replace every wall of a scene, minting `wall-<n>`
    /// for an empty `wall_id`. Refusals in the real server's order, each over
    /// the whole list: `not_permitted`, `unknown_scene`, `too_many_walls`,
    /// `unknown_wall` (an id not in the scene, or twice), `bad_coordinate`,
    /// `bad_wall`, `unknown_level`. Not undoable.
    fn set_walls(
        &mut self,
        user_id: &str,
        s: &tt_contracts::v1::SetWallsIntent,
    ) -> Result<event::Kind, Rejection> {
        self.gm_only(user_id, "only the GM may set walls")?;
        let Some(index) = self
            .template
            .scenes
            .iter()
            .position(|x| x.scene_id == s.scene_id)
        else {
            return Err(("unknown_scene", format!("no scene {:?}", s.scene_id)));
        };
        if s.walls.len() > MAX_WALLS {
            return Err((
                "too_many_walls",
                format!("a scene may have at most {MAX_WALLS} walls"),
            ));
        }
        let scene = &self.template.scenes[index];
        let mut seen: Vec<&str> = Vec::new();
        for (i, w) in s.walls.iter().enumerate() {
            if w.wall_id.is_empty() {
                continue;
            }
            if !scene.walls.iter().any(|x| x.wall_id == w.wall_id) || seen.contains(&&*w.wall_id) {
                return Err((
                    "unknown_wall",
                    format!("walls[{i}]: unknown or repeated wall {:?}", w.wall_id),
                ));
            }
            seen.push(&w.wall_id);
        }
        let in_range = |v: &Vec2| {
            v.x.is_finite()
                && v.y.is_finite()
                && v.x.abs() <= MAX_COORDINATE
                && v.y.abs() <= MAX_COORDINATE
        };
        if let Some(i) = s
            .walls
            .iter()
            .position(|w| !w.a.iter().chain(w.b.iter()).all(in_range))
        {
            return Err((
                "bad_coordinate",
                format!("walls[{i}]: coordinates must be finite and within {MAX_COORDINATE} units"),
            ));
        }
        let bad = |w: &tt_contracts::v1::Wall| match (w.a.as_ref(), w.b.as_ref()) {
            (Some(a), Some(b)) => {
                (walls::q(a.x), walls::q(a.y)) == (walls::q(b.x), walls::q(b.y))
                    || !matches!(
                        WallKind::try_from(w.kind),
                        Ok(WallKind::Wall | WallKind::Door | WallKind::Window | WallKind::Terrain)
                    )
                    || (w.open && w.kind != WallKind::Door as i32)
            }
            _ => true,
        };
        if let Some(i) = s.walls.iter().position(bad) {
            return Err(("bad_wall", format!("walls[{i}]: not a usable wall")));
        }
        if let Some(i) = s.walls.iter().position(|w| {
            !w.level_id.is_empty() && !scene.levels.iter().any(|l| l.level_id == w.level_id)
        }) {
            return Err((
                "unknown_level",
                format!(
                    "walls[{i}]: no level {:?} in this scene",
                    s.walls[i].level_id
                ),
            ));
        }
        let mut list = s.walls.clone();
        for w in &mut list {
            if w.wall_id.is_empty() {
                self.next_wall += 1;
                w.wall_id = format!("wall-{}", self.next_wall);
            }
        }
        let scene = &mut self.template.scenes[index];
        scene.walls = list;
        Ok(event::Kind::SceneUpserted(SceneUpserted {
            scene: Some(scene.clone()),
        }))
    }

    /// GM only (ADR 0021): open or close one door. Refusals:
    /// `not_permitted`, `unknown_scene`, `unknown_wall`, `not_a_door`. Not
    /// undoable.
    fn set_door(
        &mut self,
        user_id: &str,
        d: &tt_contracts::v1::SetDoorIntent,
    ) -> Result<event::Kind, Rejection> {
        self.gm_only(user_id, "only the GM may open or close doors")?;
        let Some(scene) = self
            .template
            .scenes
            .iter_mut()
            .find(|x| x.scene_id == d.scene_id)
        else {
            return Err(("unknown_scene", format!("no scene {:?}", d.scene_id)));
        };
        let Some(wall) = scene.walls.iter_mut().find(|w| w.wall_id == d.wall_id) else {
            return Err(("unknown_wall", format!("no wall {:?}", d.wall_id)));
        };
        if wall.kind != WallKind::Door as i32 {
            return Err(("not_a_door", format!("wall {:?} is not a door", d.wall_id)));
        }
        wall.open = d.open;
        Ok(event::Kind::SceneUpserted(SceneUpserted {
            scene: Some(scene.clone()),
        }))
    }

    /// A label over 120 characters is `label_too_long`, bad dice a `dice_*`
    /// code (the real server's, see `dice.rs`). Only the GM can hide a roll
    /// (`GM_ONLY`); everyone else's is public.
    fn roll_dice(
        &mut self,
        user_id: &str,
        r: &tt_contracts::v1::RollDiceIntent,
    ) -> Result<event::Kind, Rejection> {
        if r.label.chars().count() > MAX_LABEL_CHARS {
            return Err((
                "label_too_long",
                format!("label is longer than {MAX_LABEL_CHARS} characters"),
            ));
        }
        let notation = dice::parse_notation(&r.notation).map_err(|e| (e.code(), e.message()))?;
        let mode = tt_contracts::v1::RollMode::try_from(r.mode)
            .unwrap_or(tt_contracts::v1::RollMode::Unspecified);
        let roll_id = format!("roll-{}", self.seq + 1);
        let mut roll = dice::roll(
            self.rng.as_mut(),
            &notation,
            mode,
            roll_id,
            user_id,
            r.label.clone(),
        );
        if user_id == GM_USER && r.visibility == RollVisibility::GmOnly as i32 {
            roll.visibility = RollVisibility::GmOnly as i32;
        }
        Ok(event::Kind::DiceRolled(DiceRolled { roll: Some(roll) }))
    }
}

/// Sum of straight-line segment lengths from `start` through `path`, in feet.
fn path_distance_feet(start: &Vec2, path: &[Vec2], cell_size: f32, feet_per_cell: f32) -> f32 {
    if cell_size <= 0.0 {
        return 0.0;
    }
    let mut prev = (f64::from(start.x), f64::from(start.y));
    let mut units = 0.0_f64;
    for p in path {
        let next = (f64::from(p.x), f64::from(p.y));
        units += ((next.0 - prev.0).powi(2) + (next.1 - prev.1).powi(2)).sqrt();
        prev = next;
    }
    (units / f64::from(cell_size) * f64::from(feet_per_cell)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use tt_contracts::v1::{effect_step, EffectStep, HealthState, HitOutcome, UseAbilityIntent};

    #[test]
    fn fixture_parses_into_snapshot() {
        let snapshot = fixture_snapshot();
        assert_eq!(snapshot.seq, 0);
        assert_eq!(snapshot.members.len(), 2);
        assert_eq!(snapshot.scenes.len(), 1);
        assert_eq!(snapshot.scenes[0].scene_id, snapshot.active_scene_id);
        assert_eq!(snapshot.scenes[0].levels.len(), 1);
        assert!(snapshot.scenes[0].walls.is_empty());
        let grid = snapshot.scenes[0].grid.as_ref().unwrap();
        assert_eq!(grid.cell_size, 70.0);
        assert_eq!(grid.feet_per_cell, 5.0);
        assert_eq!(snapshot.tokens.len(), 8);
        assert_eq!(snapshot.creatures.len(), 7);
        let aria = &snapshot.tokens[0];
        assert_eq!(aria.name, "Aria");
        assert_eq!(aria.hp_current, Some(24));
        assert_eq!(aria.controller_user_ids, ["mock-player"]);
        let goblin = &snapshot.tokens[1];
        assert_eq!(goblin.name, "Goblin");
        assert_eq!(goblin.hp_current, Some(9));
        assert_eq!(goblin.hp_max, Some(9));
        assert!(goblin.controller_user_ids.is_empty());
        assert_eq!(goblin.health_state, HealthState::Healthy as i32);
    }

    /// Rolls every die as 1.
    struct Ones;

    impl Rng for Ones {
        fn next_u64(&mut self) -> u64 {
            0
        }
    }

    fn game() -> Game {
        Game::new(fixture_snapshot(), Box::new(Ones))
    }

    fn use_ability(game: &mut Game, source: &str, ability: &str, target: &str) -> Group {
        let u = UseAbilityIntent {
            source_token_id: source.to_string(),
            ability_id: ability.to_string(),
            target_token_ids: vec![target.to_string()],
            ..Default::default()
        };
        game.use_ability(GM_USER, &u).expect("the ability resolves")
    }

    #[test]
    fn a_target_with_no_hit_points_gets_a_warning_and_keeps_its_state() {
        let mut game = game();
        let goblin = game
            .tokens
            .iter_mut()
            .find(|t| t.token_id == "token-goblin")
            .unwrap();
        goblin.hp_current = None;
        goblin.hp_max = None;

        // Healing: the roll is on the card, nothing is restored (healing 0)
        // and nothing applied. Only the caster's token is upserted (it spent
        // a slot).
        let group = use_ability(&mut game, "token-maribel", "cure-wounds", "token-goblin");
        assert_eq!(group.events.len(), 2);
        let (event::Kind::ResolutionUpdated(r), warnings) = &group.events[0] else {
            panic!("expected resolution_updated");
        };
        let codes: Vec<&str> = warnings.iter().map(|w| w.code.as_str()).collect();
        assert_eq!(codes, ["no_hit_points"]);
        let o = &r.resolution.as_ref().unwrap().outcomes[0];
        assert_eq!((o.healing, o.healing_rolls[0].total), (0, 8));

        // Damage: the damage is listed, the condition still lands, HP stays unset.
        let group = use_ability(&mut game, "token-ember-wisp", "choking-ash", "token-goblin");
        assert_eq!(group.events.len(), 2);
        let (event::Kind::ResolutionUpdated(r), warnings) = &group.events[0] else {
            panic!("expected resolution_updated");
        };
        assert_eq!(warnings.len(), 1);
        let o = &r.resolution.as_ref().unwrap().outcomes[0];
        assert_eq!(o.outcome, HitOutcome::SaveFailed as i32);
        assert_eq!(o.damage[0].applied, o.damage[0].rolled);
        assert!(!o.dropped_to_zero);
        let goblin = game
            .tokens
            .iter()
            .find(|t| t.token_id == "token-goblin")
            .unwrap();
        assert_eq!((goblin.hp_current, goblin.hp_max), (None, None));
        assert_eq!(goblin.health_state, HealthState::Healthy as i32);
        assert_eq!(goblin.conditions, ["blinded"]);
    }

    #[test]
    fn resources_are_per_token_and_the_creature_is_the_template() {
        let mut game = game();
        let slots = |g: &Game, id: &str| {
            let t = g.tokens.iter().find(|t| t.token_id == id).unwrap();
            t.resources
                .iter()
                .find(|r| r.key == "spell_slot_1")
                .unwrap()
                .current
        };
        // Seed tokens are filled at load; a new token of the same sheet too.
        let full = slots(&game, "token-maribel");
        assert_eq!(full, 4);
        let create = tt_contracts::v1::CreateTokenIntent {
            scene_id: game.template.scenes[0].scene_id.clone(),
            creature_id: "creature-maribel".into(),
            position: Some(tt_contracts::v1::Vec2 { x: 35.0, y: 35.0 }),
            ..Default::default()
        };
        game.create_token(GM_USER, &create).expect("created");
        let twin = game.tokens.last().unwrap().token_id.clone();
        assert_eq!(slots(&game, &twin), full);
        let sheet_before = game.template.creatures.clone();

        let group = use_ability(&mut game, "token-maribel", "cure-wounds", "token-brannoch");
        assert!(group
            .events
            .iter()
            .all(|(k, _)| !matches!(k, event::Kind::CreatureUpserted(_))));
        assert_eq!(slots(&game, "token-maribel"), full - 1);
        assert_eq!(slots(&game, &twin), full, "the twin keeps its slots");
        assert_eq!(game.template.creatures, sheet_before);

        // Only the GM and controllers receive the pools.
        let seen = |viewer: Viewer| {
            let t = game.tokens.iter().find(|t| t.token_id == "token-maribel");
            redact_token(t.unwrap(), viewer).resources.len()
        };
        let gm = Viewer {
            user_id: GM_USER,
            role: Role::Gm,
        };
        let player = Viewer {
            user_id: "mock-player",
            role: Role::Player,
        };
        let other = Viewer {
            user_id: "someone-else",
            role: Role::Player,
        };
        assert_eq!((seen(gm), seen(player), seen(other)), (2, 2, 0));
    }

    fn steps<'a>(game: &'a mut Game, creature: &str, ability: &str) -> &'a mut Vec<EffectStep> {
        let c = game
            .template
            .creatures
            .iter_mut()
            .find(|c| c.creature_id == creature)
            .unwrap();
        let a = c.abilities.iter_mut().find(|a| a.ability_id == ability);
        &mut a.unwrap().steps
    }

    #[test]
    fn plugin_steps_and_mixed_multi_attack_abilities_are_not_implemented() {
        let mut game = game();
        steps(&mut game, "creature-brannoch", "longsword").push(EffectStep {
            step: Some(effect_step::Step::Plugin(Default::default())),
        });
        steps(&mut game, "creature-ilvaren", "scorching-ray").push(EffectStep {
            step: Some(effect_step::Step::Flat(Default::default())),
        });
        let attempt = |game: &mut Game, source: &str, ability: &str| {
            let u = UseAbilityIntent {
                source_token_id: source.to_string(),
                ability_id: ability.to_string(),
                target_token_ids: vec!["token-goblin".to_string()],
                ..Default::default()
            };
            game.use_ability(GM_USER, &u).err().map(|e| e.0)
        };
        assert_eq!(
            attempt(&mut game, "token-brannoch", "longsword"),
            Some("not_implemented")
        );
        assert_eq!(
            attempt(&mut game, "token-ilvaren", "scorching-ray"),
            Some("not_implemented")
        );
        // Nothing rolled or changed: no resolution number was spent.
        assert_eq!(game.resolutions, 0);
    }

    #[test]
    fn path_distance_counts_segments_in_feet() {
        let p = |x, y| Vec2 { x, y };
        let feet = path_distance_feet(&p(0.0, 0.0), &[p(70.0, 0.0), p(70.0, 140.0)], 70.0, 5.0);
        assert_eq!(feet, 15.0);
    }

    fn ping_intent(level: &str, at: Option<Vec2>) -> Intent {
        Intent {
            client_intent_id: "p1".to_string(),
            kind: Some(intent::Kind::Ping(tt_contracts::v1::PingIntent {
                level_id: level.to_string(),
                position: at,
            })),
        }
    }

    #[test]
    fn a_ping_is_logged_for_every_viewer_and_is_not_an_undo_target() {
        let mut game = game();
        let at = Some(Vec2 { x: 10.0, y: -4.5 });
        let events = game
            .apply_intent("mock-player", ping_intent("level-ground", at))
            .expect("the ping is accepted");
        assert_eq!(events.len(), 1);
        let e = &events[0];
        assert_eq!((e.seq, e.scene_id.as_str()), (1, "scene-mock"));
        assert_eq!(e.actor_user_id, "mock-player");
        match e.kind.as_ref() {
            Some(event::Kind::Pinged(p)) => {
                assert_eq!((p.level_id.as_str(), p.position), ("level-ground", at));
            }
            other => panic!("not a ping: {other:?}"),
        }
        assert_eq!(game.log.last(), Some(e));
        let gm = Viewer {
            user_id: GM_USER,
            role: Role::Gm,
        };
        let player = Viewer {
            user_id: "mock-player",
            role: Role::Player,
        };
        assert_eq!(game.event_for(e, gm).as_ref(), Some(e));
        assert_eq!(game.event_for(e, player).as_ref(), Some(e));
        assert!(game.history_for(gm).is_empty(), "not in the chat history");
        let undo = Intent {
            client_intent_id: "u1".to_string(),
            kind: Some(intent::Kind::Undo(tt_contracts::v1::UndoIntent {
                event_seq: 1,
            })),
        };
        let refused = game.apply_intent(GM_USER, undo).unwrap_err();
        assert_eq!(refused.0, "not_undoable");
    }

    #[test]
    fn ping_refusals_follow_the_real_server_order() {
        let mut game = game();
        let code = |game: &mut Game, level: &str, at: Option<Vec2>| {
            game.apply_intent(GM_USER, ping_intent(level, at))
                .unwrap_err()
                .0
        };
        assert_eq!(code(&mut game, "nope", None), "unknown_level");
        assert_eq!(code(&mut game, "level-ground", None), "bad_coordinate");
        let nan = Some(Vec2 {
            x: f32::NAN,
            y: 0.0,
        });
        assert_eq!(code(&mut game, "level-ground", nan), "bad_coordinate");
        let far = Some(Vec2 {
            x: 0.0,
            y: MAX_COORDINATE * 2.0,
        });
        assert_eq!(code(&mut game, "level-ground", far), "bad_coordinate");
        assert_eq!(game.seq, 0);
        assert!(game.recent_pings.is_empty());
    }

    #[test]
    fn rapid_pings_are_throttled_per_user() {
        let mut game = game();
        let p = tt_contracts::v1::PingIntent {
            level_id: "level-ground".to_string(),
            position: Some(Vec2 { x: 1.0, y: 1.0 }),
        };
        for _ in 0..PING_BURST {
            game.ping("mock-player", &p, 5_000).unwrap();
        }
        assert_eq!(
            game.ping("mock-player", &p, 5_999).unwrap_err().0,
            "ping_throttled"
        );
        game.ping(GM_USER, &p, 5_999).unwrap();
        game.ping("mock-player", &p, 5_000 + PING_WINDOW_MS)
            .unwrap();
        assert_eq!(game.recent_pings["mock-player"], [5_000 + PING_WINDOW_MS]);
    }
}
