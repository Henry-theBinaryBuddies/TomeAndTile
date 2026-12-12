# Demo fallback (issue #162)

**Status: DRAFT for Joe, Henry and Adrian to agree on.** Nobody has tried these steps yet. The issue's acceptance needs the video recorded and the steps tried once. Mark each step **tried** with the date when you do.

## The rule

Decide fast and say it out loud. If something fails, spend **at most 30 seconds** on it. Then go to the step below. Never debug on stage.

Who calls it: **Joe** (the leader).

Who fixes the server: **Henry is the GM on stage, so he cannot also fix the server.** Proposed: **Adrian** does server fixes on a laptop with Tailscale, while Joe keeps talking and Henry keeps the table going [AGREE]. The server is reached over Tailscale, not through the tunnel, so this should work from the room's network. **[CHECK]** that in the rehearsal.

Note for that choice: `SCRIPT.md` also has Adrian as Player 2 on the phone (Borin and Bronna, the Sacred Flame save and the phone part), so he cannot fix the server and play at the same time. Whoever fixes the server should not also hold a part of the script.

## What can fail, and what to do

| What failed | What the audience sees | Do this | Time |
|---|---|---|---|
| One feature misbehaves | A wrong or odd result | Say it plainly, use **Undo**, or skip to the next part | 10 s |
| Video fails | No tiles, or the join is refused | Go on without video (below) | 10 s |
| One person cannot sign in | Their page stays empty | They re-open their link. If it still fails, skip their part. Do not re-mint invites. | 20 s |
| The page loads but is blank, or the socket will not connect | A blank page or "connecting" | Check the server and tunnel (below). If it is not back in 30 s, run it locally. | 30 s |
| The room's network blocks the site | The page will not load, or the socket resets | Switch the laptop to a **phone hotspot** and reload. If that fails, run it locally. | 1 min |
| The network is down | Everything stops | Run it locally, or play the video | 1 min |
| Everything is down | Nothing works | Play the recorded video | 20 s |

## Video fails (LiveKit)

- Say: "Video is optional. The table works without it." Carry on with the script. Voice can go on in the room.
- Do not retry the call more than once. A second try is fine if the first failed at once.
- Cause to check afterwards: the three `TT_LIVEKIT_*` values in the server settings, and the browser console (`docs/DEPLOYMENT.md`, section 10).

## The server or the tunnel fails

Adrian, on the server (`docs/DEPLOYMENT.md`, section 10):

1. Is the server up? `curl -s http://127.0.0.1:8788/healthz` should print `ok`.
2. Is the tunnel up? `systemctl status cloudflared --no-pager`
3. Restart only if nothing else works: `sudo systemctl restart tome-and-tile`. **This resets the campaign to the start.** Tell the room: "I restarted the table, so we start the fight again." Henry then starts the encounter again and presses End turn until Aldric has the turn (`SCRIPT.md`, checklist steps 6 and 7).

If it is not back in 30 seconds, go to "Run it locally".

## Check the room's network before the demo

On deploy day one network reset every `creaturecauldron.com` name (#197). So **before the demo**, open the deployed site from the room's own network, on the laptop you will use on stage:

1. Open the site and sign in. The map must load and the chat must connect.
2. Join the video call for ten seconds.
3. If either fails, switch the laptop to a **phone hotspot**, and check again. Use the hotspot on stage. Write the result here: ______

## Run it locally (no internet, no tunnel)

Needs one laptop with the repository, the tools set up (`docs/SETUP-WINDOWS.md`), and a **tested** build. Do this once before the demo and write the date: ______ (**tried**).

1. Open a terminal in the repository folder.
2. Run `play.bat -Demo`. It builds what is stale, starts the server and the web app, and opens the GM and player pages with the demo campaign and its pictures. It also prints a second player address. (It takes a few minutes the first time. Run it the day before so the build is done.)
3. The GM page is `http://localhost:5173/?token=dev:mock-gm` and the player pages are `http://localhost:5173/?token=dev:mock-player` and `http://localhost:5173/?token=dev:mock-player-2`. Open each in its own browser window, side by side, and open the second player in a **private window** so the two do not share a sign-in. These links are for the laptop only: they never work on the real server.
4. Run the script from the top. What changes:
   - Before 3:00, Henry starts the encounter and gives Aldric the turn (`SCRIPT.md`, checklist steps 6 and 7).
   - **Video does not work** without the internet. Skip it, or show the recorded video for that part.
   - **The phone cannot reach `localhost`.** Use the browser's phone view instead (F12, then the device toolbar).
   - There are **two player logins** here, like the real demo: `mock-player` (Aldric, Kael, Mordecai) and `mock-player-2` (Borin, Bronna). Adrian plays the second one in a private window.
5. Close with the same ending.

## Play the recorded video (the last resort)

1. Open the video file from **two places**: the laptop's desktop, and a USB stick. Say: "Our live table is not cooperating, so here is the run-through we recorded."
2. Talk over it, or let the narration play. Pause on the attack and the undo, and say a sentence about each.
3. Take questions live. You can still show a still screenshot of the app.

## Recording the fallback video

Do this once, after the script is agreed and the rehearsal has gone well. It needs the **deployed** site or the local run, with the demo campaign freshly started. Before 3:00, Henry starts the encounter and gives Aldric the turn (`SCRIPT.md`, checklist steps 6 and 7).

- **Tool:** Windows Game Bar (Win + G, then Record) or OBS. Record the screen and the microphone. [AGREE: who records, and whether to narrate live or add narration afterwards.]
- **Setup:** one browser window at full screen, 1080p, notifications off. Record the GM view, and cut to the phone view with a second take if it is hard to show both.
- **Length:** the same as the script, about 15 minutes. Watch the whole video once to check that sound and picture are good.
- **Where it lives:** do **not** commit the video to the repository (it is large). Put it on the laptop, on a USB stick, and in one shared cloud folder. Write the place here: ______
- Date recorded: ______ (**tried**)

## Checklist for acceptance

- [ ] The video is recorded, 15 minutes or so, and plays with sound.
- [ ] The video is on the laptop, a USB stick, and one shared cloud folder.
- [ ] "Run it locally" was tried once on the demo laptop, from a clean start.
- [ ] "The server or the tunnel fails" was tried once (including the restart, and that the campaign resets).
- [ ] "Video fails" was tried once (turn the call off and carry on).
