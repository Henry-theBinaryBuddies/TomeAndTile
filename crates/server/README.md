# tt-server (version 0)

The authoritative game server: permissions, server-side dice, an in-memory event log and per-viewer filtering. Not the mock: the mock (`tt-mock-server`) applies no rules.

Layout: a pure core (`campaign.rs`, `view.rs`, `auth.rs`, `ids.rs`, `rng.rs`) with time, randomness and ids passed in, and a thin socket layer (`net.rs`, `main.rs`).

## Run

```
TT_DEV_AUTH=1 cargo run -p tt-server      # local development; see Sign-in for invite links
```

The server reads only its environment. To keep settings (and the LiveKit secret) in a git-ignored `.env` instead, copy `.env.example` to `.env`, fill in what you need, and start with `tools/run-server.ps1` (PowerShell) or `bash tools/run-server.sh`. Both load `.env`, skip comments and empty values, print only the variable names, and pass extra arguments to `cargo run`.

| Variable | Meaning | Default |
|---|---|---|
| `TT_PORT` | listen port | 8788 (the mock uses 8787) |
| `TT_BIND` | bind address | 127.0.0.1 |
| `TT_SEED` | path to a `Snapshot` JSON file | embedded `contracts/fixtures/seeds/pregen-table.json`, the pregenerated table (a note is logged to stderr) |
| `TT_MEMBERS_FILE` | path to the invite members file (see Sign-in); not with `TT_DEV_AUTH` | unset |
| `TT_DEV_AUTH` | `1` enables dev sign-in; not with `TT_MEMBERS_FILE`. Refused at start-up with an https `TT_PUBLIC_URL` or a non-loopback `TT_BIND` unless `TT_DEV_AUTH_ALLOW_REMOTE=1` (see Start-up guards) | off: every Hello is refused, and a stderr line says so |
| `TT_DEV_AUTH_ALLOW_REMOTE` | `1` lets `TT_DEV_AUTH=1` start with an https `TT_PUBLIC_URL` or a non-loopback `TT_BIND`, with a loud warning. NOT SECURITY: anyone who can reach the server is the GM | off |
| `TT_PUBLIC_URL` | `http://` or `https://` base for asset links (see Asset upload); required when `TT_BIND` is not loopback | unset |
| `TT_ASSET_QUOTA_BYTES` | disk quota for uploads (see Asset upload) | 2 GiB |
| `TT_LIVEKIT_URL` | LiveKit server URL, `wss://...` or `ws://...` | unset |
| `TT_LIVEKIT_API_KEY` | LiveKit API key | unset |
| `TT_LIVEKIT_API_SECRET` | LiveKit API secret | unset |

### Start-up guards (#136)

The server refuses to start (message on stderr, exit code 1) when:

| Settings | Why | Way out |
|---|---|---|
| `TT_DEV_AUTH=1` and `TT_PUBLIC_URL` starts with `https://` | a tunnel or proxy may put dev sign-in (anyone is the GM) on the internet | use `TT_MEMBERS_FILE`; or also set `TT_DEV_AUTH_ALLOW_REMOTE=1` (loud warning) |
| `TT_DEV_AUTH=1` and `TT_BIND` is not loopback | same, on the network | same |
| `TT_BIND` is not loopback and `TT_PUBLIC_URL` is unset | asset links would be built from the request's `Host` header, which a client chooses | set `TT_PUBLIC_URL`, or bind to loopback |

Loopback means `localhost`, anything in `127.0.0.0/8`, or `::1`. `0.0.0.0`, `::`, LAN addresses and other host names are not loopback. The decision is `startup::check_startup` (a pure function, unit-tested). Resource limits and codes added by #136 are in the table below.

### Limits (#136)

