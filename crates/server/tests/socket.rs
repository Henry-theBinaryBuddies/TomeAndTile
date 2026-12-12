//! WebSocket integration tests: real clients against `tt_server::serve` on an
//! ephemeral port. Every socket read is wrapped in a timeout so a bug fails a
//! test instead of hanging it. "Nothing arrives" is checked with a sentinel:
//! a public chat sent afterwards must be the very next message.

use std::net::SocketAddr;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use tt_contracts::v1::{
    client_message, event, intent, server_message, ChatIntent, ClientMessage, CreateTokenIntent,
    Creature, EndTurnIntent, Event, HealthState, Hello, HitOutcome, Intent, Level, MediaToken,
    MediaTokenRequest, Member, MoveTokenIntent, PingIntent, RemoveTokenIntent, ResolutionState,
    Role, RollDiceIntent, RollMode, RollPurpose, RollVisibility, Scene, ServerMessage,
    SetControllersIntent, Snapshot, StartEncounterIntent, Token, UndoIntent, UseAbilityIntent,
    Vec2,
};
use tt_server::auth::AuthMode;
use tt_server::media::MediaConfig;
use tt_server::net::{HEARTBEAT_EVERY, MAX_MESSAGE_BYTES};
use tt_server::rng::RollSource;
use tt_server::{serve, Config};

const WAIT: Duration = Duration::from_secs(5);

// ------------------------------------------------------------------ fixture

fn member(id: &str, role: Role) -> Member {
    Member {
        user_id: id.into(),
        display_name: id.into(),
        role: role as i32,
        online: false,
    }
}

fn token(id: &str, creature: &str, controllers: &[&str], hidden: bool) -> Token {
    Token {
        token_id: id.into(),
        scene_id: "s1".into(),
        level_id: "l1".into(),
        creature_id: creature.into(),
        name: id.into(),
        position: Some(Vec2 { x: 105.0, y: 105.0 }),
        hp_current: Some(10),
        hp_max: Some(12),
        hp_temp: Some(1),
        controller_user_ids: controllers.iter().map(|s| s.to_string()).collect(),
        hidden,
        ..Default::default()
    }
}

fn creature(id: &str, owner: &str) -> Creature {
    Creature {
        creature_id: id.into(),
        name: id.into(),
        owner_user_id: owner.into(),
        hp_current: 10,
        hp_max: 12,
        ..Default::default()
    }
}

