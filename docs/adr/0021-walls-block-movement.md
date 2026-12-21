# 0021: Walls block token movement (Part A of #220)

Status: Accepted (2026-12-21). Built in #255 to #259. Amends [0005](0005-rules-engine.md) for token movement only, as [0018](0018-moves-only-on-your-turn.md) did, and amends 0018 §3: the mock gains a second named exception (§9). This is Part A of #220 (movement). Sight (Part B), hidden encounters under sight (#133) and the GM layer (#175) are left to a later ADR.

## Context

In the live check on 2026-12-06 the team asked for walls that stop tokens. On the demo map the walls exist only in the picture (`contracts/fixtures/seeds/demo-campaign.README.md:57`), so tokens walk through them.

- The contract already has `Wall` and `WallKind` on `Scene.walls`, commented "Built after the class" (`scene.proto:57-85`). Snapshot and `SceneUpserted` already send walls to every viewer (`view.rs:258`, `:479`).
- No intent edits walls or opens a door (`session.proto:350-371`), `move_token` checks no walls (`campaign.rs:1216-1309`), and the renderer has no line primitive (`draw.rs:8-57`) and lists walls as not done (`crates/renderer/README.md:188`).
- A drag sends only its destination (`model.rs:1610-1622`), so a straight-line check would refuse fair moves around a corner. The contract already allows waypoints: "Waypoints in order; the last is the destination" (`session.proto:33`). The server already measures distance over every leg from the stored position (`campaign.rs:1290-1291`, `:2530-2547`) and echoes the client's path (`campaign.rs:1302-1305`).

## Decision

### 1. Wall data

- A `Wall` is a straight segment from `a` to `b` in scene units, the units of `Token.position` (`common.proto:8-12`).
- `level_id` empty means the scene's first level, as for `CreateTokenIntent` (`session.proto:288-289`).
- `wall_id` is minted by the server (`common.proto:5-6`). A seed names its own ids.
- `open` matters only for `WALL_KIND_DOOR`. Its default, false, means closed.
- A scene holds at most `MAX_WALLS` = 500 walls. That number is chosen so the full list (about 85 bytes per wall in binary) fits in one inbound message under the 64 KiB limit (`net.rs:40`, `:263-264`; mock `lib.rs:60`), with room to spare.
- Walls are public in Part A. Every viewer gets all of them, unfiltered (`view.rs:258`, `:479`).

### 2. Which walls block movement

- `WALL`, `WINDOW` and `TERRAIN` block. You do not walk through a window. Whether a window blocks sight is left to Part B.
- `DOOR` blocks while `open` is false. An open door blocks nothing.
- `UNSPECIFIED`, and any enum number this build does not know, block like `WALL`. This fails closed and guesses nothing.
- `open` is ignored on every kind except `DOOR`.
- Each wall is judged on its own, so a `WALL` lying under an open door still blocks.
- A wall with a missing endpoint, or a coordinate that is not finite or is beyond 1,000,000 units, never blocks. Intents refuse such walls and the seed test forbids them. Only an unvalidated seed (`campaign.rs:251-254`) can hold one, and the predicate must not panic on it.

### 3. The movement rule (exact geometry)

**Points.** Each `f32` coordinate becomes an integer count of 1/256 units: `round(f64::from(v) * 256)`, halves away from zero, as `i64`. A value that is not finite or is beyond `MAX_COORDINATE` (1,000,000, `campaign.rs:40`) has no integer form.

**Orientation.** `orient(a, b, c) = (b.x-a.x)*(c.y-a.y) - (b.y-a.y)*(c.x-a.x)` in `i64`. Differences stay below 2^29 and products below 2^58, so nothing overflows. There is no epsilon and no float, so every copy of the rule (§8) gives the same answer however it is written.

**Touch.** The closed segments PQ and AB touch when either of these holds:
- they cross properly (the orientations of P and Q about AB have opposite signs, and so do those of A and B about PQ);
- any one endpoint has orientation 0 about the other segment and lies inside that segment's bounding box. This covers touching at an end, collinear overlap and zero-length segments.

**Legs.** The path is the polyline P0 -> path[0] -> ... -> path[n-1]. P0 is the token's stored position, or path[0] if it has none, the same start the distance uses (`campaign.rs:1290`).
- Zero-length legs at the start of the path (points equal to P0 after rounding) are clear and are skipped. The first leg after them is the opening leg. This lets a chained keyboard step `[from, dest]` (§5) leave a wall the token stands on, as `[dest]` alone would.
- Every leg after the opening leg is blocked by a blocking wall W when the two touch.
- The opening leg is blocked when it shares any point with W other than P0:
  - If P0 is not on W, this is the same as touching.
  - If P0 is on W, a leg that leaves W's line is clear.
  - A leg along W's line is blocked, unless P0 is an end of W and the leg points away from W (the dot product of the leg's direction and the vector from P0 toward the other end is <= 0).
