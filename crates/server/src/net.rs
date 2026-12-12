//! Thin socket layer: bytes in, bytes out. All decisions live in the core.
//!
//! Shape follows the mock server: first frame is `Hello`, reply `Snapshot`,
//! then intents up and events down. The server broadcasts each event
//! UNFILTERED as an `Arc<Event>`; every connection filters it for its own
//! viewer before encoding.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State as AxumState;
use axum::routing::get;
use axum::Router;
use prost::Message as _;
use tokio::net::TcpListener;
use tokio::sync::broadcast;
use tokio::time::Instant;
use tt_contracts::v1::{
    client_message, server_message, ClientMessage, Event, Heartbeat, Hello, Intent, IntentRejected,
    ServerMessage, Snapshot,
};

use crate::assets::{
    scan_dir, AssetConfig, DiskStore, UploadGate, MAX_ASSET_SENDS, MAX_CONCURRENT_UPLOADS,
};
use crate::auth::{authenticate, AuthMode};
use crate::campaign::{Campaign, Rejection};
use crate::ids::Uuid7Ids;
use crate::import::{self, MAX_CONCURRENT_IMPORTS};
use crate::media::{self, MediaConfig, MediaDenied};
use crate::rng::{OsRolls, RollSource};
use crate::upload::{self, AssetState};
use crate::view::Viewer;

/// Largest accepted WebSocket message (same as the mock).
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;
/// Events buffered per receiver before a slow client is dropped.
const BROADCAST_CAPACITY: usize = 256;
/// How long a new socket may take to send its Hello.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// How often a joined connection gets a Heartbeat (#209). The first one goes
/// right after the Snapshot or the replayed events: it tells the client it is
/// caught up, since a resume with nothing missed sends nothing else.
pub const HEARTBEAT_EVERY: Duration = Duration::from_secs(2);

/// Intents a connection may send in one burst (token bucket capacity, #136).
pub const RATE_BURST: u32 = 40;
/// Intents per second a connection may sustain (bucket refill rate).
pub const RATE_PER_SEC: u32 = 20;
/// A socket is closed after more than this many `rate_limited` rejections...
pub const RATE_FLOOD_REJECTIONS: usize = 200;
/// ...within this window.
pub const RATE_FLOOD_WINDOW: Duration = Duration::from_secs(10);
/// Code of the IntentRejected for an intent over the rate limit.
pub const RATE_LIMITED: &str = "rate_limited";

/// Token bucket per connection (#136): `RATE_BURST` tokens, refilled at
/// `RATE_PER_SEC`. Also counts recent refusals so a flood closes the socket.
pub(crate) struct RateLimiter {
    tokens: f64,
    last: Instant,
    refusals: std::collections::VecDeque<Instant>,
}

/// What the limiter decided for one client message.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RateVerdict {
    Allow,
    Reject,
    /// Rejected, and the connection has flooded: close it.
    Close,
}

impl RateLimiter {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            tokens: f64::from(RATE_BURST),
            last: now,
            refusals: std::collections::VecDeque::new(),
        }
    }

    pub(crate) fn check(&mut self, now: Instant) -> RateVerdict {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.tokens = (self.tokens + elapsed * f64::from(RATE_PER_SEC)).min(f64::from(RATE_BURST));
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            return RateVerdict::Allow;
        }
        self.refusals.push_back(now);
        while let Some(&oldest) = self.refusals.front() {
            if now.saturating_duration_since(oldest) > RATE_FLOOD_WINDOW {
                self.refusals.pop_front();
            } else {
                break;
            }
        }
        if self.refusals.len() > RATE_FLOOD_REJECTIONS {
            RateVerdict::Close
        } else {
            RateVerdict::Reject
        }
    }
}

/// What the server needs to start.
pub struct Config {
    /// Full, unfiltered starting state of the one campaign.
    pub seed: Snapshot,
    /// How Hellos are authenticated (`auth`): invite secrets, DEV ONLY
    /// `dev:<user_id>` tokens, or off.
    pub auth: AuthMode,
    /// LiveKit settings (ADR 0007); None turns video and voice off.
    pub media: Option<MediaConfig>,
    /// Asset upload (ADR 0014); None turns uploads off.
    pub assets: Option<AssetConfig>,
    /// Source of dice randomness; None uses the operating system
    /// ([`OsRolls`]). Tests inject a scripted one.
    pub rolls: Option<Box<dyn RollSource + Send>>,
}