/// Campaign "camp": gm; players alice and bob; spectator spec. Tokens:
/// t-alice (alice), t-goblin (nobody), t-hidden (nobody, hidden).
fn seed() -> Snapshot {
    Snapshot {
        members: vec![
            member("gm", Role::Gm),
            member("alice", Role::Player),
            member("bob", Role::Player),
            member("spec", Role::Spectator),
        ],
        scenes: vec![Scene {
            scene_id: "s1".into(),
            campaign_id: "camp".into(),
            name: "s1".into(),
            levels: vec![Level {
                level_id: "l1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        tokens: vec![
            token("t-alice", "c-alice", &["alice"], false),
            token("t-goblin", "c-goblin", &[], false),
            token("t-hidden", "c-hidden", &[], true),
        ],
        creatures: vec![
            creature("c-alice", "alice"),
            creature("c-goblin", ""),
            creature("c-hidden", ""),
        ],
        active_scene_id: "s1".into(),
        ..Default::default()
    }
}

// ------------------------------------------------------------------ helpers

/// A running server; aborted on drop so no task outlives its test.
struct Server {
    addr: SocketAddr,
    handle: JoinHandle<std::io::Result<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn start(dev_auth: bool) -> Server {
    start_with_media(dev_auth, None).await
}

async fn start_with_media(dev_auth: bool, media: Option<MediaConfig>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(serve(
        listener,
        Config {
            seed: seed(),
            auth: if dev_auth {
                AuthMode::Dev
            } else {
                AuthMode::Disabled
            },
            media,
            assets: None,
            rolls: None,
        },
    ));
    Server { addr, handle }
}

struct Client {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    /// Scratch for tests that keep an id they read from an event.
    encounter_id: String,
    /// Heartbeats the helpers skipped so far (#209).
    heartbeats: u32,
}

/// True when `bytes` is a server Heartbeat (#209). The helpers skip these so
/// the tests read only what they are about.
fn is_heartbeat(bytes: &[u8]) -> bool {
    matches!(
        ServerMessage::decode(bytes).map(|m| m.kind),
        Ok(Some(server_message::Kind::Heartbeat(_)))
    )
}

fn client_message(kind: client_message::Kind) -> Vec<u8> {
    ClientMessage { kind: Some(kind) }.encode_to_vec()
}

fn hello(token: &str, campaign_id: &str) -> Vec<u8> {
    client_message(client_message::Kind::Hello(Hello {
        campaign_id: campaign_id.into(),
        session_token: token.into(),
        last_seq: 0,
        server_instance: String::new(),
    }))
}

fn intent_bytes(id: &str, kind: intent::Kind) -> Vec<u8> {
    client_message(client_message::Kind::Intent(Intent {
        client_intent_id: id.into(),
        kind: Some(kind),
    }))
}

fn chat_kind(text: &str) -> intent::Kind {
    intent::Kind::Chat(ChatIntent { text: text.into() })
}

fn move_kind(token_id: &str) -> intent::Kind {
    intent::Kind::MoveToken(MoveTokenIntent {
        token_id: token_id.into(),
        path: vec![Vec2 { x: 175.0, y: 105.0 }],
        level_id: String::new(),
    })
}

fn roll_kind(visibility: RollVisibility, label: &str) -> intent::Kind {
    intent::Kind::RollDice(RollDiceIntent {
        notation: "1d20".into(),
        mode: RollMode::Normal as i32,
        visibility: visibility as i32,
        label: label.into(),
    })
}

impl Client {
    async fn connect(addr: SocketAddr) -> Client {
        let url = format!("ws://{addr}/ws");
        let (ws, _) = tokio::time::timeout(WAIT, connect_async(url))
            .await
            .expect("connect in time")
            .expect("handshake");
        Client {
            ws,
            encounter_id: String::new(),
            heartbeats: 0,
        }
    }

    async fn send_raw(&mut self, bytes: Vec<u8>) {
        self.ws
            .send(Message::Binary(bytes.into()))
            .await
            .expect("send");
    }

    async fn send_intent(&mut self, id: &str, kind: intent::Kind) {
        self.send_raw(intent_bytes(id, kind)).await;
    }

    /// Next server message other than a Heartbeat; panics on close, error or
    /// timeout.
    async fn recv(&mut self) -> ServerMessage {
        loop {
            let message = self.recv_any(WAIT).await;
            if matches!(message.kind, Some(server_message::Kind::Heartbeat(_))) {
                self.heartbeats += 1;
                continue;
            }
            return message;
        }
    }

    /// Next server message, Heartbeats included; panics on close, error or
    /// when nothing arrives within `limit`.
    async fn recv_any(&mut self, limit: Duration) -> ServerMessage {
        loop {
            let next = tokio::time::timeout(limit, self.ws.next())
                .await
                .expect("a message in time");
            match next {
                Some(Ok(Message::Binary(bytes))) => {
                    return ServerMessage::decode(&bytes[..]).expect("decodes")
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                other => panic!("expected a binary message, got {other:?}"),
            }
        }
    }

    async fn recv_event(&mut self) -> Event {
        match self.recv().await.kind {
            Some(server_message::Kind::Event(e)) => e,
            other => panic!("expected an event, got {other:?}"),
        }
    }

    async fn recv_media_token(&mut self) -> MediaToken {
        match self.recv().await.kind {
            Some(server_message::Kind::MediaToken(m)) => m,
            other => panic!("expected a media token, got {other:?}"),
        }
    }

    async fn request_media(&mut self) {
        self.send_raw(client_message(client_message::Kind::MediaTokenRequest(
            MediaTokenRequest {},
        )))
        .await;
    }

    async fn recv_rejection(&mut self) -> tt_contracts::v1::IntentRejected {
        match self.recv().await.kind {
            Some(server_message::Kind::IntentRejected(r)) => r,
            other => panic!("expected a rejection, got {other:?}"),
        }
    }

    /// The next message must be this public chat (nothing came before it).
    async fn expect_chat(&mut self, text: &str) -> Event {
        let e = self.recv_event().await;
        match e.kind.as_ref() {
            Some(event::Kind::ChatPosted(c)) if c.text == text => e,
            other => panic!("expected chat {text:?} next, got {other:?}"),
        }
    }

    /// Wait for the server to end the connection; any data frame fails.
    async fn expect_closed(&mut self) {
        self.expect_closed_within(WAIT).await;
    }

    /// Wait for the Close frame and return its code and reason. Heartbeats
    /// are counted and skipped; any other data frame fails.
    async fn expect_close_frame(&mut self) -> Option<(u16, String)> {
        loop {
            let next = tokio::time::timeout(WAIT, self.ws.next())
                .await
                .expect("connection closed in time");
            match next {
                Some(Ok(Message::Binary(b))) if is_heartbeat(&b) => self.heartbeats += 1,
                Some(Ok(Message::Binary(b))) => panic!("unexpected data: {b:?}"),
                Some(Ok(Message::Close(frame))) => {
                    return frame.map(|f| (u16::from(f.code), f.reason.to_string()))
                }
                Some(Ok(_)) => continue,
                Some(Err(_)) | None => return None,
            }
        }
    }

    async fn expect_closed_within(&mut self, limit: Duration) {
        loop {
            let next = tokio::time::timeout(limit, self.ws.next())
                .await
                .expect("connection closed in time");
            match next {
                // A joined socket may get a Heartbeat before the close.
                Some(Ok(Message::Binary(b))) if is_heartbeat(&b) => self.heartbeats += 1,
                Some(Ok(Message::Binary(b))) => {
                    panic!("unexpected data on a closing socket: {b:?}")
                }
                Some(Ok(Message::Text(t))) => panic!("unexpected text: {t:?}"),
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => continue,
                // Close frame, clean end, or reset: all mean "closed".
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
            }
        }
    }
}

/// Connect and join as `user`; returns the client and its Snapshot.
async fn join(server: &Server, user: &str) -> (Client, Snapshot) {
    let mut c = Client::connect(server.addr).await;
    c.send_raw(hello(&format!("dev:{user}"), "")).await;
    match c.recv().await.kind {
        Some(server_message::Kind::Snapshot(s)) => (c, s),
        other => panic!("expected a snapshot for {user}, got {other:?}"),
    }
}

/// Send a public chat from `sender` and return its text.
async fn sentinel(sender: &mut Client, n: u32) -> String {
    let text = format!("sentinel-{n}");
    sender
        .send_intent(&format!("s-{n}"), chat_kind(&text))
        .await;
    text
}

fn token_in<'a>(s: &'a Snapshot, id: &str) -> Option<&'a Token> {
    s.tokens.iter().find(|t| t.token_id == id)
}

// -------------------------------------------------------------------- join

#[tokio::test]
async fn valid_hello_gets_snapshot_with_identity_and_role() {
    let server = start(true).await;
    for (user, role) in [
        ("gm", Role::Gm),
        ("alice", Role::Player),
        ("spec", Role::Spectator),
    ] {
        let (_c, snap) = join(&server, user).await;
        assert_eq!(snap.user_id, user);
        assert_eq!(snap.role, role as i32);
        assert_eq!(snap.members.len(), 4);
        assert_eq!(snap.active_scene_id, "s1");
    }
}

#[tokio::test]
async fn matching_campaign_id_is_accepted() {
    let server = start(true).await;
    let mut c = Client::connect(server.addr).await;
    c.send_raw(hello("dev:alice", "camp")).await;
    assert!(matches!(
        c.recv().await.kind,
        Some(server_message::Kind::Snapshot(_))
    ));
}

#[tokio::test]
async fn dev_auth_off_closes_without_snapshot() {
    let server = start(false).await;
    let mut c = Client::connect(server.addr).await;
    c.send_raw(hello("dev:gm", "")).await;
    c.expect_closed().await;
    assert_eq!(c.heartbeats, 0, "no Heartbeat without a valid Hello");
}

#[tokio::test]
async fn bad_hellos_are_closed_without_snapshot() {
    let server = start(true).await;
    let cases = [
        hello("dev:mallory", ""),      // unknown user
        hello("gm", ""),               // not a dev token
        hello("dev:", ""),             // empty dev id
        hello("", ""),                 // empty token
        hello("dev:gm", "other-camp"), // wrong campaign
    ];
    for bytes in cases {
        let mut c = Client::connect(server.addr).await;
        c.send_raw(bytes).await;
        c.expect_closed().await;
        assert_eq!(c.heartbeats, 0, "no Heartbeat without a valid Hello");
    }
}

#[tokio::test]
async fn a_bad_credential_is_closed_with_code_4401() {
    let server = start(true).await;
    for bytes in [
        hello("dev:mallory", ""),
        hello("", ""),
        hello("dev:gm", "other-camp"),
    ] {
        let mut c = Client::connect(server.addr).await;
        c.send_raw(bytes).await;
        assert_eq!(
            c.expect_close_frame().await,
            Some((4401, "unauthorized".to_string()))
        );
        assert_eq!(c.heartbeats, 0, "no Heartbeat without a valid Hello");
    }
}

#[tokio::test]
async fn a_malformed_first_frame_is_not_a_4401() {
    let server = start(true).await;
    for bytes in [vec![0xFF; 16], intent_bytes("x", chat_kind("hi"))] {
        let mut c = Client::connect(server.addr).await;
        c.send_raw(bytes).await;
        let frame = c.expect_close_frame().await;
        assert!(
            !matches!(frame, Some((4401, _))),
            "a malformed Hello is not an auth refusal: {frame:?}"
        );
    }
}

#[tokio::test]
async fn first_frame_must_be_a_hello() {
    let server = start(true).await;
    let cases = [
        intent_bytes("x", chat_kind("hi")),
        vec![0xFF; 16], // garbage
        Vec::new(),     // decodes, but to a message with no kind
    ];
    for bytes in cases {
        let mut c = Client::connect(server.addr).await;
        c.send_raw(bytes).await;
        c.expect_closed().await;
    }
}

#[tokio::test]
async fn text_frame_before_hello_is_skipped() {
    let server = start(true).await;
    let mut c = Client::connect(server.addr).await;
    c.ws.send(Message::Text("hello?".into())).await.unwrap();
    c.send_raw(hello("dev:gm", "")).await;
    assert!(matches!(
        c.recv().await.kind,
        Some(server_message::Kind::Snapshot(_))
    ));
}

#[tokio::test]
async fn silent_socket_is_closed_by_the_hello_timeout() {
    let server = start(true).await;
    let mut c = Client::connect(server.addr).await;
    // Freeze the clock only now, so connecting ran on real time. With
    // nothing else to do, the runtime then jumps to the server's deadline.
    tokio::time::pause();
    let before = tokio::time::Instant::now();
    c.expect_closed_within(Duration::from_secs(60)).await;
    let waited = before.elapsed();
    assert_eq!(c.heartbeats, 0, "no Heartbeat before a Hello");
    assert!(
        waited >= Duration::from_secs(9) && waited <= Duration::from_secs(11),
        "closed after {waited:?} of virtual time"
    );
}

// -------------------------------------------------------------- broadcast

#[tokio::test]
async fn chat_reaches_everyone_with_the_same_seq() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    alice.send_intent("c1", chat_kind("  hello table ")).await;
    let a = alice.expect_chat("hello table").await;
    let g = gm.expect_chat("hello table").await;
    assert_eq!(a.seq, 1);
    assert_eq!(a.actor_user_id, "alice");
    assert_eq!(g.client_intent_id, "c1");
    assert_eq!(a, g);
}

#[tokio::test]
async fn a_ping_reaches_every_viewer_and_a_spectator_may_not_ping() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    let (mut bob, _) = join(&server, "bob").await;
    let (mut spec, _) = join(&server, "spec").await;
    let ping = |x: f32| {
        intent::Kind::Ping(PingIntent {
            level_id: "l1".into(),
            position: Some(Vec2 { x, y: 7.0 }),
        })
    };
    spec.send_intent("sp-1", ping(1.0)).await;
    let r = spec.recv_rejection().await;
    assert_eq!(
        (r.code.as_str(), r.client_intent_id.as_str()),
        ("not_permitted", "sp-1")
    );
    alice.send_intent("p-1", ping(3.5)).await;
    let mine = alice.recv_event().await;
    assert_eq!((mine.seq, mine.actor_user_id.as_str()), (1, "alice"));
    match mine.kind.as_ref() {
        Some(event::Kind::Pinged(p)) => {
            assert_eq!(p.level_id, "l1");
            assert_eq!(p.position, Some(Vec2 { x: 3.5, y: 7.0 }));
        }
        other => panic!("expected a ping, got {other:?}"),
    }
    for other in [&mut gm, &mut bob, &mut spec] {
        assert_eq!(other.recv_event().await, mine);
    }
}

#[tokio::test]
async fn rejected_intent_goes_only_to_the_sender() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    let (mut bob, _) = join(&server, "bob").await;
    // alice does not control the goblin.
    alice.send_intent("bad-1", move_kind("t-goblin")).await;
    let r = alice.recv_rejection().await;
    assert_eq!(r.client_intent_id, "bad-1");
    assert_eq!(r.code, "not_permitted");
    let s = sentinel(&mut alice, 1).await;
    // The sentinel is the first thing everyone else sees, and it is seq 1:
    // the rejection consumed no sequence number.
    assert_eq!(bob.expect_chat(&s).await.seq, 1);
    assert_eq!(gm.expect_chat(&s).await.seq, 1);
    alice.expect_chat(&s).await;
}

