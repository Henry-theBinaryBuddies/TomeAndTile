# tt-renderer (version 0)

The map canvas: Rust compiled to WASM, drawing with WebGPU (WebGL2 fallback). It draws the active scene's map image, a square grid, walls and tokens, turns token drags into `MoveTokenIntent`s and a held press into a `PingIntent`. `web/` owns everything outside the canvas (ADR 0011).

Two halves in one crate:

- **Scene model** (`camera.rs`, `model.rs`, `draw.rs`, `walls.rs`, `wire.rs`). Pure Rust, no browser, no GPU. Built from decoded `Snapshot`/`Event` messages; also does camera, hit-testing, drag logic and produces the per-frame draw list. Unit-tested natively (`cargo test -p tt-renderer`).
- **Backend and WASM interface** (`gpu.rs`, `web.rs`, `shader.wgsl`). `wasm32` only. One render pipeline, one vertex buffer, a texture per image.

## WASM interface (public API for `web/`)

Generated with `wasm-bindgen --target web`. All numbers are CSS pixels unless stated.

```js
import init, { Renderer, encodeHello } from './pkg/tt_renderer.js';
await init();
const r = await Renderer.create(canvas);          // HTMLCanvasElement; rejects if no GPU backend works
r.setIntentHandler((bytes /* Uint8Array */) => socket.send(bytes));
r.setRejectionHandler((code, message, clientIntentId) => { /* optional */ });
r.onPick((tokenId) => { /* a token was clicked while picking is on */ });
r.setPicking(true);                               // clicks on tokens now pick, not select or drag
r.setHighlights(['token-aria']);                  // ring on exactly these tokens ([] clears)
r.resize(cssWidth, cssHeight, devicePixelRatio);  // call on layout changes
r.setEffectsEnabled(!matchMedia('(prefers-reduced-motion: reduce)').matches); // spell/attack effects (on by default)
r.isAnimating();                                  // true while an effect plays or a press may still become a ping
socket.send(encodeHello(campaignId, 'dev:<user_id>'));   // first frame; Uint8Array
socket.onmessage = (e) => r.applyServerMessage(new Uint8Array(e.data)); // throws on bad bytes
requestAnimationFrame(function f() { r.render(); requestAnimationFrame(f); });
r.destroy();                                       // removes the canvas listeners
```