pub(crate) struct State {
    pub(crate) campaign: Campaign,
    rng: Box<dyn RollSource + Send>,
    pub(crate) ids: Uuid7Ids,
    pub(crate) tx: broadcast::Sender<Arc<Event>>,
    /// Assets found at start-up whose link is only a guess (no
    /// TT_PUBLIC_URL); the next upload of the same file replaces the link.
    pub(crate) provisional_assets: HashSet<String>,
}

pub(crate) struct Shared {
    // A std mutex is enough: it is never held across an await.
    state: Mutex<State>,
    pub(crate) auth: AuthMode,
    media: Option<MediaConfig>,
    pub(crate) assets: Option<AssetState>,
    /// Caps concurrent imports (own gate, separate from uploads).
    pub(crate) import_gate: UploadGate,
    pub(crate) local_addr: Option<SocketAddr>,
    /// Random id of this run (`Snapshot.server_instance`); the log and `seq`
    /// restart with the process, so a resume is only valid within it.
    instance: String,
}

/// 16 random bytes as hex. If the OS gives no entropy, falls back to the
/// start time (an id, not a secret: it only has to differ between runs).
fn new_instance_id() -> String {
    let mut bytes = [0_u8; 16];
    if getrandom::fill(&mut bytes).is_err() {
        bytes[8..].copy_from_slice(&now_ms().to_be_bytes());
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What `join` decided to send first.
enum Joined {
    /// A full Snapshot (fresh join, or a resume that is not possible).
    Snapshot(Bytes),
    /// A resume (#126): the missed events, already filtered and encoded.
    Resume(Vec<Bytes>),
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        // Handlers never panic while holding the lock; recover anyway.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Serve the game socket on `listener` until the task is dropped or the
/// listener fails.
pub async fn serve(listener: TcpListener, config: Config) -> std::io::Result<()> {
    let (tx, _) = broadcast::channel(BROADCAST_CAPACITY);
    let local_addr = listener.local_addr().ok();
    let mut campaign = Campaign::from_snapshot(config.seed);
    let mut provisional_assets = HashSet::new();
    let assets = match config.assets {
        Some(cfg) => {
            Some(start_assets(cfg, &mut campaign, &mut provisional_assets, local_addr).await)
        }
        None => None,
    };
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            campaign,
            rng: config.rolls.unwrap_or_else(|| Box::new(OsRolls::new())),
            ids: Uuid7Ids::new(),
            tx,
            provisional_assets,
        }),
        auth: config.auth,
        media: config.media,
        assets,
        import_gate: UploadGate::new(MAX_CONCURRENT_IMPORTS),
        local_addr,
        instance: new_instance_id(),
    });
    let app = Router::new()
        .route(
            "/",
            get(|| async { "Tome & Tile game server. WebSocket endpoint: /ws\n" }),
        )
        .route("/healthz", get(|| async { "ok" }))
        .route("/ws", get(ws_upgrade))
        .merge(upload::routes())
        .merge(import::routes())
        .with_state(shared);
    axum::serve(listener, app).await
}