// -------------------------------------------------------------- filtering

#[tokio::test]
async fn snapshot_hides_hp_and_hidden_tokens_from_players() {
    let server = start(true).await;
    let (_g, gm_snap) = join(&server, "gm").await;
    let (_a, alice_snap) = join(&server, "alice").await;
    let (_b, bob_snap) = join(&server, "bob").await;

    assert_eq!(gm_snap.tokens.len(), 3);
    assert!(token_in(&gm_snap, "t-goblin").unwrap().hp_current.is_some());

    // alice: sees her own hp, not the goblin's, and no hidden token.
    assert!(token_in(&alice_snap, "t-hidden").is_none());
    let own = token_in(&alice_snap, "t-alice").unwrap();
    assert_eq!(
        (own.hp_current, own.hp_max, own.hp_temp),
        (Some(10), Some(12), Some(1))
    );
    let goblin = token_in(&alice_snap, "t-goblin").unwrap();
    assert_eq!(
        (goblin.hp_current, goblin.hp_max, goblin.hp_temp),
        (None, None, None)
    );

    // bob controls nothing: no hp at all, not even on alice's token.
    for t in &bob_snap.tokens {
        assert_eq!(
            (t.hp_current, t.hp_max, t.hp_temp),
            (None, None, None),
            "{}",
            t.token_id
        );
    }
}

#[tokio::test]
async fn gm_only_roll_reaches_the_gm_but_not_the_player() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    gm.send_intent("r1", roll_kind(RollVisibility::GmOnly, "secret"))
        .await;
    match gm.recv_event().await.kind {
        Some(event::Kind::DiceRolled(d)) => {
            let roll = d.roll.expect("roll");
            assert_eq!(roll.visibility, RollVisibility::GmOnly as i32);
            assert_eq!(roll.label, "secret");
        }
        other => panic!("expected the roll, got {other:?}"),
    }
    let s = sentinel(&mut gm, 1).await;
    alice.expect_chat(&s).await;
    gm.expect_chat(&s).await;
}

