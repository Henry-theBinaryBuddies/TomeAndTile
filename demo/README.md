# Demo video

`tome-and-tile-demo.mp4` (90 to 110 seconds depending on the take; the committed one is about 105. 1920 x 1080, captions burned in) shows the moonshot working: the GM's view and a player's view of the same table side by side, then a second player, then the phone layout. It is recorded by the scripts in this folder from the real server and web app running on this machine, so it can be made again after any change with one command.

## What it shows

1. Title card.
2. The GM (left) and a player (right) at the same table: the chapel map with token portraits.
3. The player's first-visit How to play card, closed.
4. The player drags Aldric; both screens update.
5. Hold to ping: rings on both screens.
6. The GM starts an encounter with every creature, the hidden Voidbloom Seer included. The GM's turn order lists the Seer, tagged (hidden); the player's does not. The whose-turn strip shows.
7. The turn rule: the player drags a character whose turn it is not and gets "Not your turn". If someone else has the first turn, the GM presses End turn until it is Aldric's turn (this part is sped up three times); if Aldric rolled the top initiative, that part is skipped.
8. Aldric moves next to Cinderkite 1 and attacks with his Longsword: 3D dice on both screens, then the chat is scrolled up to the result card's Hit or Miss line. That caption is written after the roll, from the card: the outcome from the player's card, the damage from the GM's card (the server leaves the damage figure off a player's card for a monster whose sheet they cannot see), and "drops to 0" only when the card says so.
9. Mordecai's Hold Person: "Pick a target.", the Hollowvale Hexer, then Borin (both humanoids, as the spell needs) replaces it (one target at that slot level). Cancelled, so no slot is spent.
10. A chat message and a free-form `d20+5` roll.
11. A second player signs in and casts Sacred Flame with Bronna on a Cinderkite (a DEX saving throw), while it is still Aldric's turn: only moves wait for a turn. The chat is scrolled up to the save's outcome, and the caption says what the card says (saved, or failed and the damage).
12. The second player's view at phone size, with the tabs at the bottom.
13. Closing card.

Nothing is mocked. Every scene is real input (mouse and keyboard) into the real web app, against the real `tt-server` with the demo campaign (`contracts/fixtures/seeds/demo-campaign.json`). The captions are written next to the actions in [`scenes.mjs`](scenes.mjs) and placed at the moment each scene starts. The white pointer and its yellow click ring are drawn by the recording page, because a headless browser draws no cursor.

Before the first caption (not in the video) the script closes the GM's How to play card, makes the Initiative bar taller (the GM's more, so the round, every row and End turn fit without scrolling), pans both maps so the party is not under the side panels, and, as the GM, moves Cinderkite 2 from the far end of the nave to cell (11,5), where it stays on screen and within Sacred Flame's 60 feet of Bronna. Dice are rolled by the server, so the attack and the save come out differently on every run. The script handles a hit or a miss and a saved or failed save, and the captions for those results are written from the result cards, so they always match the picture. Sacred Flame targets Cinderkite 1 if it is still up, otherwise Cinderkite 2.

Each step waits for what it needs and checks what it claims: a move waits for any earlier refusal notice to go and must not be refused, picking waits for the Sheet's targeting box and for the pick to show, each roll waits for its new card in the chat, the hidden Seer must be in the GM's turn order and not in the player's. If a check fails, the run stops with an error and the committed video is left as it was, rather than recording a scene that does not match its caption. The other waits are fixed pauses for pacing; on a slow machine, raise them in `scenes.mjs` (and the set-up pauses in `record.mjs`).

## Run it

Needs, once:

- Rust, the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` (see [docs/SETUP-WINDOWS.md](../docs/SETUP-WINDOWS.md) or `play.bat`), and Node.js.
- The renderer built and the web app's packages installed, from the repository root:
  ```
  bash tools/build-renderer.sh
  cd web && npm ci && cd ..
  ```
- ffmpeg and ffprobe. Windows: `winget install Gyan.FFmpeg` (then open a new terminal). macOS: `brew install ffmpeg`. Debian or Ubuntu: `sudo apt install ffmpeg`. If they are not on the PATH, set `FFMPEG` to the full path of `ffmpeg` (and `FFPROBE` too if it is not in the same folder).
- This folder's own packages, which include a headless Chromium for Playwright:
  ```
  cd demo
  npm ci
  npx playwright install chromium
  ```

Then, in `demo/`:

```
npm run video
```

This takes about two and a half minutes (the first run also compiles the server). It:

1. builds `tt-server` and starts it on `127.0.0.1:8798` with development sign-in (`TT_DEV_AUTH=1`), the demo campaign, and its pictures copied into a temporary folder. It gets a clean environment: no `.env` is read and every other `TT_*` value (video keys, invites) is left out, so the server has no secrets;
2. starts the web app (`vite dev`) on `127.0.0.1:5199`, pointed at that server;
3. records the scenes in a headless Chromium at 1920 x 1080, signed in with the development tokens `dev:mock-gm`, `dev:mock-player` and `dev:mock-player-2`;
4. stops the server and the web app (by their process ids); and
5. encodes the video into `demo/.work/` (H.264, yuv420p in the limited range with BT.709 tags, 30 fps, CRF 23, faststart), checks it with ffprobe, and only then moves it onto `tome-and-tile-demo.mp4`. It fails, and keeps the old video, if the length is not between 60 and 120 seconds or the format is not as above.

The server and the web app are stopped however the script ends: normally, on an error, on Ctrl+C, or when the terminal is closed or the script gets a kill signal (SIGTERM, SIGHUP), also while they are still starting. A hard kill (`kill -9`, `taskkill /F`) cannot be caught; then stop `tt-server` and vite by hand. If either of them fails to start, the error shows the last lines it printed.

The video is made on Windows: the captions and the cards use Segoe UI. On macOS or Linux a fallback font is used, and caption lines wrap if that font runs wider.

Video and voice need LiveKit, which a local run does not have, so the video does not join a call; a caption says where they run.

Other commands: `npm run record` only records, into `demo/.work/` (git-ignored); `npm run assemble` makes the video from that recording again (after `npm run record`, or a run with `--keep-frames`). Extra flags, after `--`: `--headed` shows the browser, `--software-gl` draws with Chrome's software renderer instead of the GPU (for a machine whose GPU does not work in a headless browser; it paints fewer frames a second), `--keep-frames` keeps the captured frames. The ports can be changed with `DEMO_SERVER_PORT` and `DEMO_WEB_PORT`.

## Files

| File | What it does |
|---|---|
| `make-video.mjs` | The one command: start, record, stop, assemble. |
| `scenes.mjs` | The scenes and their captions. Change the demo here. |
| `record.mjs` | Opens the two views side by side, does the set-up, runs the scenes, saves every painted frame. |
| `assemble.mjs` | Cuts and speeds up the marked parts, adds the cards and the captions, encodes, checks the length. |
| `lib/stack.mjs` | Starts and stops the server and the web app. |
| `lib/table.mjs` | Mouse and keyboard on the map and the panels; scene coordinates to screen. |
| `lib/harness.mjs`, `lib/cards.mjs` | The recording page, and the title and closing cards. |
| `lib/capture.mjs`, `lib/ffmpeg.mjs` | Frame capture through the DevTools screencast; finding and running ffmpeg. |

`demo/` is a separate package so Playwright never becomes a dependency of `web/` or the repository root.