/// Build the asset state and register what an earlier run left in the
/// directory, so uploads stay usable after a restart.
async fn start_assets(
    cfg: AssetConfig,
    campaign: &mut Campaign,
    provisional: &mut HashSet<String>,
    local_addr: Option<SocketAddr>,
) -> AssetState {
    let (dir, quota) = (cfg.dir.clone(), cfg.quota_bytes);
    let (found, store) = tokio::task::spawn_blocking(move || {
        let found = scan_dir(&dir);
        (found, DiskStore::with_quota(dir, quota))
    })
    .await
    .unwrap_or_else(|_| {
        (
            Vec::new(),
            DiskStore::with_quota(cfg.dir.clone(), cfg.quota_bytes),
        )
    });
    let base = match &cfg.public_url {
        Some(url) => url.clone(),
        None => upload::listener_base(local_addr),
    };
    for (mut asset, ext) in found {
        asset.url = format!("{base}/assets/{}.{ext}", asset.asset_id);
        if cfg.public_url.is_none() {
            provisional.insert(asset.asset_id.clone());
        }
        campaign.register_asset(asset);
    }
    for id in campaign.resolve_seed_assets() {
        eprintln!("tt-server: the seed names asset {id} but it is not in the asset dir");
    }
    AssetState {
        store: Arc::new(store),
        public_url: cfg.public_url,
        gate: UploadGate::new(MAX_CONCURRENT_UPLOADS),
        sends: UploadGate::new(MAX_ASSET_SENDS),
    }
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    AxumState(shared): AxumState<Arc<Shared>>,
) -> axum::response::Response {
    ws.max_message_size(MAX_MESSAGE_BYTES)
        .max_frame_size(MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| connection(socket, shared))
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// Encode a server message. Public so tests can check the wire round trip.
pub fn encode(kind: server_message::Kind) -> Bytes {
    Bytes::from(ServerMessage { kind: Some(kind) }.encode_to_vec())
}

/// The reply sent to the sender alone when an intent is refused.
pub fn rejection_message(client_intent_id: &str, r: &Rejection) -> ServerMessage {
    ServerMessage {
        kind: Some(server_message::Kind::IntentRejected(IntentRejected {
            client_intent_id: client_intent_id.to_string(),
            code: r.code.to_string(),
            message: r.message.clone(),
        })),
    }
}

fn decode_client(bytes: &[u8]) -> Option<ClientMessage> {
    ClientMessage::decode(bytes).ok()
}

async fn close(mut socket: WebSocket) {
    let _ = socket.send(Message::Close(None)).await;
}

/// Close code for a Hello that did not authenticate (ADR 0017). The reason is
/// fixed text: it never says which member or why.
pub const CLOSE_UNAUTHORIZED: u16 = 4401;

async fn close_unauthorized(mut socket: WebSocket) {
    let frame = axum::extract::ws::CloseFrame {
        code: CLOSE_UNAUTHORIZED,
        reason: "unauthorized".into(),
    };
    let _ = socket.send(Message::Close(Some(frame))).await;
}

/// Wait for the first binary frame and require it to be a Hello.
async fn read_hello(socket: &mut WebSocket) -> Option<Hello> {
    loop {
        match socket.recv().await {
            Some(Ok(Message::Binary(bytes))) => {
                return match decode_client(&bytes) {
                    Some(ClientMessage {
                        kind: Some(client_message::Kind::Hello(hello)),
                    }) => Some(hello),
                    _ => None,
                }
            }
            Some(Ok(Message::Text(_) | Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return None,
        }
    }
}

async fn connection(mut socket: WebSocket, shared: Arc<Shared>) {
    // Phase 1: the first binary frame must be a Hello that authenticates.
    let hello = match tokio::time::timeout(HELLO_TIMEOUT, read_hello(&mut socket)).await {
        Ok(Some(hello)) => hello,
        _ => return close(socket).await,
    };
    let Some((viewer, joined, floor, mut rx)) = join(&shared, &hello) else {
        // `join` fails only when the Hello does not authenticate.
        return close_unauthorized(socket).await;
    };
    match joined {
        Joined::Snapshot(snapshot) => {
            if socket.send(Message::Binary(snapshot)).await.is_err() {
                return;
            }
        }
        Joined::Resume(events) => {
            for bytes in events {
                if socket.send(Message::Binary(bytes)).await.is_err() {
                    return;
                }
            }
        }
    }

    // Phase 2: intents up, filtered events down, a Heartbeat every
    // HEARTBEAT_EVERY. Created only now, so its first tick (which fires at
    // once) follows the Snapshot or the last replayed event.
    let mut limiter = RateLimiter::new(Instant::now());
    let mut heartbeat = tokio::time::interval(HEARTBEAT_EVERY);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                let bytes = encode(server_message::Kind::Heartbeat(Heartbeat {}));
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
                // A second Hello is ignored (and costs no token).
                let reply = match message.kind {
                    Some(client_message::Kind::Intent(intent)) => {
                        match limiter.check(Instant::now()) {
                            RateVerdict::Allow => handle_intent(&shared, &viewer, intent),
                            RateVerdict::Reject => Some(rate_limited(&intent.client_intent_id)),
                            RateVerdict::Close => return close(socket).await,
                        }
                    }
                    Some(client_message::Kind::MediaTokenRequest(_)) => {
                        match limiter.check(Instant::now()) {
                            RateVerdict::Allow => Some(handle_media_request(&shared, &viewer)),
                            RateVerdict::Reject => Some(rate_limited("")),
                            RateVerdict::Close => return close(socket).await,
                        }
                    }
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
                    // Already covered by the Snapshot or the replay (cannot
                    // happen while join holds the lock; kept as a guard).
                    if event.seq <= floor {
                        continue;
                    }
                    // NOTE(#133): this filters against the campaign state NOW, not the state
                    // when the event was applied. Harmless while `hidden` never changes; a
                    // reveal/hide feature must filter at apply time (see the issue).
                    // The same holds for the players' copy of an encounter (#207): it is
                    // built from the tokens now, which is the same answer because `hidden`
                    // is set only at creation and a combatant's token cannot be removed.
                    let filtered = shared.lock().campaign.event_for(&event, &viewer);
                    if let Some(event) = filtered {
                        let bytes = encode(server_message::Kind::Event(event));
                        if socket.send(Message::Binary(bytes)).await.is_err() {
                            return;
                        }
                    }
                }
                // Too slow: dropped; reconnecting gets a fresh Snapshot.
                Err(broadcast::error::RecvError::Lagged(_)) => return close(socket).await,
                Err(broadcast::error::RecvError::Closed) => return,
            },
        }
    }
}