#[tokio::test]
async fn player_roll_is_forced_public() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    alice
        .send_intent("r1", roll_kind(RollVisibility::GmOnly, ""))
        .await;
    for c in [&mut alice, &mut gm] {
        match c.recv_event().await.kind {
            Some(event::Kind::DiceRolled(d)) => {
                assert_eq!(d.roll.unwrap().visibility, RollVisibility::Public as i32);
            }
            other => panic!("expected the roll, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn hidden_token_move_reaches_the_gm_only() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    gm.send_intent("m1", move_kind("t-hidden")).await;
    match gm.recv_event().await.kind {
        Some(event::Kind::TokenMoved(m)) => assert_eq!(m.token_id, "t-hidden"),
        other => panic!("expected the move, got {other:?}"),
    }
    let s = sentinel(&mut gm, 1).await;
    // alice's first message is the chat (seq 2): the move never reached her.
    assert_eq!(alice.expect_chat(&s).await.seq, 2);
    gm.expect_chat(&s).await;
}

#[tokio::test]
async fn set_controllers_delivers_token_and_creature_then_allows_moving() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    let (mut bob, bob_snap) = join(&server, "bob").await;
    assert!(token_in(&bob_snap, "t-goblin")
        .unwrap()
        .hp_current
        .is_none());
    assert!(!bob_snap
        .creatures
        .iter()
        .any(|c| c.creature_id == "c-goblin"));

    gm.send_intent(
        "sc1",
        intent::Kind::SetControllers(SetControllersIntent {
            token_id: "t-goblin".into(),
            controller_user_ids: vec!["bob".into()],
        }),
    )
    .await;

    // bob: the token with hp now visible, then the creature sheet.
    match bob.recv_event().await.kind {
        Some(event::Kind::TokenUpserted(u)) => {
            let t = u.token.expect("token");
            assert_eq!(t.token_id, "t-goblin");
            assert_eq!(t.controller_user_ids, vec!["bob".to_string()]);
            assert_eq!(t.hp_current, Some(10));
        }
        other => panic!("expected TokenUpserted, got {other:?}"),
    }
    match bob.recv_event().await.kind {
        Some(event::Kind::CreatureUpserted(u)) => {
            assert_eq!(u.creature.expect("creature").creature_id, "c-goblin");
        }
        other => panic!("expected CreatureUpserted, got {other:?}"),
    }
    // The GM gets both events too.
    gm.recv_event().await;
    gm.recv_event().await;
    // alice sees the token (hp still hidden) but not the creature sheet.
    match alice.recv_event().await.kind {
        Some(event::Kind::TokenUpserted(u)) => {
            let t = u.token.expect("token");
            assert_eq!((t.token_id.as_str(), t.hp_current), ("t-goblin", None));
        }
        other => panic!("expected TokenUpserted, got {other:?}"),
    }

    // bob can now move it, and everyone who may see it hears about it.
    bob.send_intent("mv1", move_kind("t-goblin")).await;
    for c in [&mut bob, &mut gm, &mut alice] {
        let e = c.recv_event().await;
        match e.kind {
            Some(event::Kind::TokenMoved(m)) => assert_eq!(m.token_id, "t-goblin"),
            other => panic!("expected TokenMoved, got {other:?}"),
        }
        assert_eq!(e.seq, 3);
    }
    // alice never got the creature sheet: her next message is the sentinel.
    let s = sentinel(&mut gm, 1).await;
    alice.expect_chat(&s).await;
}

#[tokio::test]
async fn seq_strictly_increases_across_intents() {
    let server = start(true).await;
    let (mut alice, snap) = join(&server, "alice").await;
    let (mut gm, _) = join(&server, "gm").await;
    for i in 0..6 {
        alice
            .send_intent(&format!("c{i}"), chat_kind(&format!("m{i}")))
            .await;
    }
    let mut last = snap.seq;
    for i in 0..6 {
        let e = alice.expect_chat(&format!("m{i}")).await;
        assert!(e.seq > last, "seq {} after {last}", e.seq);
        last = e.seq;
    }
    // A rejection in the middle does not disturb the numbering.
    alice.send_intent("bad", move_kind("t-goblin")).await;
    alice.send_intent("c-last", chat_kind("last")).await;
    alice.recv_rejection().await;
    let after = alice.expect_chat("last").await.seq;
    assert_eq!(after, last + 1);
    // The GM saw the same strictly increasing sequence.
    let mut gm_last = 0;
    for i in 0..6 {
        let e = gm.expect_chat(&format!("m{i}")).await;
        assert!(e.seq > gm_last);
        gm_last = e.seq;
    }
    assert_eq!(gm.expect_chat("last").await.seq, after);
}

// ------------------------------------------------------- hostile / robust

#[tokio::test]
async fn oversized_message_ends_the_connection() {
    let server = start(true).await;
    let big = intent_bytes("big", chat_kind(&"x".repeat(MAX_MESSAGE_BYTES + 1024)));
    assert!(big.len() > MAX_MESSAGE_BYTES);
    // After joining. The server may reset before the write finishes.
    let (mut c, _) = join(&server, "alice").await;
    let _ = c.ws.send(Message::Binary(big.clone().into())).await;
    c.expect_closed().await;
    // Before joining.
    let mut c = Client::connect(server.addr).await;
    let _ = c.ws.send(Message::Binary(big.into())).await;
    c.expect_closed().await;
}

#[tokio::test]
async fn garbage_after_join_closes_the_connection() {
    let server = start(true).await;
    let (mut c, _) = join(&server, "alice").await;
    c.send_raw(vec![0xFF; 16]).await;
    c.expect_closed().await;
}

#[tokio::test]
async fn text_frames_and_a_second_hello_are_ignored() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    alice
        .ws
        .send(Message::Text("not binary".into()))
        .await
        .unwrap();
    alice.send_raw(hello("dev:gm", "")).await; // would change identity if honoured
    alice.send_raw(hello("dev:mallory", "")).await; // would close if honoured
    alice.send_intent("c1", chat_kind("still here")).await;
    let e = alice.expect_chat("still here").await;
    assert_eq!(e.actor_user_id, "alice");
    gm.expect_chat("still here").await;
    // The second Hello did not make alice the GM.
    alice.send_intent("bad", move_kind("t-goblin")).await;
    assert_eq!(alice.recv_rejection().await.code, "not_permitted");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_client_that_stops_reading_is_dropped() {
    const MESSAGES: u32 = 12_000;
    let server = start(true).await;
    let (mut slow, _) = join(&server, "alice").await;
    // `slow` never reads while the GM floods. Once its socket buffers are
    // full its connection task blocks in send and the 256-event broadcast
    // buffer overflows. The GM waits for each echo so it cannot lag itself.
    // The rate limit is per connection (#136), so the flood comes from many
    // GM connections, each spending its burst and reading its own echoes.
    let text = "x".repeat(2000);
    let per_conn = tt_server::net::RATE_BURST;
    for _ in 0..(MESSAGES / per_conn) {
        let (mut flooder, _) = join(&server, "gm").await;
        for _ in 0..per_conn {
            flooder.send_intent("flood", chat_kind(&text)).await;
        }
        for _ in 0..per_conn {
            flooder.expect_chat(&text).await;
        }
    }
    // Drain what the slow client was sent; the stream must then end.
    let mut received = 0u32;
    loop {
        let next = tokio::time::timeout(WAIT, slow.ws.next())
            .await
            .expect("slow client sees the close in time");
        match next {
            // Heartbeats (#209) are not events: they fall to `continue`.
            Some(Ok(Message::Binary(b))) if !is_heartbeat(&b) => received += 1,
            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
            Some(Ok(_)) => continue,
        }
    }
    // The snapshot counts as one binary frame.
    assert!(
        received <= MESSAGES,
        "slow client got {received} of {MESSAGES} events: it was not dropped"
    );
    // The server and the GM are fine.
    let (mut gm, _) = join(&server, "gm").await;
    gm.send_intent("after", chat_kind("alive")).await;
    gm.expect_chat("alive").await;
}

// ------------------------------------------------------------------ media

fn media_config() -> MediaConfig {
    MediaConfig::new("wss://sfu.example.test", "test-key", "test-secret-not-real")
        .expect("valid test config")
}

/// Decode the claims of a compact JWT (no signature check here; the unit
/// tests verify signatures).
fn claims_of(token: &str) -> serde_json::Value {
    use base64::Engine as _;
    let payload = token.split('.').nth(1).expect("three segments");
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .expect("base64url");
    serde_json::from_slice(&bytes).expect("json claims")
}

#[tokio::test]
async fn player_and_spectator_get_scoped_tokens_for_themselves_only() {
    let server = start_with_media(true, Some(media_config())).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    let (mut spec, _) = join(&server, "spec").await;

    alice.request_media().await;
    let a = alice.recv_media_token().await;
    assert_eq!(a.sfu_url, "wss://sfu.example.test");
    assert_eq!(a.room, "tt-camp");
    assert!(a.can_publish);
    let c = claims_of(&a.token);
    assert_eq!(c["iss"], "test-key");
    assert_eq!(c["sub"], "alice");
    assert_eq!(c["name"], "alice");
    assert_eq!(c["video"]["room"], "tt-camp");
    assert_eq!(c["video"]["roomJoin"], true);
    assert_eq!(c["video"]["canPublish"], true);
    assert_eq!(c["video"]["canPublishData"], true);
    assert_eq!(c["video"]["canSubscribe"], true);
    assert_eq!(c["exp"].as_i64().unwrap() - c["nbf"].as_i64().unwrap(), 600);
    assert_eq!(a.expires_at_ms, c["exp"].as_i64().unwrap() * 1000);

    spec.request_media().await;
    let s = spec.recv_media_token().await;
    assert!(!s.can_publish);
    assert_eq!(s.room, "tt-camp");
    let c = claims_of(&s.token);
    assert_eq!(c["sub"], "spec");
    assert_eq!(c["video"]["canPublish"], false);
    assert_eq!(c["video"]["canPublishData"], false);
    assert_eq!(c["video"]["canSubscribe"], true);
    assert_eq!(c["video"]["roomJoin"], true);
    assert_ne!(a.token, s.token);

    // Nobody else saw anything, and no seq was used: the sentinel is the
    // first message for everyone and has seq 1.
    let text = sentinel(&mut alice, 1).await;
    assert_eq!(gm.expect_chat(&text).await.seq, 1);
    assert_eq!(spec.expect_chat(&text).await.seq, 1);
    alice.expect_chat(&text).await;
}

#[tokio::test]
async fn repeated_media_requests_each_get_a_token() {
    let server = start_with_media(true, Some(media_config())).await;
    let (mut gm, _) = join(&server, "gm").await;
    for _ in 0..3 {
        gm.request_media().await;
        let m = gm.recv_media_token().await;
        assert!(m.can_publish);
        assert_eq!(claims_of(&m.token)["sub"], "gm");
    }
}

#[tokio::test]
async fn media_off_rejects_only_the_requester() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    for _ in 0..2 {
        alice.request_media().await;
        let r = alice.recv_rejection().await;
        assert_eq!(r.code, "media_not_configured");
        assert_eq!(r.client_intent_id, "");
    }
    let text = sentinel(&mut alice, 1).await;
    assert_eq!(gm.expect_chat(&text).await.seq, 1);
    alice.expect_chat(&text).await;
}

#[tokio::test]
async fn media_request_before_hello_closes_the_socket() {
    let server = start_with_media(true, Some(media_config())).await;
    let mut c = Client::connect(server.addr).await;
    c.request_media().await;
    c.expect_closed().await;
}

// ------------------------------------------------------------- use_ability

/// Fixed dice: cycles through `values`; a d-N die shows `value % N + 1`.
struct FixedRolls {
    values: Vec<u64>,
    i: usize,
}

impl tt_rules::dice::Rng for FixedRolls {
    fn next_u64(&mut self) -> u64 {
        let v = self.values[self.i % self.values.len()];
        self.i += 1;
        v
    }
}

impl RollSource for FixedRolls {
    fn take_failure(&mut self) -> bool {
        false
    }
}

const PREGEN_SEED: &str = include_str!("../../../contracts/fixtures/seeds/pregen-table.json");

/// The pregen table with fixed dice, on 127.0.0.1 only.
async fn start_pregen(values: Vec<u64>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    assert!(addr.ip().is_loopback());
    let handle = tokio::spawn(serve(
        listener,
        Config {
            seed: serde_json::from_str(PREGEN_SEED).expect("pregen seed parses"),
            auth: AuthMode::Dev,
            media: None,
            assets: None,
            rolls: Some(Box::new(FixedRolls { values, i: 0 })),
        },
    ));
    Server { addr, handle }
}