| Limit | Value | Where | Over the limit |
|---|---|---|---|
| intents per connection | burst 40, 20 per second (`RATE_BURST`, `RATE_PER_SEC`) | `net.rs`, one bucket per socket, every message after Hello | `rate_limited`; over 200 in 10 s the socket is closed |
| pings per member | 3 per second (`PING_BURST` in `PING_WINDOW_MS`, #218) | `campaign.rs`, by user id, on top of the socket bucket | `ping_throttled` |
| event log | newest 5000 events (`MAX_LOG_EVENTS`) | `campaign.rs` | oldest dropped; undo of one is `unknown_event`; an old resume gets a Snapshot |
| creature data per campaign | 16 MiB encoded (`MAX_CREATURE_BYTES_TOTAL`) | `campaign.rs` | import refused: `campaign_full` (HTTP 409) |
| creatures per campaign | 500 | `campaign.rs` | `too_many_creatures` |
| concurrent `GET /assets` | 16 (`MAX_ASSET_SENDS`), 3 s wait | `upload.rs` | 503 `busy` |
| concurrent uploads | 4 | `assets.rs` | 503 `busy` |
| asset directory size | `TT_ASSET_QUOTA_BYTES`, 2 GiB | `assets.rs` | 507 `quota_exceeded` |

`GET /` returns a one-line banner, `GET /healthz` returns `ok`, `/ws` is the game socket (binary frames; first frame must be `Hello`).

## Sign-in (ADR 0017)

Three modes, chosen at start-up:

| Mode | How | Meaning |
|---|---|---|
| Invite | `TT_MEMBERS_FILE=<path>` | each member has a secret invite link; the mode for a reachable server |
| Dev | `TT_DEV_AUTH=1` | `dev:<user_id>` tokens; local development only (below) |
| Off | neither set | every Hello is refused; stderr says "sign-in is OFF" |

`TT_DEV_AUTH=1` together with `TT_MEMBERS_FILE` is refused at start-up. So is a members file that is not valid JSON of the right shape, names a `user_id` that is not a member of the seeded campaign, has a digest that is not 64 lowercase hex characters, or repeats a `user_id` or a digest. The message names the entry number, never a digest. The server does not start.

### Members file

`TT_MEMBERS_FILE` points to a JSON file kept outside the repository and readable only by the server's user:

```json
{ "members": [ { "user_id": "gm", "secret_sha256": "<64 lowercase hex characters>" } ] }
```

Roles and display names stay in the campaign's membership (the seed). The file only links a secret to a `user_id`. A member without an entry cannot sign in.

### How the check works

The secret is the `Hello.session_token` and the `Authorization: Bearer` value for `POST /campaigns/{id}/assets` and `/imports`. The server hashes it with SHA-256 and compares the digest with every stored digest in constant time (no early exit). A match is that member, with the role from the campaign; no match closes the socket (or answers 401), exactly as a bad dev token does. The socket close carries WebSocket close code 4401 with the reason `unauthorized` and nothing else, so the web app can tell a refused sign-in from a lost connection; a malformed or missing Hello, or a timeout, is a plain close. A player or spectator secret on an upload or import is 403. Media tokens are requested over the socket, so they use the same sign-in. Secrets and digests are never logged.

### Minting links

```
bash tools/mint-invites.sh --out /secure/place/members.json --base-url https://your-site     # POSIX
tools/mint-invites.ps1 --out C:\secure\members.json --base-url https://your-site              # PowerShell
```

(or `cargo run -p tt-server --bin mint-invites -- ...`). Options: `--out` (required), `--seed <Snapshot.json>` (the same file as `TT_SEED`; default is the embedded dev seed), `--base-url` (default `http://localhost:5173`), `--force`. It makes 32 random bytes per member (base64url, 43 characters), writes only `{user_id, secret_sha256}` to `--out`, and prints each member's link `<base-url>/#invite=<secret>` with their role and name once. Send each link privately; the secrets cannot be recovered. It refuses to overwrite `--out` unless `--force`. On Unix the file is created with mode 0600; on Windows it gets the folder's default permissions, so write it somewhere private.

Mint from the same seed the server uses, or a member's entry will not match the campaign and the server will refuse to start.

### Revoking and restarts

To revoke or rotate a member, remove or change their line (or re-mint everyone with `--force`) and restart the server. There is no persistence yet, so a restart also returns the campaign to its seed; uploaded assets stay on disk.

## DEV AUTH IS NOT SECURITY (development only)

There are no accounts yet (ADR 0008). For anything reachable from the internet use invite sign-in above ([ADR 0017](../../docs/adr/0017-invite-link-sign-in.md)). With `TT_DEV_AUTH=1` a `Hello.session_token` of `dev:<user_id>` signs in as that member of the seeded campaign, with that member's role. Anyone who can reach the socket can claim to be any member, including the GM. Never enable it on a reachable server. Any other token, an unknown member, or a `Hello.campaign_id` that differs from the campaign's (when both are set) closes the socket with code 4401, reason `unauthorized`. A missing or unknown token is never treated as a player.

## Behaviour

- Reconnect (#126): see "Reconnect and chat history" below.
- An intent copies the tokens and creatures (for undo and change detection) only when it could change them. Chat, dice rolls, `set_level_background`, pings, `set_walls` and `set_door` never do, so they skip the copy (#136, #218, #220); every other intent keeps it.
- Events are broadcast unfiltered inside the process; each connection filters for its own viewer (using current state, under a brief lock) before encoding. Rejections go only to the sender.
- Heartbeat (#209): a joined connection gets an empty `Heartbeat` every `HEARTBEAT_EVERY` = 2 s (`net.rs`), the first right after the Snapshot or the last replayed event, so a resume with nothing missed still gets a "caught up" signal. The timer starts only after that first reply (tokio interval, `MissedTickBehavior::Delay`); a failed send ends the connection. A socket that has not sent a valid Hello gets none. It carries nothing, so there is nothing to filter. The server does not watch for client silence; the client uses the heartbeat to notice a dead connection, and the steady traffic keeps the Cloudflare tunnel from closing a quiet socket.
- The event log is in memory only; nothing is persisted. It keeps the newest `MAX_LOG_EVENTS` = 5000 events (`campaign.rs`, #136): older ones are dropped, together with the undo groups whose first event was dropped, so `undo` of such an event answers `unknown_event`. A resume that needs a dropped event gets a Snapshot, and the chat history (the newest 200 chat-log events) works as before. Recent history is all undo needs.
- Visibility: only a GM's `GM_ONLY` roll is hidden; every other roll is forced `PUBLIC`.
- Dice come from `Config.rolls` (an optional boxed `RollSource`); `None` uses the operating system. Tests inject a scripted one.

## Reconnect and chat history (#126)

- Every `Snapshot` carries `server_instance`, a random id (16 bytes, hex) picked when the process starts. It changes on every restart, because the in-memory log and `seq` restart too.
- Every `Snapshot` also carries `history`: the newest 200 (`HISTORY_LIMIT` in `view.rs`) chat-log events this viewer may see, oldest first: `ChatPosted`, `DiceRolled`, `ResolutionUpdated`, and an `EventUndone` that undoes one of those (so an undone card shows as undone). Each goes through `event_for`, so a player's history has no `GM_ONLY` rolls or hidden-source results, and a monster's roll has blank dice (#133). Its events may have a `seq` at or below the Snapshot's; they are for the chat log only.
- Resume: a `Hello` with `last_seq` > 0 and `server_instance` equal to the current instance, with `last_seq` at most the campaign's `seq` and every event after `last_seq` still in the log (`Campaign::replay_since` checks the count, so a bounded log would fall back), gets NO Snapshot. It gets each logged event after `last_seq` that `event_for` lets this viewer have, in order, then live events. Anything else (fresh join, another instance, `last_seq` ahead of the server, a trimmed log) gets a normal Snapshot.
- No event is lost or repeated at the seam: `join` subscribes to the broadcast and collects the replay under the one state lock, and every broadcast happens under that lock, so each event is either in the replay or arrives afterwards. A live event at or below the replayed `seq` is dropped as a guard.
- Role, members and the other Snapshot fields that events do not carry do not change within one instance today, so a resume skips nothing it needs. If that changes (members joining live), such changes need an event or a resume must send a Snapshot.
- A restart empties the log: the clients reconnect with the old instance id, get a Snapshot with an empty history and the new instance, and keep nothing of the old chat.

## Using an ability (`UseAbilityIntent`)

A GM, or a player who controls the (visible) source token, sends `use_ability` with `source_token_id`, `ability_id`, `target_token_ids` and optionally `mode` and `slot_level`. The server finds the creatures behind the tokens, runs `tt_rules::resolve_ability_at` (attack, save, flat and apply-effect steps; damage, healing and conditions are applied by the engine) and appends, in this order, with consecutive `seq` and the intent's `client_intent_id`:

1. one `ResolutionUpdated` in state `DONE`;
2. one `TokenUpserted` for each target token whose HP, temporary HP, conditions or timers changed, in the order the engine returns them (the order outcomes first touched them; a source that hits or heals itself appears once);
3. a `TokenUpserted` for the SOURCE token, only if a resource was spent or a recharge ability was marked spent (see "Live state" below). The creature is never upserted by an ability use.

- **Levelled spells** (#210, [ADR 0020](../../docs/adr/0020-spell-target-limits-and-upcasting.md)). An ability with `spell_level` above 0 is cast at `slot_level`, or, when that is 0, at the N of its `resource_key` (`spell_slot_N` or `pact_slot_N`), or at `spell_level` if that key is not a slot. The source token needs a `spell_slot_<n>` or `pact_slot_<n>` of the cast level with `resource_amount` (at least 1) uses left, also at the spell's own level; that slot is spent instead of `resource_key`, from the family `resource_key` names when both kinds can pay. The target limit is `max_targets + extra_targets_per_slot_level x (cast level - spell_level)` for `CREATURES` and `UNSPECIFIED` abilities that are not a multiattack and have `max_targets` above 0. Otherwise the intent is refused, before any target lookup or roll, with `bad_slot_level` (`slot_level` on an ability with `spell_level` 0, a cast level below `spell_level` or above 9, or no such slot) or then `over_target_limit`. The GM is refused like a player. A levelled spell never gets `not_enough_resource` or `too_many_targets`; a levelled multiattack keeps `extra_targets_ignored`. Abilities with `spell_level` 0 (weapons, features, and slot spells whose data has no level yet) keep the warnings below.
- **Resources and recharge live on the token too** (#134, [ADR 0016](../../docs/adr/0016-per-token-state.md)). See "Live state: template and token" below.
- **Hit points live on the token** (`Token.hp_*`), never on the creature: three goblins share one stat block. `Creature.hp_*` is the stat block's value and no intent changes it. The token's `health_state` is recomputed with every change and goes to everyone who may see the token; the numbers only to the GM and the token's controllers.
- **Healing rolls** (#135). A flat step's `healing_dice` is rolled once (purpose `HEALING`, label `<Ability> healing`, `roller_creature_id` the source creature) and the whole `RollResult` goes into `TargetOutcome.healing_rolls` of every outcome of that step, never into `damage_rolls`. `TargetOutcome.healing` is what was restored (capped at the maximum); the roll's total is what was offered. A flat step with no healing dice has an empty `healing_rolls`. The result-card redaction below applies to `healing_rolls` as to `damage_rolls`.
- Death saves stay manual. Reaching 0 sets `HEALTH_STATE_DOWN` (and `dropped_to_zero` on the outcome) and nothing else: no death save, no instant death.
- Encounter: the encounter in state whose `scene_id` is the source token's scene, with its `round`, is passed to the engine (it decides condition timers). While the scene has no running encounter, timed conditions get a `duration_not_tracked` warning (start one with `start_encounter`, below).
- Ids and attribution: the server fills `Resolution.resolution_id` and every `RollResult.roll_id` from its id source, sets `roller_user_id` to the sender and `visibility` to `PUBLIC`. A damage roll (or, for a flat step, the healing roll) that the engine copies into every outcome of one save or flat step gets ONE `roll_id`, the same in every copy. Every other roll (attack rolls, saving throws, each target's attack damage) has its own.
- Scene grid: taken from the scene of the source token. Without a grid, range is not checked.
- Warnings never stop the action. The engine's warnings are in `Resolution.warnings` and also in `Event.warnings` of the `ResolutionUpdated` event (only that event). Codes: `out_of_range`, `too_many_targets` and `not_enough_resource` (never for a levelled spell, see above), `extra_targets_ignored`, `area_not_checked`, `no_hit_points`, `condition_immune`, `duration_not_tracked`, `too_many_conditions` (a target token already had 32 conditions, so an effect was not added; once per token), `ability_recharging` (see `common.proto`). A viewer who may not see the source creature's sheet (a player, for a monster) gets the resolution without `not_enough_resource`, because that warning names the creature's resource and how many uses are left.
- Area shapes (sphere, cone, line, cube) resolve: the listed tokens are the targets, no template is placed, and `area_not_checked` is given once.
- Refusals go to the sender only and append nothing. Order of checks: permission, `unknown_token`, `no_creature`, `unknown_ability`, `too_many_targets` (over 64 ids), `duplicate_target`, `bad_slot_level`, `over_target_limit`, `unknown_target`, then the engine (`no_targets`, `not_implemented`), then `rng_unavailable`. `not_implemented` is now only for plugin steps, mixed multi-attack abilities (several attack steps with a save or flat step) and ability data the engine cannot use (including dice that do not parse). Codes are in the table below.
- A player naming a source token that is missing, hidden or not theirs always gets `not_permitted`, so a player can never learn what abilities a GM creature has.
- Visibility: `ResolutionUpdated` goes to every viewer (spectators included, like public chat) when neither the source token nor any target token is hidden; otherwise to the GM only. `TokenUpserted` and `CreatureUpserted` keep their normal rules (below), so a player never receives a monster's `Creature` (AC, HP) or hit point numbers in a snapshot or an event. The log keeps every event unredacted.

## Encounters (#102)

Four intents run combat. Each validates first and changes state last (a refusal leaves state, `seq`, the log and the change records untouched; the entropy check comes before any change). Each is recorded as a `NotUndoable` group with the tokens and creatures it changed, so it blocks undo of earlier changes to them, and it cannot be undone itself (`not_undoable`).

| Intent | Who | Events | Notes |
|---|---|---|---|
| `start_encounter` | GM | one `DiceRolled` per combatant, then `EncounterUpdated` | duplicate token ids are listed once, in first-listed order. Per token one d20 plus the creature's `initiative_bonus` (0 with no creature), purpose `INITIATIVE`, label `<token name> initiative`, `roller_creature_id` set, `GM_ONLY` for a hidden token and `PUBLIC` otherwise. The encounter has a minted `encounter_id`, the scene id, round 1 and `turn_index` 0. Combatants are sorted by initiative (higher first), then `initiative_bonus` (higher first), then list order; `order` is the position after sorting (0 for the first to act). Nothing runs for the first turn (no recharge rolls) |
| `end_turn` | GM, or a player who controls the current combatant's visible token | `EncounterUpdated`, a `TokenUpserted` per token whose timers ended, then recharge `DiceRolled`s and one `TokenUpserted` of the token whose turn starts (only if something recharged) | `turn_index` moves on; past the last combatant it goes to 0 and `round` goes up by one |
| `set_initiative` | GM | `EncounterUpdated` | sets the combatant's `initiative` and `order`, then re-sorts: higher initiative first, then lower `order`, equal keys keep their places; then renumbers every combatant's `order` to its new list position 0..n-1 (#135), so the GM's raw `order` value is only a hint for the sort and is not kept. The turn stays with the combatant whose turn it was |
| `end_encounter` | GM | `EncounterEnded`, a `TokenUpserted` per token that had timers of the encounter | removes the encounter and its condition timers; the conditions stay. Later Snapshots have no encounter |

Timers on `end_turn`: one call of `tt_rules::conditions::expire_timers` with the token whose turn ended (and the round it ended in) and the token whose turn starts (and its round). End-of-turn timers of the first and start-of-turn timers of the second end, together with their conditions; timers of other encounters and of no encounter are never touched. `use_ability` passes the scene's running encounter and its round, so round-based effects get timers: Choking Ash on round 1 ends when the wisp's turn starts in round 2.

Recharge: when a combatant's turn starts, the server rolls a d6 for each id in THAT TOKEN's `recharge_spent_ability_ids` (an id that is no longer a recharge ability of its creature is skipped). A roll of at least `min_roll` removes the id from the token's list. Each roll is a `DiceRolled` (label `<ability name> recharge`, purpose `FREEFORM`, `roller_creature_id` set), `GM_ONLY` when the creature has no owner or the token is hidden and `PUBLIC` otherwise; one `TokenUpserted` of that token follows when anything recharged. Other tokens of the same creature are untouched, and so is the creature.

Order of refusals:

- `start_encounter`: `not_permitted`, `unknown_scene`, `no_combatants` (empty list), `unknown_token` (missing, or on another scene), `encounter_running` (the scene has one; one encounter per scene), `rng_unavailable`.
- `end_turn`: `unknown_encounter` for the GM. A player naming a missing encounter, or one they may not see (every combatant hidden), or not controlling the current token (which includes every hidden combatant's turn), gets `not_permitted` with the same message, so a player cannot probe for a hidden fight or a hidden turn. Then `rng_unavailable`.
- `set_initiative`: `not_permitted`, `unknown_encounter`, `unknown_combatant`.
- `end_encounter`: `not_permitted`, `unknown_encounter`.

Visibility (#207, ADR 0019): a non-GM gets their own copy of the encounter in `EncounterUpdated` and the Snapshot, without the hidden combatants (see the filtering section); an update that leaves their copy unchanged is not sent to them, and they get nothing while every combatant is hidden. `EncounterEnded` reaches a non-GM who had a copy (the campaign remembers that when the encounter ends), and initiative and recharge rolls follow the `DiceRolled` filter. A hidden combatant's initiative roll is `GM_ONLY`, every other one `PUBLIC`. Action economy flags stay false; combatants cannot be added or removed in a running encounter.

Moves during an encounter (#208, [ADR 0018](../../docs/adr/0018-moves-only-on-your-turn.md)): a player's `move_token` of a token that an encounter lists as a combatant is refused with `not_your_turn` unless that combatant is the current one in the player's copy of the encounter (`turn_token_for` in `view.rs`, the one answer to "whose turn is it, as this viewer sees it"). A player with several combatants moves only the current one; a token with two controllers moves for either of them on its turn. While a hidden combatant has the turn no one is current in the players' copy, so no player combatant moves, with the same code and message as any other turn that is not theirs (the message names no token). Tokens no encounter lists (not ticked, or created after the start) move freely, and the GM is never checked. The rule looks for the encounter that lists the token, not the active scene's; at most one can (combatants are on the encounter's scene, one encounter per scene, a move never changes scene). Levels play no part. Order of refusals for a move: `not_permitted` (a player naming an uncontrolled, hidden or missing token) or `unknown_token` (the GM naming a missing one), `not_your_turn`, `empty_path`, `path_too_long`, `bad_coordinate`, `unknown_level`, `blocked_by_wall` (see "Walls" below). The refusal goes to the sender only and changes nothing. Only movement is gated: abilities, End turn and hit points stay track-and-warn. Encounters loaded from a seed are not validated; one whose `turn_index` points at nobody refuses every player combatant in it.

## Live state: template and token

The `Creature` is the template; the `Token` is the live creature at the table ([ADR 0016](../../docs/adr/0016-per-token-state.md)). Three goblins placed from one sheet each have their own pools and their own recharge.

- `Creature.resources[].max` and each `Ability.recharge` define the pools; `Creature.resources[].current` is only the initial value a token starts with, and `Ability.recharge_spent` is only a template flag. Neither changes in play. Only a re-import of the sheet changes the creature.
- `Token.resources` (key, label, `current`, `max`, in the creature's order) and `Token.recharge_spent_ability_ids` are the live state. The server fills them (`fill_live_state` in `campaign.rs`) on `create_token`, when a campaign is loaded from a seed or snapshot (every token with a creature), and on a re-import (every token linked to the sheet).
- Reconcile rule (`fill_live_state`): for each creature resource key a token keeps its `current`, clamped to `0..=max`, or starts at the creature's `current` if it lacks the key; keys the creature lost are dropped; the order is the creature's. Spent ids stay only while the ability still has a `recharge` rule.
- `use_ability`: the rules engine is given a clone of the creature with the SOURCE TOKEN's pools and spent flags written in, and what it returns for the source is written back to that token (`TokenUpserted`). The stored creature is not touched. Warnings `not_enough_resource` and `ability_recharging` therefore describe the source token.
- `end_turn` rolls recharge for the token whose turn starts, from its own list.
- Undo works on tokens: the group records the source token's earlier value, and the dependency rule compares token ids, so two tokens of one creature do not block each other.
- Visibility follows hit points: the GM and controllers get the two fields, everyone else gets them empty.

## Hit points, conditions and tokens

All four intents validate first and change state last: a refusal leaves state, `seq`, the log and the change records untouched. Each is answered with the events below (consecutive `seq`, the intent's `client_intent_id`).

| Intent | Who | Events | Notes |
|---|---|---|---|
| `set_hit_points` | the GM, or a controller of a visible token | one `TokenUpserted` | sets `hp_current` and `hp_temp` (both always sent; `hp_temp` 0 clears it), recomputes `health_state`. `hp_max` cannot be changed. The token is the only thing that changes: `Creature.hp_*` stays |
| `set_conditions` | GM | one `TokenUpserted` | `add` and `remove` condition ids. Adding a present id or removing an absent one changes nothing but still answers. Removing a condition removes its timer. Added ids have no timer |
| `create_token` | GM | `TokenUpserted`, then `CreatureUpserted` when `controller_user_ids` is not empty and there is a creature | the server mints `token_id`; HP is copied from the creature (a creature with `hp_max` 0 and a prop get none) and `health_state` computed; `resources` are filled from the creature's pools (`current` from the sheet) and `recharge_spent_ability_ids` starts empty; conditions start empty; empty `name` is the creature's name or "Token"; unspecified size is the creature's or Medium; empty `level_id` is the scene's first level. `position` is required (unset is `bad_coordinate`) |
| `remove_token` | GM | one `TokenRemoved` | the creature stays. Refused with `in_encounter` while the token is a combatant of an encounter in state |

Warning: `condition_immune` on `set_conditions` (an id in `add` is in the creature's `condition_immunities`; it is added anyway). It is given for each distinct such id in `add`, whether or not the token already had it. It rides on the one event.

On load (`Campaign::from_snapshot`) `health_state` is recomputed for every token with an `hp_max` (a missing `hp_current` counts as full); a stored value is never trusted.

Limits: 500 tokens per campaign, token name 120 characters, 32 conditions per token (`tt_rules::conditions::MAX_CONDITIONS`, shared by `set_conditions`, import and the engine's `apply_condition`), `set_conditions` lists at most 64 ids in `add` plus `remove`, 64 target ids per `use_ability` (`MAX_TARGETS`), `hp_temp` up to 999, coordinates within `MAX_COORDINATE`.

### Change records and undo (#101)

`Campaign.groups` has one `AppliedGroup` per applied intent, in `seq` order, next to `Campaign.log`: `first_seq`, `last_seq`, `actor_user_id`, `client_intent_id`, `changed_token_ids`, `changed_creature_ids`, a `kind` (`Move`, `Edit`, `NotUndoable`, `Undo`) and `undone`. The id lists are not written by the handlers: `apply` compares `tokens` and `creatures` before and after the handler and lists every id that is new, different or gone. So they are exact for every intent (a miss, or "no change" set, has empty lists) and cannot drift from what the handlers do.

For an undoable group (`Move` or `Edit`) the group also keeps `before_tokens` and `before_creatures`: the whole stored token or creature, as it was before the intent, for each changed id that existed then (a removed token is kept whole). A token the group created has no entry. Nothing is trimmed; the log and these states live in memory only, so undo does not survive a restart.

`UndoIntent` (GM only) names a group by its first event (for an ability use the `ResolutionUpdated`, not its `TokenUpserted`). What can be undone: an ability use, set hit points, set conditions, a move, a token create and a token remove. Not undoable: chat, dice rolls, set controllers, set level background, the encounter intents and an undo itself (no redo). Checks, in this order, each refusal going to the sender only and appending nothing: `not_permitted` (not the GM), `unknown_event` (no group holds that `seq`, including events before the seed), `not_first_event`, `not_undoable`, `already_undone`, `undo_blocked`, `in_encounter` (the group created a token that is now a combatant of an encounter in state; end the encounter first, as for `remove_token`). When undo puts a token back (a removed token, or an earlier state), condition timers whose `encounter_id` is not a current encounter are dropped and the conditions stay, as when `end_encounter` runs.

Dependency rule: a group cannot be undone while a later group that has not been undone changed any of the same tokens or creatures. `undo_blocked` names that later group's first `seq`; undo it first. Undo groups never block: each one restored exactly the state of the group it reversed, so with that group marked undone the pair changes nothing for earlier groups (this is what lets "attack twice, undo the second, then the first" work). An undo group is still recorded with the tokens and creatures it changed, and is `Undo` kind, so it cannot be undone.

On success one group is appended with the undo intent's `client_intent_id`: for each token the group changed, in the group's id order, a `TokenUpserted` with its earlier state, or `TokenRemoved` for a token the group created, or `TokenUpserted` (plus `CreatureUpserted` when the token has controllers) for a token the group removed, or `TokenMoved` with a path of one point and the earlier level for a move; then a `CreatureUpserted` with the earlier sheet of each changed creature; then one `EventUndone` per event of the undone group in `seq` order. The state is restored before the events are appended. A put-back token goes to the end of `Campaign.tokens`, and its `removed_token_hidden` entry is deleted (a token removed by undoing a create gets one).

## Video and voice (join tokens, ADR 0007)

A joined client sends `MediaTokenRequest`; the server replies to that client only with `MediaToken` (`sfu_url`, `token`, `room`, `expires_at_ms`, `can_publish`). The reply uses no `seq`, is not broadcast and is not in the event log. The server relays no media and no signalling; the browser talks to LiveKit directly. `MediaTokenRequest` as the first frame closes the socket like any non-Hello first frame.

- Token: a LiveKit access token (JWT, HS256) with `iss` = API key, `sub` = user id, `name` = display name (omitted if empty), `nbf` = now, `exp` = now + 600 s (10 minutes), and a `video` grant `{room, roomJoin: true, canSubscribe: true, canPublish, canPublishData}`. Ask again to rejoin after expiry; `expires_at_ms` says when.
- Room: `tt-<campaign_id>`, one per campaign. A campaign with an empty id has no room, so media is treated as not configured. The embedded dev seed's campaign id is `campaign-mock` (taken from its scene).
- GM and Player: publish and publish data. Spectator: subscribe only (`can_publish` false). Any other role: no token.
- Refusal convention: the request carries no id, so the refusal is an `IntentRejected` with an empty `client_intent_id`, sent to the requester only. Codes: `media_not_configured` (the three variables are unset, or the campaign has no id) and `not_permitted` (the role gets no token; not reachable today, since only GM, Player and Spectator can join).
- Configuration: set all three `TT_LIVEKIT_*` variables to turn media on, none to leave it off. Some but not all, an empty key or secret, or a URL that does not start with `wss://` or `ws://` stops the server at start-up with a message naming the variable(s) but never a value. Start-up prints only whether media is on and the URL.
- Secrets: the key and secret belong in the server's local environment only, never in the repo, a seed file, a log or chat. The secret and minted tokens are never logged; `MediaConfig`'s `Debug` hides the secret.
- NOT verified: tokens have never been used against a real LiveKit server (Cloud or self-hosted). Claim names follow LiveKit's "Access tokens & grants" reference (https://docs.livekit.io/frontends/reference/tokens-grants.md), which does not list the `name` claim; `name` is sent on the strength of LiveKit's server SDKs and is unconfirmed. The signature is checked in tests only with the same HMAC code that makes it.

## Asset upload (ADR 0014)

A GM uploads a map image over HTTP, then sends `set_level_background` with the returned `asset_id`; every viewer's level gets it through a `SceneUpserted` event.

| Variable | Meaning | Default |
|---|---|---|
| `TT_ASSET_DIR` | directory for uploaded files (created if missing; start-up fails if it cannot be created or is not a directory) | unset: uploads OFF |
| `TT_PUBLIC_URL` | `http://` or `https://` base for the `url` in the returned `AssetRef`, trailing `/` trimmed; anything else is a start-up error | unset: the request's `Host` header |
| `TT_ASSET_QUOTA_BYTES` | most bytes the files in `TT_ASSET_DIR` may add up to, counted at start-up and on every new upload (#136); must be a whole number | 2147483648 (2 GiB) |

Routes (both answer any origin with `Access-Control-Allow-Origin: *`, `OPTIONS` with 204, other methods with JSON 405 `method_not_allowed`):

- `POST /campaigns/{campaign_id}/assets`, body = the raw file, `Authorization: Bearer <token>` (the same token as `Hello`, checked by `auth::authenticate` before the body is read). GM only. 200 with a protobuf `AssetRef` (`Content-Type: application/x-protobuf`). The same file twice returns the same `AssetRef`; the file is stored once as `<sha256>.<png|jpg|webp>`, written to a temp file and renamed.
- `GET /assets/<64 hex>.<png|jpg|webp>`: no auth, `Cache-Control: public, max-age=31536000, immutable`. Every `/assets` response, errors included, also carries `Content-Security-Policy: sandbox; default-src 'none'`, `Content-Disposition: inline` and `X-Content-Type-Options: nosniff` (#136), and the type is fixed by the extension. The whole file is read into memory (no streaming), so at most 16 (`MAX_ASSET_SENDS`) are read and sent at once; the slot is held until the last byte is written, and a request waits up to 3 s (`ASSET_SEND_WAIT`) for one, then gets 503 `busy`.

Every error is JSON `{"code","message"}`:

| Status | Code | When |
|---|---|---|
| 503 | `uploads_off` | `TT_ASSET_DIR` not set |
| 503 | `busy` | four uploads already in progress; or, for `GET /assets`, 16 files already being sent and none freed within 3 s (#136) |
| 507 | `quota_exceeded` | the upload would take the asset directory over `TT_ASSET_QUOTA_BYTES` (#136); a file that is already stored is still answered |
| 401 | `unauthorized` | no or malformed `Authorization`, dev auth off, bad token, unknown member |
| 403 | `not_permitted` | signed in but not the GM |
| 404 | `unknown_campaign` | the path campaign is not this server's campaign |
| 413 | `file_too_large` | body over 20 MiB (`tt_asset_pipeline::MAX_FILE_BYTES`) |
| 400 | `bad_body` | the body could not be read |
| 408 | `upload_timeout` | the body took longer than 120 s to arrive (frees the upload slot) |
| 400 | pipeline code | `empty_file`, `disallowed_format`, `unknown_format`, `truncated_header`, `invalid_dimensions`, `too_many_pixels` (`tt_asset_pipeline::AssetError::code`) |
| 500 | `storage_error` | the disk write failed (details on stderr, never a token) |
| 404 | `unknown_asset` | `GET` of anything that is not a stored `<id>.<ext>` |

At start-up the directory is scanned once: each file named `<64 hex>.<png|jpg|webp>` whose bytes pass the pipeline, whose hash equals its name and whose extension matches its format is registered (up to 1000 files; others are skipped with a note on stderr), so uploads stay usable after a restart. Without `TT_PUBLIC_URL` their link is only a guess from the listener address (a wildcard bind such as `0.0.0.0` becomes `127.0.0.1`); uploading the same file again replaces it with the `Host`-based link. Set `TT_PUBLIC_URL` when clients are not on this machine. An intent can only name an `asset_id` this server registered.

A seed can show images too: give a level `background`, a token `image` or a creature `portrait` just its `asset_id` (leave `url` empty) and put the file, named `<asset_id>.<ext>`, in `TT_ASSET_DIR`. After the scan each such reference gets the stored file's record (url, size, media type). A reference that already has a `url` is kept, and one whose file is missing is logged at start-up and left without a link.

With `TT_DEV_AUTH=1` anyone who can reach the server can claim to be the GM and upload: NOT SECURITY. On a reachable server use invite sign-in (`TT_MEMBERS_FILE`); the secret is then the Bearer value, and only the GM's works.

## Creature import (ADR 0015, #103)

A GM sends a creature file over HTTP; the server validates it, stores the sheet and appends one `CreatureUpserted` to the event log. Putting it on the map is a separate `CreateTokenIntent`. Shaped like asset upload: same auth, CORS, `OPTIONS` (204), JSON 405 `method_not_allowed` and 120 s body read timeout. Nothing is written to disk, so it works whether or not `TT_ASSET_DIR` is set.

`POST /campaigns/{campaign_id}/imports`, body = the raw file, `Authorization: Bearer <token>` (checked before the body is read). GM only. 200 with `Content-Type: application/x-protobuf` and an encoded `ImportResult` (`creature` as stored, `replaced`, `notes`).

**Native format:** one `Creature` as Protobuf JSON, exactly what Adventurer's Anvil exports (`contracts/fixtures/anvil/*.json`). It is parsed strictly: an unknown field is an error. `notes` are empty for native files.

**Creature Cauldron format:** a JSON object with a top-level `"app"` key is a Creature Cauldron monster export. The server runs `tt_cauldron_import::import_monster` (`integrations/cauldron-import`, a pure library, ADR 0015) on the bytes, checks the creature's `provenance.source` is `creature-cauldron`, then takes the same path as a native file (validation, ids, re-import by `provenance.source` + `external_id`, the event). A Cauldron file is at most 256 KiB (the importer's `MAX_FILE_BYTES`). Each thing the importer could not map becomes a note, `Warning{code: "import_note", message: "<field>: <reason>"}`, in `ImportResult.notes` and on the `CreatureUpserted` event's `warnings` (at most 50, each cut to 300 characters; the last may be "... and N more"). Abilities (actions) arrive once #106 lands; until then an imported monster has its stat block only.

Limits: body at most 1 MiB for native files (`MAX_IMPORT_BYTES`; 256 KiB for a Cauldron file), by `Content-Length` and while reading), four imports at once (own gate, separate from uploads), 500 creatures per campaign.

Checks before anything changes (400 `bad_creature` with a short message naming the field; the list is `validate_import` in `campaign.rs`, limits are named constants there): name not empty and at most 120 characters; at most 200 abilities, 50 resources, 32 `conditions` and 32 `condition_immunities`; `hp_max` at least 0, `hp_current` within `0..=hp_max`, `hp_temp` within `0..=999`; `armor_class` 0 to 50; `proficiency_bonus` 0 to 10; `passive_perception` 0 to 100; when `scores` is present each score 1 to 30; the five speeds and each targeting distance finite and within `0..=100000` feet; `provenance.source` not empty (for example `adventurers-anvil`); `conditions`, `condition_immunities` and every apply-effect `effect_id` are condition ids (`[a-z0-9_]{1,40}`); resource keys non-empty and unique with `0 <= current <= max`; `ability_id`s non-empty and unique; `recharge.min_roll` 2 to 6; at most 16 steps per ability and 16 damage parts per step; every damage and healing dice string parses with `tt_rules::dice::Expr::parse`, and an attack step's dice also double for a critical hit (`Expr::doubled_dice`, so `100d100` is refused); `portrait`, if set, is a server asset: empty, or a `url` that starts with `http://`, `https://` or `/` and ends with `/assets/<64 lowercase hex>.<png|jpg|webp>` with `asset_id` empty or equal to that hex (ADR 0014; the origin is not compared, `javascript:` and `data:` never pass). Bad JSON is also `bad_creature`.

**Ids and owner:** any incoming `creature_id` is ignored; the server mints one (or keeps the replaced sheet's id). A new creature has `owner_user_id` cleared; ownership is given later with `SetControllersIntent` on a token, so it is visible to the GM only until a player controls a token of it. A re-import keeps the replaced sheet's existing `owner_user_id`.

**Re-import:** a sheet with the same non-empty `provenance.source` AND non-empty `provenance.external_id` as a stored creature replaces it in place and keeps its `creature_id` (`replaced` true). Tokens already linked keep their own hit points and are reconciled (live state, below): the import appends the `CreatureUpserted`, then one `TokenUpserted` for each linked token whose live state changed, in the same (not undoable) group. Anything else is a new creature.

The event has `actor_user_id` = the GM, an empty `client_intent_id`, the active scene id, and the notes in `warnings`. It is broadcast like any other event and filtered per viewer, so players receive nothing for a creature nobody owns. An import is recorded as a not-undoable group (it cannot be undone, and an earlier undoable change to the same sheet cannot be undone past it).

| Status | Code | When |
|---|---|---|
| 401 | `unauthorized` | no or malformed `Authorization`, dev auth off, bad token, unknown member |
| 403 | `not_permitted` | signed in but not the GM |
| 404 | `unknown_campaign` | the path campaign is not this server's campaign |
| 413 | `file_too_large` | body over 1 MiB, or a Cauldron file over 256 KiB |
| 400 | `bad_body` | the body could not be read |
| 408 | `upload_timeout` | the body took longer than 120 s to arrive |
| 503 | `busy` | four imports already in progress |
| 400 | `bad_creature` | not JSON, not a `Creature`, or failed a check above |
| 400 | `wrong_app` | `app` is present but is not Creature Cauldron |
| 415 | `format_not_supported_yet` | a Cauldron `kind` or `format_version` the importer does not support |
| 400 | `bad_cauldron_file` | any other importer refusal: bad UTF-8 or JSON, a missing or wrongly typed field, over a nesting, list or string limit, a value out of range, a bad name (message = the importer's text, at most 300 characters) |
| 500 | `importer_error` | the importer returned a creature whose source is not `creature-cauldron` (a bug) |
| 409 | `too_many_creatures` | 500 creatures exist and this is not a re-import |
| 409 | `campaign_full` | the campaign's creatures would take more than 16 MiB in all (`MAX_CREATURE_BYTES_TOTAL`, encoded protobuf length; a re-import counts only its new size) (#136) |

With `TT_DEV_AUTH=1` anyone who can reach the server can claim to be the GM and import: NOT SECURITY. On a reachable server use invite sign-in (`TT_MEMBERS_FILE`); the secret is then the Bearer value, and only the GM's works.

## Pings (#218)

`PingIntent` marks a spot on a level for everyone. Any GM or player may ping; a spectator or non-member gets `not_permitted`. The answer is one `Pinged` event (level id and position as sent), logged with a `seq` like any other event so the web state does not drop it, with `scene_id` the scene that has the level and `actor_user_id` the sender. Every viewer of the campaign gets it, spectators included (`event_for`), and a resume replays it from the log (the renderer skips replayed effects). It is not in `Snapshot.history`, changes no state, skips the before-state copy and cannot be undone (`not_undoable`).

Refusals, in order: `not_permitted`, `unknown_level` (no scene has a level with that id), `bad_coordinate` (no position, or not finite and within 1,000,000 units), `ping_throttled`. The throttle (`PING_BURST` = 3 pings in `PING_WINDOW_MS` = 1000 ms per member, `Campaign.recent_pings`) counts only accepted pings, by the server clock passed to `apply`; a clock that steps back counts the later stamps as recent. It sits under the per-socket bucket (`rate_limited`), which still bounds everything else.

## Walls (#220 Part A, ADR 0021)

A scene's `walls` block a player's token moves; the GM is never checked. The rule is `tt_rules::walls`, pinned by the shared vectors in `contracts/fixtures/walls/crossings.txt` (the mock and the renderer have their own copies, read against the same file).

- Which walls block: `WALL`, `WINDOW`, `TERRAIN`, `UNSPECIFIED` and any unknown kind always; `DOOR` while `open` is false. A wall with a missing endpoint or a coordinate that is not finite or beyond 1,000,000 units blocks nothing (only an unvalidated seed can hold one).
- Which walls apply: those of the token's scene on the token's level and, when the move's `level_id` names another level, on that level too. An empty `level_id` (wall or token) means the scene's first level.
- The path is the polyline from the token's position (`path[0]` if it has none) through every point of `path`. Coordinates become whole 1/256 units (halves away from zero) and every test is exact `i64` geometry, with no tolerance. Touching is crossing: a leg that crosses a wall, ends on it, grazes an end or runs along it is refused, so nobody stops on a wall and a diagonal past a wall end is refused. The opening leg (leading points equal to the start are skipped, so a chained keyboard step `[from, dest]` behaves like `[dest]`) may share its start with a wall: a token on a wall steps off it to either side, but not along it unless it stands on the wall's end and moves away from the wall. Token size plays no part.
- `blocked_by_wall` is a refusal, last in the move order (after `unknown_level`, so `not_your_turn` keeps its priority), sent to the sender only; nothing changes. Its message names the first blocking wall's id and the leg (the index of its end point in `path`).
- The server never searches for a route: a client that wants to go around a corner sends the waypoints, `TokenMoved.path` echoes them and `distance_feet` sums every leg.
- `set_walls` (GM only) replaces every wall of a scene: an empty `wall_id` is minted, a non-empty one must name a wall the scene has and is kept, walls left out are removed. Refusals, each checked over the whole list before the next: `not_permitted`, `unknown_scene`, `too_many_walls` (more than `MAX_WALLS` = 500), `unknown_wall`, `bad_coordinate`, `bad_wall`, `unknown_level`; messages name `walls[i]`. `set_door` (GM only) opens or closes one door: `not_permitted`, `unknown_scene`, `unknown_wall`, `not_a_door`; setting the state it has is accepted. Both answer with one `SceneUpserted` carrying the whole scene, skip the before-state copy and cannot be undone (`not_undoable`). Undoing a move puts the token back with no wall check, and walls never move tokens.
- Walls are public: every viewer gets all of them in the Snapshot and `SceneUpserted`, unfiltered. A seed's walls are neither capped nor validated at load.

## Rejection codes (`IntentRejected.code`)

| Code | When |
|---|---|
| `rate_limited` | any message after Hello (an intent or a `MediaTokenRequest`) over the connection's rate limit (#136): a token bucket of `RATE_BURST` = 40 that refills at `RATE_PER_SEC` = 20 per second, one bucket per socket. The message is not applied and uses no `seq`; `client_intent_id` is echoed (empty for a media request). A connection with more than 200 such refusals in 10 seconds (`RATE_FLOOD_REJECTIONS`, `RATE_FLOOD_WINDOW`) is closed |
| `not_permitted` | spectator or non-member sending anything; (for `MediaTokenRequest`, see above); player moving a token (or using an ability of a source token, or setting its hit points) they do not control, that is hidden, or that does not exist; non-GM `set_controllers`, `set_level_background`, `set_walls`, `set_door`, `set_conditions`, `create_token`, `remove_token`, `undo`, `start_encounter`, `set_initiative` or `end_encounter`; `end_turn` by a player who does not control the current combatant's visible token or who cannot see the encounter |
| `not_your_turn` | player moving a token that a running encounter lists as a combatant when it is not that combatant's turn in the player's copy of the encounter, including every hidden combatant's turn (#208, ADR 0018); checked after `not_permitted` and before the path checks. Never sent to the GM |
| `blocked_by_wall` | player's move whose path touches a wall that blocks movement (#220, ADR 0021; see "Walls"); checked last, after `unknown_level`. Never sent to the GM |
| `malformed_intent` | the intent has no kind |
| `not_implemented` | `use_ability`: a plugin step, several attack steps together with a save or flat step, or ability data the engine cannot use (including dice that do not parse) |
| `unknown_token` | GM names a token that does not exist (move, set_controllers, set_hit_points, set_conditions, remove_token, the source of use_ability), or `start_encounter` lists one that is missing or on another scene |
| `no_hit_points` | `set_hit_points`: the token has no `hp_max` |
| `bad_hit_points` | `set_hit_points`: `hp_current` below 0 or above `hp_max`, or `hp_temp` below 0 or above 999 |
| `bad_condition_id` | `set_conditions`: an id in `add` or `remove` is not `[a-z0-9_]{1,40}` |
| `conflicting_conditions` | `set_conditions`: the same id in `add` and `remove` |
| `too_many_conditions` | `set_conditions`: `add` plus `remove` list more than 64 ids (checked before anything else about the lists), or more than 32 conditions on the token afterwards. Also a warning of `use_ability` (see above) |
| `unknown_creature` | `create_token` names a creature that does not exist |
| `name_too_long` | `create_token`: name over 120 characters |
| `too_many_tokens` | `create_token`: the campaign already has 500 tokens |
| `in_encounter` | `remove_token`: the token is a combatant of an encounter in state. `undo`: the group created a token that is now such a combatant |
| `no_creature` | `use_ability`: the source token has no creature |
| `unknown_ability` | `use_ability`: the ability id is not on the source creature |
| `no_targets` | `use_ability`: a creature-targeting ability with no targets |
| `too_many_targets` | `use_ability`: more than 64 target ids (a rejection; the warning of the same name is for more targets than `max_targets`) |
| `duplicate_target` | `use_ability`: a target id listed more times than the ability has attack steps (once for any ability with at most one attack step) |
| `bad_slot_level` | `use_ability` (ADR 0020): `slot_level` set on an ability whose `spell_level` is 0, or a cast level below `spell_level` or above 9, or the source token has no `spell_slot_<n>` or `pact_slot_<n>` of the cast level with uses left (a levelled spell needs one also at its own level). The GM too |
| `over_target_limit` | `use_ability` (ADR 0020): a levelled spell that is not a multiattack lists more targets than `max_targets + extra_targets_per_slot_level x (cast level - spell_level)` (`CREATURES` and `UNSPECIFIED` shapes, `max_targets` above 0). The GM too |
| `unknown_target` | `use_ability`: a target token that does not exist, is hidden from a player sender, or has no creature |
| `unknown_event` | `undo`: no event with that `seq` in the log (the log keeps the newest 5000 events, so an old group is unknown too) |
| `not_first_event` | `undo`: the event belongs to a group but is not its first |
| `not_undoable` | `undo`: the group is a chat, roll, set controllers, set level background, set walls, set door, ping, encounter intent or undo |
| `already_undone` | `undo`: the group was already undone |
| `undo_blocked` | `undo`: a later group not undone changed one of the same tokens or creatures; the message names its first `seq` |
| `campaign_full` | creature import: the creatures would total over 16 MiB (`MAX_CREATURE_BYTES_TOTAL`); HTTP 409 (#136) |
| `empty_path` | move with no waypoints |
| `path_too_long` | more than 256 waypoints |
| `bad_coordinate` | NaN, infinite, or beyond 1,000,000 units (also `create_token` or `ping` with no position, and a wall endpoint in `set_walls`) |
| `unknown_level` | `level_id` not a level of the token's scene (move) or of the named scene (set_level_background, create_token, a wall's non-empty `level_id` in set_walls), or of any scene (ping) |
| `ping_throttled` | `ping`: the sender already had 3 accepted pings in the last second (#218) |
| `empty_chat` | blank after trimming |
| `chat_too_long` | over 2000 characters |
| `label_too_long` | roll label over 120 characters |
| `dice_empty`, `dice_syntax`, `dice_bad_sides`, `dice_bad_count`, `dice_too_many_dice`, `dice_too_many_terms`, `dice_bad_keep`, `dice_number_too_large`, `dice_too_long` | bad notation (`tt_rules::dice::ParseError::code`) |
| `rng_unavailable` | the OS gave no entropy; nothing changed, nothing was rolled |
| `unknown_user` | `set_controllers` or `create_token` names a non-member |
| `invalid_controller` | `set_controllers` or `create_token` names a spectator |
| `unknown_scene` | `set_level_background`, `create_token`, `start_encounter`, `set_walls` or `set_door` names a scene that does not exist |
| `no_combatants` | `start_encounter` with no token ids |
| `encounter_running` | `start_encounter`: the scene already has a running encounter |
| `unknown_encounter` | `end_turn` (GM), `set_initiative` or `end_encounter` names an encounter that does not exist |
| `unknown_combatant` | `set_initiative`: the token is not in the encounter |
| `unknown_asset` | `set_level_background` names an `asset_id` this server never issued (empty clears) |
| `too_many_walls` | `set_walls`: more than 500 walls |
| `unknown_wall` | `set_walls`: a non-empty `wall_id` that is not a wall of the scene, or the same id twice. `set_door`: no wall with that id in the scene |
| `bad_wall` | `set_walls`: a missing endpoint, both ends on the same 1/256 unit point, kind `UNSPECIFIED` or unknown, or `open` on a kind that is not a door |
| `not_a_door` | `set_door`: the wall is not a `DOOR` |

## Filtering rules and judgement calls

See ADR 0006 and `view.rs`. Where the contract is silent the more restrictive behaviour was chosen:

- Hidden tokens go to the GM only (snapshot and events), and players cannot move them. Controlling a hidden token reveals neither it nor its creature sheet.
- `hp_current`, `hp_max`, `hp_temp`, and the live `resources` and `recharge_spent_ability_ids` (#134), go to the GM and listed controllers only, in snapshots and in every `TokenUpserted` (after damage, set HP and create too). `health_state`, `conditions` and `condition_timers` go to everyone who may see the token. The contract has no reveal mechanism, so none is implemented. Spectators never get hp, even if listed as controller. Hidden tokens go to the GM only.
- Full creature sheets go to the GM, to the owner, and to controllers of a visible linked token. Not to spectators.
- `set_controllers` also emits a `CreatureUpserted` for the token's creature, so a newly added controller receives the sheet. The filter decides who actually gets it. A controller who is removed keeps what they were already sent.
- Unspecified roll visibility is treated as not public (GM only) when filtering.
- `TokenRemoved`: the token is gone when the event is filtered, so `remove_token` records whether it was hidden (`Campaign.removed_token_hidden`). A removal of a visible token goes to everyone (spectators included); of a hidden one, or of an id never removed through an intent, to the GM only.
- `EventUndone` goes to a viewer exactly when that viewer may receive the undone original event (found in the log by `undone_seq`), filtered with the current state; one whose original is not in the log goes to the GM only. A `TokenRemoved` whose token undo has put back is judged by the restored token (its hidden flag), since the kept flag is deleted. Events with no kind go to the GM only.
- Encounters (#207, ADR 0019): a non-GM gets a copy (`encounter_for_players` in `view.rs`, the same for every player and spectator) that lists only the combatants whose token exists and is not hidden, in the same order, with `order` renumbered 0..m-1. Its `turn_index` points at the current combatant in the copy, or equals m while a hidden combatant has the turn (no listed combatant is current). A non-GM gets no encounter when every combatant is hidden. `EncounterUpdated` carries that copy; one that leaves the copy unchanged (the turn passing from one hidden combatant to another, `set_initiative` on a hidden one) is not sent to non-GMs. That is decided when the event is applied and kept by seq (`Campaign.withheld_from_players`, pruned with the log), so a resume and `history` withhold the same updates as live. `EncounterEnded`: `end_encounter` records whether players had a copy (`Campaign.removed_encounter_visible`, like `removed_token_hidden`); the GM always gets it, others only when that was true, and an id never ended through an intent goes to the GM only. A hidden combatant's initiative roll and its recharge rolls are `GM_ONLY`. Accepted residue (ADR 0019): during a hidden turn players see no one marked, a timer that ends at a hidden-to-hidden change still sends the affected visible token's `TokenUpserted`, and the withheld events leave gaps in `seq`.
- Condition timers (#133): for a non-GM, `source_token_id` is blanked when the source token is hidden or no longer exists, and `encounter_id` when every combatant of the encounter is hidden from them or it no longer exists; `ends_round` and `at_end_of_turn` stay. Applied in the Snapshot and in every `TokenUpserted` (including undo compensation).
- Warnings on a `TokenUpserted` (`condition_immune` from `set_conditions`) go only to viewers who may see that token's creature sheet (`creature_visible`); in practice the GM.
- Result cards, "never the stat block" (#133). For a non-GM, in `ResolutionUpdated` (and any public `DiceRolled`): (1) a `RollResult` whose `roller_creature_id` is a creature the viewer cannot see keeps its ids, purpose, mode, total, critical, fumble, visibility and label, but `dice`, `modifiers` and `notation` are cleared (attack, save, damage and healing rolls of a monster, and a monster's public initiative roll); (2) a `TargetOutcome` whose target token's creature the viewer cannot see has `damage` cleared (applied against rolled would show resistances), a token with no creature keeps it; `damage_rolls` and `healing_rolls` stay; (3) warnings, in `Resolution.warnings` and `Event.warnings`: `not_enough_resource`, `too_many_targets`, `out_of_range` and `ability_recharging` are removed unless the viewer can see the source creature's sheet, `condition_immune` unless the viewer can see the sheet of the target token named in its message (`token <id> is immune to ...`); other warnings stay. The GM's copy, and a player's copy of their own character's action against their own allies, are unchanged.
- Seq numbers are global and not renumbered per viewer: a non-GM sees gaps where events were withheld (ADR 0004).
- Known latent issue: `net.rs` filters each broadcast event against the campaign state when the connection task reaches it, not when the event was applied. Harmless while `hidden` never changes (it is set only at creation, and a combatant's token cannot be removed), which also keeps the players' copy of an encounter the same as at apply time; the reveal/hide feature must fix it (`NOTE(#133)` in `net.rs`).
- All scenes and members go to every viewer; chat and public rolls go to everyone including spectators.
- Also stricter than the mock: unknown `level_id` is rejected; a non-GM gets `not_permitted` for a missing token; coordinates are bounded.

## Tests

The core is tested in `src/tests.rs`. `tests/serve.rs` checks `/healthz` and `/` over raw TCP. `tests/socket.rs` connects real WebSocket clients (dev-dependencies `tokio-tungstenite` and `futures-util`) to a server on an ephemeral port and covers:

- join: Snapshot identity and role; dev auth off; unknown user, malformed token, wrong campaign id; first frame not a Hello (an intent, garbage, empty); a text frame before the Hello; the 10 second Hello timeout (run on a paused tokio clock, so it takes no real time);
- broadcast: chat reaches everyone with the same `seq`; a rejection goes only to the sender, with its `client_intent_id` and code, and uses no `seq`; `seq` strictly increases; a player's ping reaches the GM, the other player and a spectator as the same `Pinged`, and a spectator's ping is refused `not_permitted` (#218);
- filtering over the wire: hidden tokens and hp in the Snapshot; a `GM_ONLY` roll and a hidden-token move reach the GM only; `set_controllers` delivers the token and creature to the new controller, who can then move it;
- use_ability: with the pregen seed and a fixed roller, a player's longsword hit for 6 reaches the GM and the player as the same `ResolutionUpdated` (a `DamageApplied` of 6), then a `TokenUpserted` for the goblin with `HEALTH_STATE_BLOODIED`: `hp_current` 3 for the GM, no hit point fields for the player, and no goblin sheet or other event;
- encounters: with the pregen seed and a fixed roller, the GM starts an encounter with Brannoch and the goblin; both clients receive the two `PUBLIC` initiative rolls and the `EncounterUpdated`; the player ends Brannoch's turn when it is current and gets `not_permitted` (to the sender alone) when it is the goblin's; a later join has the encounter in its Snapshot; with a hidden combatant (#207), the player gets one `DiceRolled` and an `EncounterUpdated` listing only their token (a gap in `seq` for the hidden roll) while the GM gets both rolls and the whole encounter;
- undo: the GM undoes a player's goblin hit; the player's undo is refused to the player alone; both receive the goblin's restored `TokenUpserted` (no hit points for the player) and the two `EventUndone`;
- create and remove: the GM creates a hidden token and removes it, and the player receives neither event while the GM receives both; for a visible token everyone receives both (the player's copy has no hit points);
- media: a player and a spectator get tokens with the right URL, room and grants (payload decoded in the test) and nobody else sees anything; no `seq` used; repeated requests; media off gives `media_not_configured` to the requester only; a request before Hello closes the socket;
- heartbeat (#209): a Heartbeat follows the Snapshot and another arrives within `HEARTBEAT_EVERY` + 1 s; after a resume the first one follows the last replayed event; unauthorized, refused and silent sockets get none. The other helpers skip Heartbeat frames (counted in `Client.heartbeats`);
- hostile input: a message over 64 KiB (before and after joining), garbage after joining, text frames and a second Hello (ignored);

- a client that stops reading is dropped (broadcast lag, found by flooding until the socket buffers fill; 12000 chats of 2000 characters).

`tests/parity.rs` runs the same scripted intents (pregen seed, fixed dice, about 130 scenarios) through `Campaign` and through `tt-mock-server`'s game logic and compares refusal codes, event bodies, warning codes, per-viewer filtering and the final Snapshots (tokens, encounters and each scene's walls; wall ids the servers mint are named `$WALL0`, `$WALL1`, ...), so the web, built against the mock, sees what this server does (#135). `tt-mock-server` is a dev-dependency for that test only; the mock never depends on this crate. Its last test connects both servers' sockets and compares the answers to a `media_token_request` and an intent with no kind. `tests/imports.rs` covers creature import over HTTP and the socket: the five Anvil fixtures, re-import, auth and size errors, the five Cauldron samples (200, notes on the reply and the event, re-import, 413 over 256 KiB, mapped 400/415 codes),  bad creatures changing nothing, the GM's event, a player receiving nothing, and a token taking the creature's hit points. The 120 s timeout and the 503 `busy` answer are not tested end to end.

"Nothing arrives" is asserted with a sentinel chat that must be the next message, never with a sleep.

Not tested: the exact lag threshold of 256 events (the drop is tested, not the number); behaviour under many simultaneous connections; TLS and the Cloudflare tunnel (outside this crate).