/// Authenticate, then decide the first reply and subscribe to events, all
/// under one lock so the client sees neither a gap nor a duplicate.
///
/// Resume rule (#126): `hello.last_seq > 0`, `hello.server_instance` is this
/// run's id, and the campaign can replay everything after `last_seq`
/// ([`Campaign::replay_since`]) gives the missed events for this viewer and
/// NO Snapshot. Anything else gives a Snapshot (with the instance id and the
/// chat history). Every broadcast happens under this same lock, so an event
/// is either already in the log (replayed or in the Snapshot) or is sent
/// after we subscribed (arrives on `rx`); none is lost, none twice. The
/// returned floor is the newest seq the first reply covers; live events at
/// or below it are dropped as a guard.
fn join(
    shared: &Shared,
    hello: &Hello,
) -> Option<(Viewer, Joined, u64, broadcast::Receiver<Arc<Event>>)> {
    let state = shared.lock();
    let viewer = authenticate(&state.campaign, &shared.auth, hello).ok()?;
    let rx = state.tx.subscribe();
    let floor = state.campaign.seq;
    let resumed = (hello.server_instance == shared.instance)
        .then(|| state.campaign.replay_since(hello.last_seq, &viewer))
        .flatten();
    let joined = match resumed {
        Some(events) => Joined::Resume(
            events
                .into_iter()
                .map(|e| encode(server_message::Kind::Event(e)))
                .collect(),
        ),
        None => {
            let mut snapshot = state.campaign.snapshot_for(&viewer);
            snapshot.server_instance = shared.instance.clone();
            Joined::Snapshot(encode(server_message::Kind::Snapshot(snapshot)))
        }
    };
    Some((viewer, joined, floor, rx))
}

/// Answer a MediaTokenRequest for the requester alone. No seq, no
/// broadcast, no log entry. A refusal is an IntentRejected with an empty
/// client_intent_id (the request carries none).
fn handle_media_request(shared: &Shared, viewer: &Viewer) -> Bytes {
    let (campaign_id, display_name) = {
        let state = shared.lock();
        let name = state
            .campaign
            .members
            .iter()
            .find(|m| m.user_id == viewer.user_id)
            .map(|m| m.display_name.clone())
            .unwrap_or_default();
        (state.campaign.campaign_id.clone(), name)
    };
    match media::decide(
        shared.media.as_ref(),
        &campaign_id,
        &viewer.user_id,
        &display_name,
        viewer.role,
        now_ms(),
    ) {
        Ok(token) => encode(server_message::Kind::MediaToken(token)),
        Err(denied) => media_rejection(denied),
    }
}

fn rate_limited(client_intent_id: &str) -> Bytes {
    encode(server_message::Kind::IntentRejected(IntentRejected {
        client_intent_id: client_intent_id.to_string(),
        code: RATE_LIMITED.to_string(),
        message: "too many requests; slow down".to_string(),
    }))
}

fn media_rejection(denied: MediaDenied) -> Bytes {
    encode(server_message::Kind::IntentRejected(IntentRejected {
        client_intent_id: String::new(),
        code: denied.code().to_string(),
        message: denied.message().to_string(),
    }))
}

/// Apply one intent. Returns a direct reply (a rejection) for the sender, or
/// `None` when the outcome was broadcast as events.
fn handle_intent(shared: &Shared, viewer: &Viewer, intent: Intent) -> Option<Bytes> {
    let client_intent_id = intent.client_intent_id.clone();
    let mut guard = shared.lock();
    let state = &mut *guard;
    match state.campaign.apply(
        &viewer.user_id,
        intent,
        now_ms(),
        &mut *state.rng,
        &mut state.ids,
    ) {
        Ok(events) => {
            // Sent while the lock is held so every client sees seq order.
            // No receivers is not an error.
            for event in events {
                let _ = state.tx.send(Arc::new(event));
            }
            None
        }
        Err(r) => rejection_message(&client_intent_id, &r).kind.map(encode),
    }
}