fn token_event(e: &Event) -> &Token {
    match e.kind.as_ref() {
        Some(event::Kind::TokenUpserted(u)) => u.token.as_ref().expect("token"),
        other => panic!("expected TokenUpserted, got {other:?}"),
    }
}

#[tokio::test]
async fn player_attack_damages_the_goblin_and_only_the_gm_sees_the_numbers() {
    // Attack: d20 15 + 5 = 20 beats the goblin's AC 13. Damage: 1d8 shows 3,
    // +3 = 6. The goblin goes from 9 to 3 hit points: bloodied.
    let server = start_pregen(vec![14, 2]).await;
    let (mut gm, _) = join(&server, "mock-gm").await;
    let (mut player, snapshot) = join(&server, "mock-player").await;
    assert!(
        snapshot
            .creatures
            .iter()
            .all(|c| c.creature_id != "creature-goblin"),
        "the goblin's sheet is not in the player's snapshot"
    );

    player
        .send_intent(
            "atk-1",
            intent::Kind::UseAbility(UseAbilityIntent {
                source_token_id: "token-brannoch".into(),
                ability_id: "longsword".into(),
                target_token_ids: vec!["token-goblin".into()],
                ..Default::default()
            }),
        )
        .await;
    let from_player = player.recv_event().await;
    let from_gm = gm.recv_event().await;
    // The player cannot see the goblin's sheet: no applied damage (#133);
    // otherwise the same resolution.
    let mut player_view = from_player.clone();
    let Some(event::Kind::ResolutionUpdated(gm_u)) = from_gm.kind.as_ref() else {
        panic!("expected ResolutionUpdated, got {:?}", from_gm.kind);
    };
    let gm_damage = gm_u.resolution.as_ref().expect("resolution").outcomes[0]
        .damage
        .clone();
    assert_eq!(gm_damage.len(), 1, "the GM sees applied damage");
    if let Some(event::Kind::ResolutionUpdated(u)) = player_view.kind.as_mut() {
        let o = &mut u.resolution.as_mut().expect("resolution").outcomes[0];
        assert!(o.damage.is_empty(), "the player does not");
        o.damage = gm_damage;
    }
    assert_eq!(player_view, from_gm, "otherwise the same resolution");
    assert_eq!(from_player.seq, 1);
    assert_eq!(from_player.client_intent_id, "atk-1");
    assert_eq!(from_player.actor_user_id, "mock-player");
    let Some(event::Kind::ResolutionUpdated(u)) = from_player.kind else {
        panic!("expected ResolutionUpdated, got {:?}", from_player.kind);
    };
    let r = u.resolution.expect("resolution");
    assert_eq!(r.state, ResolutionState::Done as i32);
    assert_eq!(r.outcomes.len(), 1);
    let o = &r.outcomes[0];
    assert_eq!(o.token_id, "token-goblin");
    assert_eq!(o.outcome, HitOutcome::Hit as i32);
    assert_eq!(o.roll.as_ref().expect("attack").total, 20);
    assert_eq!(o.damage_rolls.len(), 1);
    assert_eq!(o.damage_rolls[0].total, 6);
    assert_eq!(o.damage_rolls[0].roller_user_id, "mock-player");
    assert!(o.damage.is_empty());

    // Then the goblin's token, with the same seq and intent id for both.
    let to_player = player.recv_event().await;
    let to_gm = gm.recv_event().await;
    assert_eq!((to_player.seq, to_gm.seq), (2, 2));
    assert_eq!(to_player.client_intent_id, "atk-1");
    let (p, g) = (token_event(&to_player), token_event(&to_gm));
    assert_eq!(
        (p.token_id.as_str(), g.token_id.as_str()),
        ("token-goblin", "token-goblin")
    );
    assert_eq!(p.health_state, HealthState::Bloodied as i32);
    assert_eq!(g.health_state, HealthState::Bloodied as i32);
    assert_eq!(
        (g.hp_current, g.hp_max, g.hp_temp),
        (Some(3), Some(9), g.hp_temp)
    );
    assert_eq!((p.hp_current, p.hp_max, p.hp_temp), (None, None, None));

    // Nothing else followed (no creature event, nothing for the goblin sheet).
    let s = sentinel(&mut player, 1).await;
    player.expect_chat(&s).await;
    gm.expect_chat(&s).await;
}