- If P0 has no integer form and any blocking wall applies, the move is blocked (fail closed).
- A path point with no integer form blocks (fail closed) when any blocking wall applies, the same condition as for P0, so a scene with no walls never refuses a move. On the server `bad_coordinate` refuses such a path first (`campaign.rs:1266-1272`), so this matters only to the mock and renderer copies; the shared vectors use NaN and inf only in wall endpoints and P0.

**Which walls apply.**
- Only walls on the token's scene.
- Of those, a wall applies when its resolved level is the token's current level (`Token.level_id`, empty meaning the first level).
- When `MoveTokenIntent.level_id` names a different level, that level's walls apply too, so naming another level cannot dodge this floor's walls. `unknown_level` only checks that the level exists (`campaign.rs:1275-1284`), and the renderer always sends a level id (`model.rs:1033-1039`).

**Consequences.** These are pinned by the shared test vectors (§8):
- (a) Crossing a wall's interior is blocked.
- (b) A leg that ends on a wall line is blocked, so a player can never stop on a wall.
- (c) Grazing a wall's end is blocked. Passing 1/256 unit beyond it is clear.
- (d) Running along a wall is blocked. A parallel path whose rounded points are off the wall's line (at least 1/256 unit away) is clear.
- (e) A diagonal through a point where walls meet (an L or a T) is blocked: no squeezing past a wall end or a door jamb diagonally.
- (f) A token whose centre lies on a wall can step off to either side but not along it. This happens after a GM drop on a wall line, or when a door is closed on a Large token standing in a doorway: the crypt doorway's corner point (980, 840) lies on the door segment.
- (g) Token size is ignored. Only the centre line is checked. In practice:
  - Tokens of odd size, on cell centres, pass any opening at least one cell wide.
  - Large and Gargantuan tokens snap to grid corners (`model.rs:751-756`). Every 8-neighbour lattice step through a one-cell opening touches a jamb end, so the renderer's route never goes through one; a straight drag whose line passes strictly between the jambs (for example a knight's move) is still accepted. A two-cell opening drawn as one door segment, such as the crypt door, lets them through.
  - Huge tokens (3 cells, centred) pass one-cell openings.
  - Token width is a later rule change and needs a new ADR.

### 4. Who is checked, the refusal code and its order

- Only players are checked. The GM is never checked (0018 §1; `session.proto:28-29`). The check is skipped for the GM by its own `if !is_gm`, as `not_your_turn` is (`campaign.rs:1236`), and sits after `unknown_level` (`campaign.rs:1275-1284`). Spectators are already refused (`campaign.rs:478-482`).
- The new code is `blocked_by_wall`. It is a refusal, not a warning: nothing is applied, and state, `seq` and the log are untouched (`campaign.rs:4-5`). It goes to the sender only (`net.rs:515-536`).
- Order of refusals: `not_permitted` / `unknown_token`, `not_your_turn`, `empty_path`, `path_too_long`, `bad_coordinate`, `unknown_level`, then `blocked_by_wall`. The wall check needs bounded points and a known level. `not_your_turn` keeps its priority, so the wall check reveals nothing a hidden turn would hide (0018 §1).
- The message names the first blocking wall's id and the leg, numbered by the index in `path` of the point where that leg ends. Walls are public, so this leaks nothing. The text is informative only: clients choose their text by code (`web/src/lib/chat/rejections.ts:1-2`), and Part B may drop the id for hidden walls.

### 5. The client supplies the path; the server never searches

- The server checks the polyline it is given and never searches for a route. `TokenMoved.path` stays the client's path, echoed (`campaign.rs:1302-1305`). `distance_feet` stays the sum over every leg, and is now the true route length.
- When the straight line from the token to the drop point is blocked, the renderer finds a route on the square-grid lattice and sends it as waypoints, at most 256 (`campaign.rs:37`). It does this only for a player.
- The route is a helper, not a rule. When no route exists the renderer still sends `[destination]` and lets the server refuse; the token snaps back (`model.rs:505-511`). The renderer never refuses a drag itself (0018:37).
- The renderer runs the same check on the exact `Vec2` values it will send, after `pt_to_vec2` (`model.rs:1590-1595`), so both sides judge the same bytes.
- A GM drag is never routed and sends `[destination]`. A GM's chained keyboard step sends `[from, destination]` like a player's; the server never checks the GM, so this changes nothing. On hex or gridless scenes there is no route, so the renderer sends `[destination]` and a fair corner move needs two drops or the GM.
- **Keyboard steps.** A chained keyboard step, one taken while an earlier step is unanswered (`model.rs:1082`), sends `[from, destination]`. The server then checks the step the player saw:
  - after a refused step, the following steps are refused too, instead of being judged from a different origin;
  - after an accepted step the first leg has zero length, so the distance does not change.