| Item | Meaning |
|---|---|
| `Renderer.create(canvas)` | async. Picks WebGPU if the browser has it, otherwise WebGL2. Attaches pointer and wheel listeners to the canvas. |
| `applyServerMessage(bytes)` | One whole `ServerMessage` (one binary WebSocket frame, unchanged). Snapshot replaces all state; events update it; `IntentRejected` clears the matching move preview and, if it was this renderer's own move, calls the rejection handler; other kinds (media token) are ignored. Malformed bytes throw a `JsError` and change nothing. |
| `setIntentHandler(f)` | `f(Uint8Array)` receives one encoded `ClientMessage` per intent. Send it as a binary frame, unchanged. Called outside any internal borrow, so `f` may call back into the renderer. |
| `setRejectionHandler(f)` | `f(code, message, clientIntentId)`. Optional. Called only when the server refuses one of this renderer's own token moves (one that still has a preview); a refusal of a chat or dice intent is not reported here. A move refused after its preview timed out is not reported either. |
| `setPicking(enabled)` | Picking mode on or off (off by default). Off is exactly the normal select and drag behaviour. Turning it on abandons a drag in progress without sending anything. |
| `onPick(f)` | `f(tokenId)` is called when a token is clicked while picking is on. Called on pointer release, outside any internal borrow, so `f` may call `setPicking` and `setHighlights`. A click on empty ground does nothing. The renderer only reports the id. |
| `nudgeSelected(dx, dy)` | Moves the selected token `dx` columns and `dy` rows (right and down are positive; each clamped to 16) and sends the move through the intent handler. Returns `true` if a move was sent. See "Keyboard steps". |
| `setHighlights(tokenIds)` | Marks exactly these tokens as picked. Replaces the whole set each call (it does not add); `[]` clears. Ids not on the map are ignored. Highlights are drawn whether or not picking is on. |
| `setEffectsHeld(held)` | Hold new spell and attack effects back (`true`) while something else, such as 3D dice, covers the map; `false` releases them and they play from that moment, keeping their spacing. A hold also catches the effects of an event whose first effect began at most 250 ms earlier or has not begun, so calling it as the dice start, just after the event that threw them, holds that event's effects. Effects well under way are not stopped, a Snapshot or an undo still drops waiting ones, and the 32-effect cap still counts them. |
| `setEffectsEnabled(enabled)` | Spell and attack effects on (the default) or off. Pass `false` when the user prefers reduced motion; turning them off also stops any playing. |
| `isAnimating()` | True while an effect (or a ping's ring) is playing or about to start, or a press is held that may still become a ping. The host already calls `render()` every animation frame; a host that draws only on change must keep drawing while this is true, because `render()` is what times a held press. |
| `resize(w, h, dpr)` | CSS size and device pixel ratio. The backing store becomes `w*dpr` by `h*dpr` (clamped to the GPU's texture limit). The host owns CSS layout and must give the canvas a CSS size that does not depend on its backing store. |
| `render()` | Draw one frame (call from `requestAnimationFrame`). Also uploads images the browser has finished decoding and expires stale move previews. Throws a `JsError` if the GPU backend reports a hard error. |
| `encodeHello(campaignId, sessionToken)` | Returns the `Hello` frame, so the host needs no protobuf library. `campaignId` may be `""` (the server only checks it when both sides set it). |
| `destroy()` | Removes the input listeners. |

**Input.** The renderer attaches its own listeners (`pointerdown/move/up/cancel`, `wheel`, `contextmenu`) to the canvas and uses pointer capture, so `web/` forwards nothing. Only the primary pointer is used; the host should set CSS `touch-action: none` on the canvas, and `-webkit-touch-callout: none` and `user-select: none` so a long press (a ping) opens no callout or text selection on iOS. The renderer cancels `contextmenu` on the canvas, which also stops the menu a long press opens on Android. No touch gestures beyond what pointer events give (one finger drags or pans; no pinch).

**Panics.** The model never panics on any input (tests include garbage bytes and non-finite numbers). A panic hook logs to `console.error` anyway.

**Whole `ServerMessage`, not inner bytes.** `web/` passes each frame as received; it never has to decode a `Snapshot` or `Event` itself.

## Event and intent flow

```
socket --Snapshot/Event/IntentRejected--> applyServerMessage --> Model --> draw list --> GPU
canvas pointer events --> Model --(drag released)--> encoded ClientMessage --> intent handler --> socket
render() --> Model::set_time --(press held 500 ms)--> encoded PingIntent --> intent handler --> socket
```

The model never moves a token itself (ADR 0004). A drag works like this:

1. Pointer down on a token the viewer may move starts a drag: the viewer is the GM, or has role Player and is listed in `controller_user_ids`. Spectators never drag. Pointer down on a token the viewer may not move selects it and pans; pointer down on empty space (or with a non-primary mouse button) clears the selection and pans.
2. After 3 px of travel the token follows the pointer (keeping the grab offset), with a ring showing the snapped cell it would land in. For a player, whenever the snapped cell changes the renderer works out what a drop there would send (see "Walls"): when a wall blocks the straight move and a route round it exists, the route is drawn under the token; when none exists the ring turns red.
3. Pointer up snaps the preview to the grid and returns a `ClientMessage { intent { client_intent_id, move_token { token_id, path, level_id } } }`. `path` is `[destination]`, or for a player whose straight move a wall blocks, the route's waypoints with the destination last (at most 256 points). A drop with no route still sends `[destination]`: the renderer never refuses a drag, the server does. A click without movement, or a drop that snaps back to the current position, sends nothing.
4. The token is then drawn at the snapped destination (the "pending preview") while its real position is unchanged.

**Preview rule (the simplest correct one).** A pending preview ends at the first of: any `TokenMoved`, `TokenUpserted` or `TokenRemoved` for that token (the server has answered, so the real position is drawn); an `IntentRejected` whose `client_intent_id` matches (the token snaps back); or 5 s after release (`PENDING_TIMEOUT_MS`). A token with a pending preview cannot be grabbed again. `client_intent_id` is `ci-<random hex per page load>-<counter>`.

### Keyboard steps

`nudgeSelected(dx, dy)` is the keyboard path for a move; `web/` maps the arrow keys and WASD to it. The selection is the one a click made, so a player selects a token first.

- The step starts from where the token is drawn (its pending destination if a move is unanswered), snaps like a drag (odd sizes centre in a cell, even sizes sit on corners), and sends one `MoveTokenIntent`. Its path is `[destination]`, or `[from, destination]` for a chained step (one taken while an earlier step of the token is unanswered), where `from` is that drawn position. Several quick steps therefore add up instead of each starting from the old position, and the server checks each chained step from where the player saw the token (ADR 0021 section 5): after a refused step the following ones are refused too, and after an accepted one the first leg has zero length, so the distance is unchanged. Keyboard steps are never routed round walls, and the renderer does not decline a step into a wall; the server refuses it.
- Nothing is sent, and `false` is returned, when target picking is on, nothing is selected, the viewer may not move the token (same rule as a drag), the token is off the drawn scene or level, a drag is under way, `dx` and `dy` are both 0, the step would land where the token already is, or the token already has 12 unanswered moves.
- The token still does not move until the server's event arrives (ADR 0004). Unlike a drag, keyboard steps may leave several moves in flight for one token: the token is drawn at the newest destination, a `TokenMoved` whose `client_intent_id` is one of this renderer's steps retires that step and every older one for the token (newer steps keep their preview), a rejection retires only its own, and each expires 5 s after it was sent. A `TokenMoved` with any other id (the GM or another client moved the token, or the step already timed out), a new Snapshot, `TokenUpserted` or `TokenRemoved` clears them all.
- The renderer does not throttle. The host should send at most about 8 steps a second (`web/` sends every fresh press and passes a held key's repeats at most once per 1000/6 ms; the server allows 20 intents a second).

### Walls

Walls come with the scene (`Scene.walls`, in the Snapshot and every `SceneUpserted`; ADR 0021). The renderer keeps those of the drawn level (a wall with an empty `level_id` is on the scene's first level), at most 2,000, and leaves out walls with a missing end or a coordinate that is not finite or is beyond 1,000,000 units (they never block).

- **Drawing.** Every wall is a line (`DrawItem::Line`, a fixed width on screen) above the grid and below the tokens, for every viewer. Colours by kind: walls (and unspecified or unknown kinds) orange, windows light blue, terrain green, doors red while closed and green while open. Players see every kind but doors at half strength, because the map art already shows them; doors are at full strength for everyone, 4 px wide (other walls 3 px), with a 5 px mark at the midpoint: a filled disc while closed, a ring while open, so the two read apart by shape as well as colour. The GM sees everything at full strength.
- **The rule.** `walls.rs` is the renderer's copy of the movement rule the server and the mock apply (`first_blocking`): integer geometry in 1/256 scene units, where touching a wall counts as crossing it, with the start exemption for a token standing on a wall. All three copies pass the shared vectors in `contracts/fixtures/walls/crossings.txt`. The renderer runs it on the exact `Vec2` values it will send, against the walls of the token's level. Walls with a kind of `WALL`, `WINDOW`, `TERRAIN`, `UNSPECIFIED` or an unknown number block; a `DOOR` blocks while closed.
- **Routes (players only).** When the straight move from the token's stored position to the drop is blocked, and the grid is square, the renderer searches the snap lattice (cell centres for odd sizes, grid corners for even sizes) with A* over the 8 neighbours (costs 10 and 14, ties broken on cost then node index, so the same input always gives the same route). The search covers the map (or, without a known map size, the walls' bounding box), always including the token and the drop, plus 2 cells, at most 65,536 nodes. Runs in one direction are merged into one leg, the route is at most 256 points, and the finished `Vec2` list is checked again; anything else counts as no route. A search that would cost too much (`ROUTE_WORK_BUDGET`, against pathological wall lists) gives up and counts as no route too. It runs only when the snapped cell, the token's position or the scene changes, not every frame.
- **No route** (sealed off, too long, a hex or gridless map): the ring turns red, and the drop still sends `[destination]` for the server to judge. On hex and gridless maps a fair move round a corner takes two drops.
- **The GM** is never checked by the server, so the GM's drags are never routed and never show red.
- **Token size is ignored** (only the centre line is checked, as on the server). A Large or Gargantuan token on grid corners never routes through a one-cell opening, because every lattice step through one touches a jamb end.

### Pinging a spot

A primary press held still for 500 ms (`HOLD_MS`) pings the spot: everyone at the table sees rings grow from it in the pinger's colour (#218). The server answers a `PingIntent` with a logged `Pinged` event for every viewer.

- **Timing.** The hold is timed with the host clock the renderer reads each frame (`render()`, and `pointerdown`), so no JavaScript timer is needed; the ping goes out on the first frame at or after 500 ms. A release before that is an ordinary click, pan or drag.
- **Holding still.** The press counts while the pointer stays within 8 px (`PICK_SLOP_PX`) of where it went down. A pan press pans as usual inside that circle, and the ping is for the spot first pressed. Travel past 8 px ends the hold for the rest of the press, even if the pointer comes back.
- **Where it may start.** On empty ground or on a token the viewer may not move (both are pan presses), or on a token the viewer may move. On a movable token the drag still starts at 3 px (`DRAG_THRESHOLD_PX`), and a token that has moved never pings. Only the primary mouse button (or a touch) pings; the right-button pan does not. Never while picking targets: no hold starts, and turning picking on ends one. There is also none without a drawn level, or for a spot more than 1,000,000 scene units from the origin (the server would refuse it).
- **What a ping does to the press.** It sends one `ClientMessage { intent { client_intent_id, ping { level_id, position } } }` through the intent handler, like a move (`level_id` is the drawn level, `position` the pressed spot in scene units). The selection goes back to what it was before the press (a ping neither selects nor clears), and the rest of the press is spent: moving on and releasing drags, pans and selects nothing. A `pointercancel` or a new Snapshot ends a hold without a ping.
- **Throttling.** A ping takes a held press, so one person sends at most about two a second; the server allows three a second per member and refuses more with `ping_throttled`. A refused ping is not reported to the rejection handler (only refused moves are).
- **Drawing a ping.** A `Pinged` event on the drawn scene and level plays through the effects system (below): a soft dot and two rings, the second a third of the way in, growing to about 1.4 cells and fading over 1.6 s, in `color_for_id(actor_user_id)`, the same hash that colours tokens. The rings are drawn over the map, not added to it, so the colour reads on bright art. A ping elsewhere, at a non-finite spot, with effects off (reduced motion), or one that is not live does not play: an event whose `seq` is not newer than the newest already seen (a resume repeating history) or that is stale by the server clock (as for spells) is skipped. The 32-effect cap and `setEffectsHeld` apply to pings as to any effect.

### Picking targets

For a host that needs the user to choose tokens (a spell's targets, say), `setPicking(true)` turns clicks on tokens into reports to `onPick(tokenId)`:

- A click or tap (press and release with under 8 px of travel, `PICK_SLOP_PX`; wider than the 3 px drag threshold because a finger tap moves more than a mouse click) on a token picks it. The map does not move during a tap. It never starts a drag, even on a token the viewer controls, and it sends no intent. Picking leaves the selection as it was: it neither selects nor clears.
- Pressing on a token and then moving 8 px or more pans the map instead (it catches up with the whole travel so far), and nothing is picked. Pressing on empty ground (or with a non-primary mouse button) pans as usual.
- Only tokens the renderer received, on the active scene and level, can be picked. That includes tokens the viewer cannot move and tokens with a pending move preview.
- `setHighlights(ids)` replaces the highlighted set each call. A highlighted token gets a cyan ring (`[0.3, 0.85, 1.0, 1.0]`, 8 px outside the token, 3 px thick) outside the yellow selection ring (4 px outside); a token that is both selected and highlighted shows both. Highlights stay visible with picking off, and a new `Snapshot` keeps both the picking flag and the highlights (the host owns them) but drops any picks not yet delivered.
- The renderer holds no targeting rules: no range, count or permission checks. The host decides what a pick means, and calls `setHighlights` with the result.

## Units and judgement calls

The contract is explicit about units: `Vec2` and `Grid.cell_size` are scene units, which are pixels of the source map image. Where it is silent I chose:

- **Token position is the token's centre** (the mock fixture's `(105, 105)` with a 70-unit grid is the centre of cell (1, 1)).
- **Token size** from `CreatureSize`: Tiny 0.5 cell, Small 1, Medium 1, Large 2, Huge 3, Gargantuan 4, unspecified 1. A token is a disc of that diameter. (The contract does not give Small a smaller size; 1 cell matches the fixture.)
- **Map image** is `Level.background`, drawn with its top-left at scene `(0, 0)` and sized `AssetRef.width` by `height` (or, if those are 0, the decoded image's own size). With no background, there is no map quad and the grid covers the visible area. The grid is clipped to the map when its size is known. A map that has not loaded (or failed) is a flat placeholder rectangle of the same size (reddish on failure).
- **Grid** lines sit at `Grid.offset + k * cell_size`. Only `GRID_KIND_SQUARE` is drawn and snapped to; hex, none and unspecified draw no grid and do not snap. A missing or silly `cell_size` (not finite, under 1 or over 1e6) becomes 70.
- **Snapping.** Odd-size tokens (and Tiny) centre in a cell; even-size tokens (Large, Gargantuan) sit on grid corners, so a 2-cell token covers whole cells. The task text said "cell centre"; centre-in-cell is wrong for even sizes, so this is a deliberate refinement.
- **Active scene and level.** The snapshot's `active_scene_id` (the first scene if it is empty or unknown), and that scene's **first level**. A token is drawn if its `scene_id` matches (or is empty) and its `level_id` matches the level (or is empty). There is no event that changes the active scene (see gaps), so this changes only on a new Snapshot.
- **Draw order** is snapshot/upsert order; later tokens are on top and hit first. The dragged token is drawn last. Hidden tokens (GM view) are drawn at half opacity.
- **Health ring and condition marker.** Drawn from what every viewer already receives, never from HP numbers (a token's HP is hidden from players; `health_state` is not, ADR 0006). The thin black outline at the token's edge becomes a 3 px ring: orange for `HEALTH_STATE_BLOODIED`, red for `HEALTH_STATE_NEAR_DEATH`, grey for `HEALTH_STATE_DOWN` (and a downed token's disc is drawn at 45% of its opacity). `HEALTHY` and `UNSPECIFIED` keep the black outline. The yellow selection ring (4 px outside) and the cyan highlight ring (8 px outside) still draw outside it. A token with any id in `conditions` gets one small purple disc (6 px radius, fixed on screen) at its upper right edge: no text and no count. Both update with `TokenUpserted` and go with `TokenRemoved`.
- **Name labels.** Every drawn token with a name gets a label centred 3 px below its edge: light sans-serif text on a dark rounded backing, a fixed screen size (it does not scale with zoom), drawn after all tokens and rings so it stays readable, and moving with a dragged token. The text is the `name` of the token's creature when the viewer has received that creature (`Snapshot.creatures`, replaced on each snapshot, or `CreatureUpserted`), so renaming the sheet renames the label; otherwise the token's own `name`; with neither, no label. Names are trimmed, stripped of control characters and cut at 120 characters. A label's widest size follows its token's on-screen diameter so neighbours do not overlap: `clamp(diameter * 1.25, 40, 140)` CSS px rounded down to a multiple of 20, and the browser ellipsizes the text to fit. A token under 20 px across on screen gets no label (and none is requested). The browser draws each label with an `OffscreenCanvas` 2D context into a bitmap sized for the device pixel ratio (`resize` passes it to the model), which is uploaded as a texture like a portrait and cached per (text, device pixel ratio, width step). The model asks for each once (`take_label_requests`, answered with `mark_label_loaded` or `mark_label_failed`) and draws a `DrawItem::Image` under a key `label:<dpr>:<width>:<text>` that is never a fetchable URL (`loadable_url` refuses it), so a name cannot cause a fetch. A label that fails to render is simply not drawn. Cached label textures are kept for the page's life (renames, zoom steps and ratio changes leave small unused ones behind).
- **Token colour** is a hash of `token_id` (FNV-1a) to a hue. A token image replaces it once loaded; until then, or if loading fails, the coloured disc stays.
- **Grid cost.** Cells under 6 screen px are not drawn; between 6 and 14 px the lines fade in; and a frame never has more than 1500 lines (over that, the grid is skipped).
- **Camera.** Zoom is clamped to 0.02..16 screen px per unit. Wheel zooms about the pointer. The first time a scene and a viewport both exist, the view fits the map (or the tokens plus a margin); any pan or zoom cancels a pending fit.
- **Events apply in arrival order**, whatever their `seq`. The server sends a snapshot then each event once, in order, and a reconnect starts from a fresh snapshot, so `seq` is only recorded. Events of kinds that do not affect the picture are ignored; so are events for unknown tokens, empty paths and non-finite numbers. Coordinates beyond +-1e7 are clamped.
- **Images** are fetched with `fetch`, decoded by the browser with `createImageBitmap`, and copied to a texture with `copy_external_image_to_texture`. Only `http(s)` and relative URLs are fetched; `javascript:`, `data:`, `file:` and the rest are refused. An image bigger than the GPU's maximum texture size counts as failed (no downscaling). No mipmaps, so a big map zoomed far out is aliased.
- **Spell and attack effects** (`effects.rs`; pings use the same system, see "Pinging a spot"). When a `ResolutionUpdated` arrives live with state `RESOLUTION_STATE_DONE`, each target the renderer can place (on the current scene and level) gets a short additive glow, drawn above the tokens and below the name labels: a bolt from the source's centre and an impact burst; a slash arc with a hot core (0.4 s, 1.7 times the token radius) instead when the source's and target's edges are within half a cell (about 1.5 cells centre to centre for medium tokens); on a miss the bolt flies a little aside and past and fades with no burst; a saved throw gives a smaller, dimmer burst; a critical hit a bigger burst and a ring. A self-targeted ability, or one with no source the renderer has, gives a rising ring and sparkles on the target. Healing adds green and gold sparkles; `dropped_to_zero` adds a short dark pulse when the hit lands. Targets of one resolution start 70 ms apart (at most 420 ms), and each effect lasts about 0.7 to 1.4 s (a critical hit's impact lasts 0.9 s). Bludgeoning, piercing and slashing are drawn in warm amber, not near-white. Colour follows the damage type: the applied damage when the viewer has it, else the first damage part of that step on the source's sheet if the viewer has the sheet, else soft white. Positions come only from tokens the renderer received, so a hidden token (absent for a player) is never revealed: a target it lacks gets nothing and a source it lacks sends no bolt. Each resolution id plays at most once; a Snapshot (and its `history`) never plays anything and stops what is playing; a live event more than 4 s later than the freshest seen (by server `at_ms`, allowing for clock skew) is treated as a replay and not played (the reference lag is forgotten at every Snapshot and rises slowly only while stale-looking events keep arriving (idle time before a resume burst counts for nothing), so a clock step or a slower link does not silence effects for the rest of the visit); an `EventUndone` drops that resolution's effects that have not started yet (running ones finish). At most 32 effects play at once. Effects use the host clock (`Date.now()`), read when a frame or a server message arrives.
- **Colour.** A non-sRGB surface format is used when available so colours are drawn as authored.

## Build and run the demo

Needs the wasm target and a `wasm-bindgen-cli` whose version is **exactly** the `wasm-bindgen` version in `Cargo.lock` (currently 0.2.130; the script checks and prints the install command if it differs):

```
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
bash crates/renderer/build-demo.sh          # or: pwsh crates/renderer/build-demo.ps1
```

Add `--dev` (or `-Dev`) for a debug build. Output goes to `crates/renderer/demo/pkg/` (git-ignored).

Run the server with dev sign-in, and serve the demo folder with any static file server (it must send `.wasm` as `application/wasm`; Python's does):

```
TT_DEV_AUTH=1 cargo run -p tt-server                       # ws://localhost:8788/ws, embedded mock seed
python -m http.server 8099 --directory crates/renderer/demo
```

Open `http://localhost:8099/`. Query parameters: `?user=mock-player` (default `mock-gm`), `?ws=ws://host:port/ws`, `?campaign=<id>`. The line above the canvas shows connection state and the last rejection. Drag a token you control; drag empty space or use the right mouse button to pan; wheel to zoom. Tick "Pick targets" to try picking: clicking a token toggles its cyan highlight ring and lists the picked ids in the status line (unticking leaves the highlights; "Clear" removes them). Dev auth is not security (see `crates/server/README.md`); never enable it on a reachable server.

WebGPU needs a secure context: `localhost` qualifies. On a browser without WebGPU the WebGL2 fallback is used.

### Demo with images

The embedded mock seed has no map or token images. `demo/seed-with-images.json` is the same campaign with a map (`demo/assets/cellar-map.png`, 1400x980, 20x14 cells), portraits for two tokens, and a third token whose portrait URL does not exist, to show the fallback (a flat coloured disc and one console warning). The URLs are relative to the demo page, so serve `demo/` and start the server with that seed:

```
TT_DEV_AUTH=1 TT_SEED=crates/renderer/demo/seed-with-images.json cargo run -p tt-server
```

The pictures are drawn by `demo/make_assets.py` (Python 3, standard library only), so there is nothing to license; run it to regenerate them.

## Using the renderer from `web/`

`web/` imports the renderer as a WASM package that is built, not committed. From the repository root:

```
bash tools/build-renderer.sh            # release build; add --dev for a debug build
```

It writes `web/src/lib/renderer/pkg/` (git-ignored, like every `pkg/`): `tt_renderer.js`, `tt_renderer.d.ts` (the types `web/` should rely on), and `tt_renderer_bg.wasm`. It needs the same `wasm32` target and exactly matching `wasm-bindgen-cli` as the demo, and checks the version. `--out DIR` writes somewhere else; `crates/renderer/build-demo.sh` is the same script with the demo's directory.

From `web/`, the package is imported through the `#lib` alias and started once before use:

```ts
import init, { Renderer } from '#lib/renderer/pkg/tt_renderer.js';

await init();                                  // loads the .wasm; call once
const renderer = await Renderer.create(canvas);
```

Vite emits the `.wasm` as a build asset, so no plugin is needed. The build script puts `// @ts-nocheck` on the first line of the generated `tt_renderer.js`: SvelteKit's default tsconfig type-checks JavaScript, and without that line `npm run check` reports about 2,000 implicit-any errors in the generated glue. The real types come from `tt_renderer.d.ts`.

CI builds this package in the web job (once `web/package.json` exists), before `npm run check`.

Checked by hand: on the UI shell branch (pull request 25), a temporary page imported the package; `npm run check` reported 0 errors, `npm run build` emitted the `.wasm`, and the built app, served with `npm run preview`, loaded it in a browser and called `encodeHello`. The map canvas itself is not mounted yet (issue 32).

## Dependencies

Browser-only crates sit under `[target.'cfg(target_arch = "wasm32")'.dependencies]`, so native `cargo test`/`clippy` do not compile them: `wgpu` 30.0.2 (`default-features = false`, features `std`, `webgpu`, `webgl`, `wgsl`), `wasm-bindgen` 0.2.130, `wasm-bindgen-futures` 0.4.80, `web-sys` 0.3.107 (only the Web API features used; for name labels: `OffscreenCanvas`, `OffscreenCanvasRenderingContext2d`, `TextMetrics`), `js-sys` 0.3.107, `bytemuck` 1.25.2 (only `cast_slice` on `f32`; the derive is not used, because it expands to `unsafe impl`, which `unsafe_code = "forbid"` would reject). Native: `prost` and `tt-contracts`. `unsafe_code = "forbid"` applies to this crate unchanged.

## Not done

Hex grids, fog, lighting, sight through walls, routing round walls on hex or gridless maps, an on-map wall tool, door controls (a GM opens a door with `SetDoorIntent`, sent by `web/`), rulers, templates, HP bars, a level switcher, an active-scene change event, pinch zoom and other touch gestures, mipmaps, texture atlasing (one bind group per image), downscaling of oversized images, device-lost recovery beyond reconfiguring the surface, animation of token moves (a confirmed move jumps), token facing, auras and elevation, and wasm size optimisation (`wasm-opt` is not run; the release `.wasm` is about 4.5 MB). Not tested in CI: the GPU path (needs a browser). Checked by hand in a browser on the WebGPU path: the map, token portraits, the missing-image fallback, zoom and drag with images. Name labels are covered by native model tests only; the `OffscreenCanvas` drawing in `web.rs` has not been checked in a browser yet. Checked once on the WebGL2 fallback, in headless Chromium (which reports no WebGPU adapter): the map, portraits and missing-image fallback draw; drag and zoom were not tried there. Never run: a failed map image, an image larger than the GPU limit. The hold-to-ping and its rings are covered by native model tests only; they have not been tried in a browser or on a phone yet (the long-press callout in particular needs a check on a real phone). Walls, door marks, the route preview and the red drop ring are covered by native model tests only; the GPU `DrawItem::Line` has not been checked in a browser yet.

Lesson from that check: the WebGL2 backend performs an image copy when the frame is submitted, not when `upload_image` is called, so the decoded bitmap must stay open until after `draw`. It used to be closed straight after the upload, and on WebGL2 every image stayed blank with a "source data has been detached" warning; WebGPU did not show the problem.