#[tokio::test]
async fn a_hidden_token_is_created_and_removed_for_the_gm_alone() {
    let server = start_pregen(vec![0]).await;
    let (mut gm, _) = join(&server, "mock-gm").await;
    let (mut player, _) = join(&server, "mock-player").await;
    let create = |hidden: bool| {
        intent::Kind::CreateToken(CreateTokenIntent {
            scene_id: "scene-mock".into(),
            creature_id: "creature-goblin".into(),
            position: Some(Vec2 { x: 210.0, y: 210.0 }),
            hidden,
            ..Default::default()
        })
    };

    gm.send_intent("mk-1", create(true)).await;
    let made = gm.recv_event().await;
    let token_id = token_event(&made).token_id.clone();
    assert!(!token_id.is_empty());
    assert!(token_event(&made).hidden);
    assert_eq!(token_event(&made).hp_current, Some(9));
    gm.send_intent(
        "rm-1",
        intent::Kind::RemoveToken(RemoveTokenIntent {
            token_id: token_id.clone(),
        }),
    )
    .await;
    let gone = gm.recv_event().await;
    assert_eq!(gone.seq, made.seq + 1);
    match gone.kind {
        Some(event::Kind::TokenRemoved(r)) => assert_eq!(r.token_id, token_id),
        other => panic!("expected TokenRemoved, got {other:?}"),
    }
    // The player received neither: the sentinel is the next thing.
    let s = sentinel(&mut gm, 1).await;
    player.expect_chat(&s).await;
    gm.expect_chat(&s).await;

    // A visible token goes to everyone, and so does its removal.
    gm.send_intent("mk-2", create(false)).await;
    let made = gm.recv_event().await;
    let seen = player.recv_event().await;
    assert_eq!(token_event(&seen).token_id, token_event(&made).token_id);
    assert_eq!(
        token_event(&seen).hp_current,
        None,
        "no numbers for a player"
    );
    let token_id = token_event(&made).token_id.clone();
    gm.send_intent(
        "rm-2",
        intent::Kind::RemoveToken(RemoveTokenIntent {
            token_id: token_id.clone(),
        }),
    )
    .await;
    for client in [&mut gm, &mut player] {
        match client.recv_event().await.kind {
            Some(event::Kind::TokenRemoved(r)) => assert_eq!(r.token_id, token_id),
            other => panic!("expected TokenRemoved, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn the_gm_undoes_a_players_attack_and_both_see_it() {
    let server = start_pregen(vec![14, 2]).await;
    let (mut gm, _) = join(&server, "mock-gm").await;
    let (mut player, _) = join(&server, "mock-player").await;
    player
        .send_intent(
            "atk-1",
            intent::Kind::UseAbility(UseAbilityIntent {
                source_token_id: "token-brannoch".into(),
                ability_id: "longsword".into(),
                target_token_ids: vec!["token-goblin".into()],
                ..Default::default()
            }),
        )
        .await;
    let resolution = player.recv_event().await;
    assert_eq!(gm.recv_event().await.seq, resolution.seq);
    assert!(matches!(
        resolution.kind,
        Some(event::Kind::ResolutionUpdated(_))
    ));
    let hit = player.recv_event().await;
    assert_eq!(token_event(&gm.recv_event().await).hp_current, Some(3));
    assert_eq!(token_event(&hit).hp_current, None);

    // A player may not undo; only the sender hears the refusal.
    player
        .send_intent(
            "undo-p",
            intent::Kind::Undo(UndoIntent {
                event_seq: resolution.seq,
            }),
        )
        .await;
    assert_eq!(player.recv_rejection().await.code, "not_permitted");

    gm.send_intent(
        "undo-1",
        intent::Kind::Undo(UndoIntent {
            event_seq: resolution.seq,
        }),
    )
    .await;
    for (client, is_gm) in [(&mut gm, true), (&mut player, false)] {
        let restored = client.recv_event().await;
        assert_eq!(restored.client_intent_id, "undo-1");
        let t = token_event(&restored);
        assert_eq!(t.token_id, "token-goblin");
        assert_eq!(t.health_state, HealthState::Healthy as i32);
        if is_gm {
            assert_eq!((t.hp_current, t.hp_max), (Some(9), Some(9)));
        } else {
            assert_eq!((t.hp_current, t.hp_max, t.hp_temp), (None, None, None));
        }
        let mut undone = Vec::new();
        for _ in 0..2 {
            match client.recv_event().await.kind {
                Some(event::Kind::EventUndone(u)) => undone.push(u.undone_seq),
                other => panic!("expected EventUndone, got {other:?}"),
            }
        }
        assert_eq!(undone, [resolution.seq, resolution.seq + 1]);
    }
    let s = sentinel(&mut gm, 1).await;
    player.expect_chat(&s).await;
    gm.expect_chat(&s).await;
}

#[tokio::test]
async fn a_gm_starts_an_encounter_and_the_player_ends_only_brannochs_turn() {
    // Initiative d20s show 15 and 5: Brannoch 15 + 2 goes first, the goblin
    // 5 + 2 second.
    let server = start_pregen(vec![14, 4]).await;
    let (mut gm, _) = join(&server, "mock-gm").await;
    let (mut player, _) = join(&server, "mock-player").await;
    gm.send_intent(
        "start-1",
        intent::Kind::StartEncounter(StartEncounterIntent {
            scene_id: "scene-mock".into(),
            token_ids: vec!["token-brannoch".into(), "token-goblin".into()],
        }),
    )
    .await;
    for client in [&mut gm, &mut player] {
        let mut totals = Vec::new();
        for n in 0..2 {
            let e = client.recv_event().await;
            assert_eq!(e.seq, n as u64 + 1);
            assert_eq!(e.client_intent_id, "start-1");
            let Some(event::Kind::DiceRolled(d)) = e.kind else {
                panic!("expected DiceRolled, got {:?}", e.kind);
            };
            let r = d.roll.expect("roll");
            assert_eq!(r.purpose, RollPurpose::Initiative as i32);
            assert_eq!(r.visibility, RollVisibility::Public as i32);
            assert!(r.label.ends_with("initiative"), "{}", r.label);
            assert!(!r.roll_id.is_empty());
            totals.push(r.total);
        }
        assert_eq!(totals, [17, 7]);
        let e = client.recv_event().await;
        assert_eq!(e.seq, 3);
        let Some(event::Kind::EncounterUpdated(u)) = e.kind else {
            panic!("expected EncounterUpdated, got {:?}", e.kind);
        };
        let enc = u.encounter.expect("encounter");
        assert_eq!((enc.round, enc.turn_index), (1, 0));
        let order: Vec<_> = enc.combatants.iter().map(|c| c.token_id.as_str()).collect();
        assert_eq!(order, ["token-brannoch", "token-goblin"]);
        client.encounter_id = enc.encounter_id;
    }
    let id = player.encounter_id.clone();

    // Brannoch is current: his controller may end the turn.
    player
        .send_intent(
            "end-1",
            intent::Kind::EndTurn(EndTurnIntent {
                encounter_id: id.clone(),
            }),
        )
        .await;
    for client in [&mut gm, &mut player] {
        let e = client.recv_event().await;
        assert_eq!((e.seq, e.client_intent_id.as_str()), (4, "end-1"));
        let Some(event::Kind::EncounterUpdated(u)) = e.kind else {
            panic!("expected EncounterUpdated, got {:?}", e.kind);
        };
        assert_eq!(u.encounter.expect("encounter").turn_index, 1);
    }

    // The goblin is current: the player may not end its turn, and only the
    // sender hears about it.
    player
        .send_intent(
            "end-2",
            intent::Kind::EndTurn(EndTurnIntent {
                encounter_id: id.clone(),
            }),
        )
        .await;
    assert_eq!(player.recv_rejection().await.code, "not_permitted");
    let s = sentinel(&mut gm, 1).await;
    player.expect_chat(&s).await;
    gm.expect_chat(&s).await;

    // The GM can, and a late joiner's snapshot carries the encounter.
    gm.send_intent(
        "end-3",
        intent::Kind::EndTurn(EndTurnIntent { encounter_id: id }),
    )
    .await;
    for client in [&mut gm, &mut player] {
        let e = client.recv_event().await;
        let Some(event::Kind::EncounterUpdated(u)) = e.kind else {
            panic!("expected EncounterUpdated, got {:?}", e.kind);
        };
        let enc = u.encounter.expect("encounter");
        assert_eq!((enc.round, enc.turn_index), (2, 0));
    }
    let (_late, snap) = join(&server, "mock-player").await;
    assert_eq!(snap.encounters.len(), 1);
}

#[tokio::test]
async fn players_get_their_copy_of_an_encounter_with_a_hidden_combatant() {
    // #207 over the real fan-out: one roll and the copy without t-hidden for
    // alice, both rolls and the whole encounter for the GM.
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    gm.send_intent(
        "start-1",
        intent::Kind::StartEncounter(StartEncounterIntent {
            scene_id: "s1".into(),
            token_ids: vec!["t-alice".into(), "t-hidden".into()],
        }),
    )
    .await;
    let order = |e: Event| -> Vec<String> {
        let Some(event::Kind::EncounterUpdated(u)) = e.kind else {
            panic!("expected EncounterUpdated, got {:?}", e.kind);
        };
        let enc = u.encounter.expect("encounter");
        assert_eq!(
            enc.combatants.iter().map(|c| c.order).collect::<Vec<_>>(),
            (0..enc.combatants.len() as u32).collect::<Vec<_>>()
        );
        let mut ids: Vec<String> = enc.combatants.into_iter().map(|c| c.token_id).collect();
        ids.sort();
        ids
    };
    for n in 1..=2 {
        let e = gm.recv_event().await;
        assert_eq!(e.seq, n);
        assert!(matches!(e.kind, Some(event::Kind::DiceRolled(_))));
    }
    assert_eq!(order(gm.recv_event().await), ["t-alice", "t-hidden"]);
    let e = alice.recv_event().await;
    assert_eq!(e.seq, 1);
    let Some(event::Kind::DiceRolled(d)) = e.kind else {
        panic!("expected DiceRolled, got {:?}", e.kind);
    };
    assert_eq!(d.roll.expect("roll").label, "t-alice initiative");
    let e = alice.recv_event().await;
    assert_eq!(e.seq, 3, "the hidden roll is a gap");
    assert_eq!(order(e), ["t-alice"]);
    let s = sentinel(&mut gm, 1).await;
    alice.expect_chat(&s).await;
    let (_late, snap) = join(&server, "alice").await;
    assert_eq!(snap.encounters.len(), 1);
    assert_eq!(snap.encounters[0].combatants.len(), 1);
}

// ------------------------------------------------- history and resume (#126)

/// Hello with a resume request.
fn hello_resume(user: &str, last_seq: u64, instance: &str) -> Vec<u8> {
    client_message(client_message::Kind::Hello(Hello {
        campaign_id: String::new(),
        session_token: format!("dev:{user}"),
        last_seq,
        server_instance: instance.into(),
    }))
}

/// Connect and send a resume Hello (nothing read yet).
async fn reconnect(server: &Server, user: &str, last_seq: u64, instance: &str) -> Client {
    let mut c = Client::connect(server.addr).await;
    c.send_raw(hello_resume(user, last_seq, instance)).await;
    c
}

fn chat_text(e: &Event) -> &str {
    match e.kind.as_ref() {
        Some(event::Kind::ChatPosted(c)) => &c.text,
        other => panic!("expected chat, got {other:?}"),
    }
}

#[tokio::test]
async fn a_fresh_join_gets_the_instance_and_the_visible_history_oldest_first() {
    let server = start(true).await;
    let (mut gm, snap0) = join(&server, "gm").await;
    assert!(snap0.history.is_empty());
    assert_eq!(snap0.server_instance.len(), 32);
    gm.send_intent("c1", chat_kind("one")).await;
    gm.send_intent("r1", roll_kind(RollVisibility::Public, "open"))
        .await;
    gm.send_intent("r2", roll_kind(RollVisibility::GmOnly, "secret"))
        .await;
    gm.send_intent("m1", move_kind("t-goblin")).await;
    gm.send_intent("c2", chat_kind("two")).await;
    for _ in 0..5 {
        gm.recv_event().await;
    }

    let (_g, gm_snap) = join(&server, "gm").await;
    assert_eq!(gm_snap.server_instance, snap0.server_instance);
    assert_eq!(gm_snap.seq, 5);
    // Map events are not chat history; the GM sees the secret roll.
    let seqs: Vec<u64> = gm_snap.history.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [1, 2, 3, 5]);

    let (_a, alice) = join(&server, "alice").await;
    let seqs: Vec<u64> = alice.history.iter().map(|e| e.seq).collect();
    assert_eq!(seqs, [1, 2, 5], "the GM_ONLY roll (seq 3) is withheld");
    assert_eq!(chat_text(&alice.history[0]), "one");
    assert_eq!(chat_text(&alice.history[2]), "two");
}

#[tokio::test]
async fn another_server_run_has_another_instance_id() {
    let a = start(true).await;
    let b = start(true).await;
    let (_ca, sa) = join(&a, "gm").await;
    let (_cb, sb) = join(&b, "gm").await;
    assert_ne!(sa.server_instance, sb.server_instance);
}

#[tokio::test]
async fn history_keeps_only_the_newest_200_events() {
    let server = start(true).await;
    // The rate limit is per connection (#136): a new GM socket every 30 chats.
    let mut gm = join(&server, "gm").await.0;
    for n in 0..230 {
        if n % 30 == 0 {
            gm = join(&server, "gm").await.0;
        }
        gm.send_intent(&format!("c{n}"), chat_kind(&format!("m{n}")))
            .await;
        gm.expect_chat(&format!("m{n}")).await;
    }
    let (_a, alice) = join(&server, "alice").await;
    assert_eq!(alice.history.len(), 200);
    assert_eq!(chat_text(&alice.history[0]), "m30");
    assert_eq!(chat_text(&alice.history[199]), "m229");
    assert!(alice.history.windows(2).all(|w| w[0].seq < w[1].seq));
}

#[tokio::test]
async fn a_players_history_has_no_hidden_results_and_no_monster_dice() {
    // Initiative d20s 15 and 5; the goblin's roll is public but its sheet is
    // not the player's. A hidden goblin then attacks Brannoch.
    let server = start_pregen(vec![14, 4]).await;
    let (mut gm, _) = join(&server, "mock-gm").await;
    gm.send_intent(
        "start-1",
        intent::Kind::StartEncounter(StartEncounterIntent {
            scene_id: "scene-mock".into(),
            token_ids: vec!["token-brannoch".into(), "token-goblin".into()],
        }),
    )
    .await;
    for _ in 0..3 {
        gm.recv_event().await;
    }
    gm.send_intent("gmroll", roll_kind(RollVisibility::GmOnly, "secret"))
        .await;
    gm.recv_event().await;
    gm.send_intent(
        "mk",
        intent::Kind::CreateToken(CreateTokenIntent {
            scene_id: "scene-mock".into(),
            creature_id: "creature-goblin".into(),
            position: Some(Vec2 { x: 210.0, y: 210.0 }),
            hidden: true,
            ..Default::default()
        }),
    )
    .await;
    let hidden_id = token_event(&gm.recv_event().await).token_id.clone();
    gm.send_intent(
        "stab",
        intent::Kind::UseAbility(UseAbilityIntent {
            source_token_id: hidden_id,
            ability_id: "rusty-blade".into(),
            target_token_ids: vec!["token-brannoch".into()],
            ..Default::default()
        }),
    )
    .await;
    while gm.recv_event().await.client_intent_id != "stab" {}

    let (_g, gm_snap) = join(&server, "mock-gm").await;
    let gm_results = gm_snap
        .history
        .iter()
        .filter(|e| matches!(e.kind, Some(event::Kind::ResolutionUpdated(_))))
        .count();
    assert_eq!(gm_results, 1, "the GM sees the hidden goblin's attack");

    let (_p, player) = join(&server, "mock-player").await;
    let mut dice = Vec::new();
    for e in &player.history {
        match e.kind.as_ref() {
            Some(event::Kind::DiceRolled(d)) => {
                let r = d.roll.as_ref().expect("roll");
                assert_eq!(r.visibility, RollVisibility::Public as i32);
                dice.push(r.dice.len());
            }
            other => panic!("only the two initiative rolls may be here, got {other:?}"),
        }
    }
    assert_eq!(dice.len(), 2);
    assert!(dice.contains(&0), "the monster's dice are blank");
    assert!(dice.iter().any(|n| *n > 0), "Brannoch's dice are not");
}

#[tokio::test]
async fn undone_results_come_with_their_undo_in_the_history() {
    let server = start_pregen(vec![14, 2]).await;
    let (mut gm, _) = join(&server, "mock-gm").await;
    let (mut player, _) = join(&server, "mock-player").await;
    player
        .send_intent(
            "atk-1",
            intent::Kind::UseAbility(UseAbilityIntent {
                source_token_id: "token-brannoch".into(),
                ability_id: "longsword".into(),
                target_token_ids: vec!["token-goblin".into()],
                ..Default::default()
            }),
        )
        .await;
    for _ in 0..2 {
        gm.recv_event().await;
    }
    gm.send_intent("undo", intent::Kind::Undo(UndoIntent { event_seq: 1 }))
        .await;
    for _ in 0..3 {
        gm.recv_event().await;
    }
    let (_p, snap) = join(&server, "mock-player").await;
    let kinds: Vec<(u64, &str)> = snap
        .history
        .iter()
        .map(|e| match e.kind {
            Some(event::Kind::ResolutionUpdated(_)) => (e.seq, "result"),
            Some(event::Kind::EventUndone(_)) => (e.seq, "undone"),
            _ => (e.seq, "other"),
        })
        .collect();
    // Seq 2 is the goblin's token (not chat), 3 the restored token; 4 undoes
    // the result, 5 the token change (not chat history).
    assert_eq!(kinds, [(1, "result"), (4, "undone")]);
}

#[tokio::test]
async fn resume_replays_exactly_the_missed_events_and_no_snapshot() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, snap) = join(&server, "alice").await;
    gm.send_intent("c1", chat_kind("a")).await;
    alice.expect_chat("a").await;
    // Alice's connection drops here, having applied seq 1.
    drop(alice);
    gm.send_intent("c2", chat_kind("b")).await;
    gm.send_intent("r1", roll_kind(RollVisibility::GmOnly, "secret"))
        .await;
    gm.send_intent("m1", move_kind("t-goblin")).await;
    gm.send_intent("c3", chat_kind("c")).await;
    for _ in 0..5 {
        gm.recv_event().await;
    }

    let mut again = reconnect(&server, "alice", 1, &snap.server_instance).await;
    // No Snapshot: the first message is an event. The GM_ONLY roll (seq 3)
    // is withheld as it would be live; the goblin move (4) she may see.
    let seqs = [
        again.recv_event().await.seq,
        again.recv_event().await.seq,
        again.recv_event().await.seq,
    ];
    assert_eq!(seqs, [2, 4, 5]);
    // Then live, with nothing duplicated.
    gm.send_intent("c4", chat_kind("d")).await;
    assert_eq!(again.expect_chat("d").await.seq, 6);
}