### 6. Editing walls and doors (GM only)

**`SetWallsIntent { scene_id, repeated Wall walls }`**, Intent field 26. It replaces every wall of the scene.
- A wall with an empty `wall_id` is new, and the server mints its id. A non-empty id must name a wall the scene has now; that wall keeps its id. Walls left out are removed. Door state is taken from the list.
- Refusals, each checked over the whole list before the next:
  - `not_permitted`;
  - `unknown_scene`;
  - `too_many_walls` (more than 500);
  - `unknown_wall` (a non-empty id not in the scene, or the same id twice);
  - `bad_coordinate` (not finite, or beyond 1,000,000 units);
  - `bad_wall` (a missing endpoint; both ends the same 1/256 point; kind `UNSPECIFIED` or unknown; `open` true on a kind that is not a door);
  - `unknown_level` (a non-empty `level_id` not in the scene).
- Messages name the index `walls[i]`.

**`SetDoorIntent { scene_id, wall_id, open }`**, Intent field 27. It opens or closes one door.
- Refusals: `not_permitted`, `unknown_scene`, `unknown_wall`, `not_a_door`.
- Setting the state the door already has is accepted.
- Toggling a door never resends the wall list, so it cannot revert a concurrent wall edit.

Players cannot open doors in Part A. That would need a reach rule, which is a later ADR and a permission change, with no new field.

There is no on-map wall-drawing tool in Part A. It needs new renderer interface (`crates/CLAUDE.md:19`; `web/CLAUDE.md:16`). Walls come from seeds and from `SetWallsIntent`; a form-based or on-map editor can come later on top of the same intent.

### 7. Events and undo

- Both intents answer with one `SceneUpserted` carrying the whole scene (`session.proto:436-438`). It is stamped and logged by `apply` and sent to every viewer (`view.rs:479`). There is no new event kind.
- Both are not undoable. They fall through to `GroupKind::NotUndoable` (`campaign.rs:509-518`) and skip the before-state copy (`campaign.rs:488-496`), like set level background. The GM reverses an edit by sending another one.
- The GM's undo of a move stays a teleport back with no wall check (`campaign.rs:1470-1486`), consistent with the GM bypass.
- Walls never move tokens. A token that moved before a door closed stays where it is.

### 8. Where the rule lives: three copies, one set of vectors

No shared crate is possible:
- `tt-contracts` holds no hand-written code (`contracts/rust/src/lib.rs:3`);
- the renderer may depend on contracts only (`crates/CLAUDE.md:9`);
- the mock may not depend on `rules` (`crates/CLAUDE.md:20`; `tools/check-deps.sh:73-78`);
- shared things go through `contracts/`, never through a direct import (`ARCHITECTURE.md:37`).

So the rule is written three times, each about 80 lines:
- `crates/rules/src/walls.rs`, used by the server;
- `crates/mock-server/src/walls.rs`;
- `crates/renderer/src/walls.rs`.

All three read one plain-text vector file, `contracts/fixtures/walls/crossings.txt`, with `include_str!`, as the mock already reads the seed (`crates/mock-server/src/lib.rs:57`). Each case is one line, parsed with `split_whitespace`, so no JSON dependency is added (`CLAUDE.md:42-44`):

`<name> <kind> <open 0|1> <ax> <ay> <bx> <by> <clear|blocked> <x0> <y0> <x1> <y1> [<x> <y> ...]`

The polyline starts at P0 = (x0, y0). Kinds are written as `WALL`, `DOOR`, `WINDOW`, `TERRAIN`, `UNSPECIFIED` or a number. Values may be `NaN` or `inf`. Lines starting with `#` are comments. The parity tests (§9) pin the server and the mock end to end.

### 9. The mock server

The mock mirrors the wall check, the order and the two intents. This is the second named exception to "no rules or permissions logic in the mock" (`crates/CLAUDE.md:20`; `crates/mock-server/README.md:5`), after the turn check of 0018 §3. Server and mock change in one PR, and the parity tests compare them (`crates/server/tests/parity.rs:1-20`).

### 10. Drawing