// -------------------------------------------------------------- heartbeat

fn is_heartbeat_message(m: &ServerMessage) -> bool {
    matches!(m.kind, Some(server_message::Kind::Heartbeat(_)))
}

#[tokio::test]
async fn a_joined_client_gets_a_heartbeat_after_its_snapshot_and_then_regularly() {
    let server = start(true).await;
    let mut c = Client::connect(server.addr).await;
    c.send_raw(hello("dev:alice", "")).await;
    let first = c.recv_any(WAIT).await;
    assert!(
        matches!(first.kind, Some(server_message::Kind::Snapshot(_))),
        "the Snapshot comes first, got {first:?}"
    );
    // The first Heartbeat follows the Snapshot at once.
    let next = c.recv_any(WAIT).await;
    assert!(
        is_heartbeat_message(&next),
        "expected a Heartbeat, got {next:?}"
    );
    // And another within HEARTBEAT_EVERY plus a second.
    let limit = HEARTBEAT_EVERY + Duration::from_secs(1);
    let next = c.recv_any(limit).await;
    assert!(
        is_heartbeat_message(&next),
        "expected a Heartbeat, got {next:?}"
    );
}

#[tokio::test]
async fn after_a_resume_the_first_heartbeat_follows_the_last_replayed_event() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, snap) = join(&server, "alice").await;
    gm.send_intent("c1", chat_kind("a")).await;
    alice.expect_chat("a").await;
    drop(alice);
    gm.send_intent("c2", chat_kind("b")).await;
    gm.send_intent("c3", chat_kind("c")).await;
    gm.expect_chat("a").await;
    gm.expect_chat("b").await;
    gm.expect_chat("c").await;

    let mut again = reconnect(&server, "alice", 1, &snap.server_instance).await;
    let mut kinds = Vec::new();
    for _ in 0..3 {
        kinds.push(match again.recv_any(WAIT).await.kind {
            Some(server_message::Kind::Event(e)) => format!("event {}", e.seq),
            Some(server_message::Kind::Heartbeat(_)) => "heartbeat".to_string(),
            other => panic!("expected an event or a Heartbeat, got {other:?}"),
        });
    }
    assert_eq!(kinds, ["event 2", "event 3", "heartbeat"]);
}

#[tokio::test]
async fn resume_at_the_current_seq_replays_nothing_and_continues_live() {
    let server = start(true).await;
    let (mut gm, snap) = join(&server, "gm").await;
    gm.send_intent("c1", chat_kind("a")).await;
    gm.expect_chat("a").await;
    let mut again = reconnect(&server, "gm", 1, &snap.server_instance).await;
    gm.send_intent("c2", chat_kind("b")).await;
    assert_eq!(again.expect_chat("b").await.seq, 2);
}

#[tokio::test]
async fn a_resume_that_cannot_be_honoured_gets_a_snapshot() {
    let server = start(true).await;
    let (mut gm, snap) = join(&server, "gm").await;
    gm.send_intent("c1", chat_kind("a")).await;
    gm.send_intent("c2", chat_kind("b")).await;
    gm.expect_chat("a").await;
    gm.expect_chat("b").await;
    let inst = snap.server_instance.clone();
    for (last_seq, instance) in [
        (0, inst.as_str()),         // fresh join
        (1, "some-older-instance"), // the server restarted
        (1, ""),                    // no instance sent
        (3, inst.as_str()),         // ahead of the server
    ] {
        let mut c = reconnect(&server, "alice", last_seq, instance).await;
        match c.recv().await.kind {
            Some(server_message::Kind::Snapshot(s)) => {
                assert_eq!(s.seq, 2);
                assert_eq!(s.server_instance, inst);
                assert_eq!(s.history.len(), 2);
            }
            other => panic!("({last_seq}, {instance:?}) expected a Snapshot, got {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn events_broadcast_during_a_resume_are_neither_lost_nor_repeated() {
    const TOTAL: u64 = 200;
    let server = start(true).await;
    let (mut gm, snap) = join(&server, "gm").await;
    gm.send_intent("c0", chat_kind("first")).await;
    gm.expect_chat("first").await;

    // The GM floods (from several sockets: the rate limit is per connection,
    // #136) while several clients resume from seq 1 at different moments.
    let per_socket = 34_u64;
    let mut floods = Vec::new();
    for k in 0..6_u64 {
        let addr = server.addr;
        floods.push(tokio::spawn(async move {
            let mut c = Client::connect(addr).await;
            c.send_raw(hello("dev:gm", "")).await;
            let _snapshot = c.recv().await;
            for n in 0..per_socket {
                let id = k * per_socket + n + 1;
                if id >= TOTAL {
                    break;
                }
                c.send_intent(&format!("f{id}"), chat_kind(&format!("f{id}")))
                    .await;
                if n % 8 == 0 {
                    tokio::task::yield_now().await;
                }
            }
            c
        }));
    }
    let mut readers = Vec::new();
    for i in 0..8_u64 {
        let addr = server.addr;
        let inst = snap.server_instance.clone();
        readers.push(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(i * 3)).await;
            let mut c = Client::connect(addr).await;
            c.send_raw(hello_resume("alice", 1, &inst)).await;
            let mut seqs = Vec::new();
            while seqs.last() != Some(&TOTAL) {
                // A Snapshot here would panic: it is not an event.
                seqs.push(c.recv_event().await.seq);
            }
            seqs
        }));
    }
    let want: Vec<u64> = (2..=TOTAL).collect();
    for r in readers {
        assert_eq!(r.await.expect("reader"), want);
    }
    for f in floods {
        drop(f.await.expect("flood"));
    }
    drop(gm);
}

// -------------------------------------------------------------- rate limit

#[tokio::test]
async fn a_burst_over_the_limit_is_rejected_with_its_id_and_not_applied() {
    let server = start(true).await;
    let (mut gm, _) = join(&server, "gm").await;
    let (mut alice, _) = join(&server, "alice").await;
    let burst = tt_server::net::RATE_BURST;
    // Far over the burst in one go (well inside one refill tick of 20/s is
    // not guaranteed on a slow machine, so send twice the burst plus slack).
    let total = burst * 2 + 20;
    for i in 0..total {
        gm.send_intent(&format!("i-{i}"), chat_kind(&format!("m{i}")))
            .await;
    }
    let (mut applied, mut limited) = (0u32, 0u32);
    while applied + limited < total {
        match gm.recv().await.kind {
            Some(server_message::Kind::Event(_)) => applied += 1,
            Some(server_message::Kind::IntentRejected(r)) => {
                assert_eq!(r.code, "rate_limited");
                assert!(r.client_intent_id.starts_with("i-"), "id echoed");
                limited += 1;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(limited >= 1, "something was refused");
    assert!(applied >= burst, "the burst itself got through");
    // Only the applied ones reached the other player and the log (seq).
    let mut seen = 0u32;
    while seen < applied {
        alice.recv_event().await;
        seen += 1;
    }
    // Another connection has its own bucket: alice is not limited by the GM.
    alice.send_intent("a-1", chat_kind("from alice")).await;
    let e = alice.recv_event().await;
    assert_eq!(e.seq, u64::from(applied) + 1);
}

#[tokio::test]
async fn a_media_request_counts_against_the_limit() {
    let server = start_with_media(true, Some(media_config())).await;
    let (mut alice, _) = join(&server, "alice").await;
    let total = tt_server::net::RATE_BURST + 30;
    for _ in 0..total {
        alice.request_media().await;
    }
    let mut limited = 0u32;
    for _ in 0..total {
        match alice.recv().await.kind {
            Some(server_message::Kind::MediaToken(_)) => {}
            Some(server_message::Kind::IntentRejected(r)) => {
                assert_eq!(r.code, "rate_limited");
                assert_eq!(r.client_intent_id, "");
                limited += 1;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(limited >= 1);
}

#[tokio::test]
async fn a_connection_that_keeps_flooding_is_closed() {
    let server = start(true).await;
    let (mut alice, _) = join(&server, "alice").await;
    // Well over burst + 200 refusals, as fast as the socket takes it.
    for i in 0..1000u32 {
        let bytes = intent_bytes(&format!("f-{i}"), chat_kind("x"));
        if alice.ws.send(Message::Binary(bytes.into())).await.is_err() {
            break; // the server already closed it
        }
    }
    // Ends with a close, not a hang; replies on the way are allowed.
    loop {
        let next = tokio::time::timeout(WAIT, alice.ws.next())
            .await
            .expect("closed in time");
        match next {
            Some(Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_))) => continue,
            _ => break,
        }
    }
    // Reconnecting works and has a fresh bucket.
    let (mut again, _) = join(&server, "alice").await;
    again.send_intent("ok", chat_kind("back")).await;
    again.recv_event().await;
}