- The renderer draws every wall of the drawn level as lines, above the grid and below tokens, for every viewer.
- Players see plain walls at about half strength, because the map art already shows them, and doors at full strength with a mark at the midpoint, so open and closed read clearly. The GM sees everything at full strength.
- While a player drags, the route the drop would send is drawn under the token. The drop ring turns red when no route exists.

### 11. Seed walls

- The demo seed gets the crypt: five wall segments (the north side split around the door) and one closed `DOOR` from (910, 840) to (1050, 840), six walls in all, on `level-ground`. It is hand-traced from the README's cells at 70 px per cell (`demo-campaign.README.md:30`). No map document exists for the chapel.
- Other rooms are added only after a visual check against the picture.
- `pregen-table.json` and `mock/snapshot.json` stay wall-free (`crates/mock-server/src/lib.rs:1382`).

### 12. Left for Part B and #175

- **Sight.** Sight reuses `orient` and the touch test, with a separate `blocks_sight(kind, open)`. `TERRAIN` already "Blocks movement but not sight" (`scene.proto:62`); `WINDOW` is decided then.
- **Hidden walls** (secret doors, or walls on a #175 GM layer) need:
  - a per-viewer filter in `snapshot_for` and `event_for` (`view.rs:258`, `:479`);
  - filtering at apply time, not send time (`net.rs:408-413`);
  - a `blocked_by_wall` that cannot reveal a hidden wall: either it does not block players, or the refusal is indistinguishable, as with 0018 §1.
- **Routes.** `TokenMoved.path` now echoes a client-chosen route. Under sight it can show where a token walked through places a viewer cannot see, so Part B must trim or withhold it per viewer.
- **Contract room.** Intent fields 28 and up, Event field 22 and up, and `Wall` field 7 and up are free.
- **Importer.** `SetWallsIntent` is the target for the `integrations/` wall importer, which outputs `Vec<Wall>` with empty ids and never guesses missing data (`integrations/CLAUDE.md:16`).

## Why

- A refusal at the wall is what the table expects. A warning would not stop the token (0018 §1).
- Checking a submitted polyline is bounded (256 legs x 500 walls) and cannot be steered. A server search would change what `TokenMoved.path` means, need a second pathfinder in the mock, and still not help hex maps.
- Integer geometry with "touching is crossing" gives one answer to every corner case in all three copies, with no epsilon to keep in step.
- The start exemption keeps the strict touch rule from trapping a token a door closed on.
- Separate intents for doors and walls keep each message small and stop a door toggle from reverting a wall edit.

## Consequences

- New refusal codes: `blocked_by_wall` (move), plus `too_many_walls`, `unknown_wall`, `bad_wall` and `not_a_door` for the GM intents. Older web builds show the generic "The server could not do that (blocked_by_wall)." (`rejections.ts:74-76`). The web text ships before seed walls go live.
- A drag path may now hold several points, and a keyboard step two. There is no WASM API change.
- Diagonal steps past wall ends are refused, and routes turn corners in two straight steps.
- The live server enforces nothing until a scene has walls. The walled demo seed goes live last, after the renderer routes and web text are deployed.
- On hex and gridless maps, a fair move around a corner needs two drops or the GM.
- The renderer's route search covers the map plus 2 cells, up to 65,536 lattice points. On a map larger than about 252 cells in either direction a blocked player drag gets no route (red ring, `[destination]` sent) until the search area is clipped.
- A seed is not capped or validated at load. The demo seed test enforces the cap and the shape.

## Rejected

- **Server path search:** changes what `TokenMoved.path` means, needs a mirrored pathfinder in the mock, and does nothing for hex or gridless maps.
- **Recording the drag trail as the path:** fast pointer moves skip cells and clip corners, so fair drags would be refused at random.
- **A shared `tt-geometry` crate:** breaks the dependency table (`crates/CLAUDE.md:5-11`; `ARCHITECTURE.md:27`, `:37`). Shared vectors give the same agreement.
- **`f64` with an epsilon:** three copies would have to agree on the epsilon and on operation order. Integers make that unnecessary.
- **Replace-all for door toggles:** resends every wall, and a stale list silently reverts edits.
- **The renderer declining keyboard steps into walls:** the renderer's walls can be stale for a moment, and a client stricter than the server can lock a player out (0018:37). A held arrow key is already bounded to 12 unanswered steps (`model.rs:30`).
- **Writing sight meanings into `WallKind` now:** that is Part B's decision.
- **Validating seed walls in `load_seed` and exiting:** one bad wall would stop the live API from booting. A CI test catches the same mistake safely.
- **Players opening doors, token width, hex routing and an on-map wall tool:** not needed for Part A. Each is a later issue or ADR.
