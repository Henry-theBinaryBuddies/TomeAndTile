# Demo script (issue #162)

**Status: DRAFT for Joe, Henry and Adrian to agree on.** Lines marked **[CHECK]** are things nobody has tried yet on the deployed site. Lines marked **[AGREE]** are choices for the three of us. When we agree, delete this line.

## The plan in one table

Target length: **about 15 minutes** [AGREE: the real slot may be shorter].

| Time | Part | Who | What the audience sees |
|---|---|---|---|
| 0:00 | Open | Joe | One sentence on what Tome & Tile is |
| 1:00 | Setup | Joe, Henry, Adrian | Invite sign-in on a laptop and a phone, video on |
| 3:00 | The map | Henry (GM), Joe | The chapel map, the party, moving a token |
| 4:30 | Rolls | Joe | Chat, and the 3D dice |
| 6:00 | An attack | Joe (player), Henry (GM) | Click-to-attack, targeting, the save, damage, the health ring |
| 8:30 | Conditions | Henry | A condition goes on and comes off by hand |
| 10:00 | GM tools | Henry | Undo and Re-roll from a result card |
| 11:00 | Import | Henry | A Creature Cauldron file lands on the map |
| 12:30 | Phone | Adrian | The same table on a phone |
| 13:30 | Close | Joe | What is next after the class |

**Proposed roles** [AGREE]: Joe leads and speaks, and plays Player 1 on a laptop. Henry is the GM. Adrian is Player 2 on a phone, and keeps the video call healthy.

**Who controls what** (the demo seed has three logins since #202):

| Link | Plays |
|---|---|
| Mock GM | everything (Henry) |
| Mock Player | Aldric, Kael, Mordecai (Joe) |
| Mock Player 2 | Borin, Bronna (Adrian) |

Each person uses their **own** link. Two people on one link share one video identity, and the second join kicks the first.

## Before the demo (do these in this order)

Do all of it at least 30 minutes before. The server **resets to the seed whenever it restarts**, so restart it once at the end of the setup, then do not restart it again.

1. **Deploy is current.** The latest `main` is built and deployed. Run the smoke test with the GM invite (`docs/DEPLOYMENT.md`, section 7). All steps say PASS. Run it **off-screen**: it reads the invite from an environment variable, so the link is never printed, but do not paste the link on a shared screen.
2. **Demo campaign is loaded.** `TT_SEED` points at the demo seed, and the six map and portrait pictures are in the asset folder (`docs/DEPLOYMENT.md`, "Use the demo campaign"). If the server printed `the seed names asset ... but it is not in the asset dir`, a picture is missing.
3. **Invites are fresh and private.** Minted with `--seed` for the same seed (three links: GM, Player, Player 2). The old links stopped working when the seed changed. Henry sends each person their new link privately. Nobody pastes a link in a public channel.
4. **Restart the server** so the campaign is at the start: the party in the west room, nothing hurt.
5. **Each person opens their own link once**, to check it works, in the browser they will use on stage. **Keep that tab.** Sign-in lasts per tab, so a new tab on stage is signed out. The app removes `#invite=` from the address bar, but the URL bar before the page loads, the history dropdown, or the chat the link came from can still show it. So sign in **before** you share your screen, and do not open the link from a chat on stage.
6. **Start the encounter now (Henry).** Initiative, then Start an encounter, with the party and the monsters (nine tokens). It is slow to do live, so do it here, after the restart and before the demo. Do not restart the server after this.
7. **Give Aldric the turn (Henry).** In a fight a player moves only the combatant whose turn it is, and during the hidden Seer's turn no player moves at all (ADR 0018, ADR 0019). So Henry presses **End turn** in the Initiative bar until **Aldric Thorne** is marked as the current turn (at most eight presses). Press once, wait for the mark to move (the button is off until the server answers), then press again. Henry's bar lists the Seer too; on its turn the players see no one marked, which is expected, so keep pressing. **Edit order** does not help: the turn stays with whoever has it. After this, nobody presses End turn until the attack is done. (Joe sees End turn too while it is Aldric's turn.)
8. **Video check.** Joe, Henry and Adrian join the call and talk for ten seconds. Then **leave the call**, so the demo shows the join. Allow camera and microphone in the browser now, so no permission box shows up on stage.
9. **Room network check.** Open the site from the room's own network on the stage laptop (`FALLBACK.md`, "Check the room's network before the demo"). If it fails, use a phone hotspot.
10. **Phone check.** Adrian's phone is on **mobile data**, not the room's Wi-Fi, so it shows a real remote player. The page loads, the tabs at the bottom work.
11. **Files ready on the GM laptop:** one Creature Cauldron file that is **not** already on the map. Use `integrations/cauldron-import/tests/samples/monster-stormhide-drake.json` (the Hexer, the Cinderkites and the Seer are already in the seed).
12. **How to play card** (needs #199 to be merged; skip this step until it is). Each person closes it once, before the demo, so it does not cover the map. To show it on purpose, open it from the "How to play" button.
13. **Quiet the screen.** Close other tabs, silence notifications, set the laptop to not sleep, zoom the browser so the back row can read it.
14. **The fallback is ready.** The recorded video is on the laptop, and the local run is tested (`docs/demo/FALLBACK.md`).

## The script

Each part says who talks, what they do, what they say, and what to do if it goes wrong. Short sentences. Say them in your own words.

### 0:00 Open (Joe)

- **Say:** "Tome and Tile is a virtual tabletop that runs in the browser. The server holds the rules, so everyone sees the same table and the dice cannot be faked."
- **Show:** the map, already loaded.
- **If it goes wrong:** see `FALLBACK.md`, "Everything is down".

### 1:00 Setup (Joe, Henry, Adrian)

- **Do:** each person is already signed in from the checklist (their own tab, kept open). Say that sign-in is one private link, with no password. Adrian does the same on the phone.
- **Do not** open a link on stage, and do not show the address bar before sign-in. Sign-in is per tab, so a fresh tab would be signed out.
- **Say:** "Sign-in is one private link per person. It goes to the right role: Henry is the GM, we are players."
- **Do:** everyone joins the video call. Show three tiles.
- **Say:** "Video and voice are in the same page."
- **If sign-in fails for one person:** that person re-opens the link. If it still fails, they carry on as a watcher on another device, and say so. Do not re-mint the invites during the demo: it changes everyone's link.
- **If video fails:** say "Video is optional, the table works without it" and go on. See `FALLBACK.md`, "Video fails".

### 3:00 The map (Henry as GM, Joe)

- **Show:** the chapel map, the party tokens in the west room, the Cinderkites on the rubble, the Hexer at the altar.
- **Check first:** the Initiative bar marks **Aldric Thorne** as the current turn (checklist step 7). If it does not, Henry presses **End turn**, one press at a time, until it does. Only then does Joe drag.
- **Do:** Joe drags Aldric across the room and up to cell (9,2), next to Cinderkite 1 on the rubble at (10,1). (A shorter move leaves the Longsword out of reach, and the attack card says `out_of_range`.) Everyone sees it move.
- **Say:** "Moves are checked by the server. Joe can move his own tokens, Aldric, Kael and Mordecai, and nobody else's. And in a fight, a player moves only the character whose turn it is, like at a real table."
- **Optional:** Joe tries to drag Kael. It snaps back and the map says "Not your turn". That is the rule working.
- **Do:** Henry scrolls to zoom and drags the background to look around.
- **Say (one line):** "The hidden monster is in the crypt. Only the GM can see it, and players cannot, even by looking at the page data."
- **If it goes wrong:** if a token will not move, say "The server turned that move down" and point at the message on the map (it shows for a few seconds). That is the feature. If it says "Not your turn", Henry presses End turn until Aldric is marked, and Joe drags again.

### 4:30 Rolls (Joe)

- **Do:** in Chat, post a line of text. Then open **Roll dice**, type `d20+5`, press **Roll**.
- **Show:** the 3D dice and the result in Chat.
- **Say:** "The server rolls. The 3D dice only show what it rolled."
- **If the 3D dice do not show:** the roll still appears in Chat. Say that, and go on. **[CHECK]** the dice on the deployed site and on the phone.

### 6:00 An attack (Joe as player, Henry as GM)

- **Do:** Aldric is already next to Cinderkite 1 from the map part. Joe opens **Sheet**, picks **Aldric Thorne**, and presses **Longsword**.
- **Do:** he picks Cinderkite 1 as the target: clicks it on the map, or chooses it in the list. He presses **Confirm**.
- **Show:** a result card in Chat: the attack roll, hit or miss, then damage. The Cinderkite's health ring changes.
- **Say:** "The card says what happened in plain words, and every number is the server's."
- **Do (the save):** Adrian casts **Sacred Flame** with **Bronna** on **Cinderkite 1** (a DEX save, 60 feet). Bronna is Adrian's token, at (1,3) in the west room. Cinderkite 1 is about 45 feet away; Cinderkite 2 is about 75 feet away, out of range. The Cinderkite makes the saving throw. It is not Bronna's turn, and that is fine: only moves wait for your turn.
- **If Cinderkite 1 is already down** (the Longsword can drop it): no other monster is in range from where Bronna stands (the Hexer is about 95 feet away). Henry drags **Cinderkite 2** into the nave next to Aldric, for example to (10,3), about 45 feet from Bronna. The GM can move any token at any time. Then Adrian targets Cinderkite 2.
- **Do not** use the Hexer's *Hex Bolt* or the Seer's *Mind Lash* for the save: they are attack rolls, not saves. And do not use the Seer's *Dread Pulse*: it is a real save, but a DC 16, 8d6 cone that would likely drop the party.
- **Show:** the save result on the card, and the health ring on the Cinderkite.
- **If a roll goes strangely:** that is fine to show. Henry uses **Undo** (next part).

### 8:30 Conditions (Henry)

- **Do:** Henry opens a character's **Sheet**, presses **Edit conditions**, and turns a condition on (for example Poisoned). **[CHECK]** the exact steps and wording in rehearsal.
- **Show:** the condition on the sheet and on the token.
- **Do:** Henry turns it off again from **Edit conditions**.
- **Say:** "The GM sets conditions, and everyone sees them at once."
- **Do not** show a timer here. Edit conditions only turns a condition on or off. A timed condition comes from an ability's apply-effect step during an encounter. The seed has one since #212: Mordecai's **Hold Person** paralyzes for 10 rounds, with concentration, on a failed DC 13 WIS save. Running out takes 10 rounds, so we do not show it; if asked, say the timer exists. Do not cast Hold Person on a Cinderkite: they are beasts, and Hold Person affects only humanoids (the engine does not check this). The only humanoid monster in the seed, the Hexer, is about 95 feet from Mordecai, beyond its 60 feet.
- **If it goes wrong:** Henry removes the condition by hand and says so.

### 10:00 GM tools (Henry)

- **Do:** on a result card, Henry presses **Undo**. The card shows as undone and the health goes back.
- **Do:** he presses **Re-roll** on another card.
- **Say:** "A GM can fix a mistake in one click, and everyone sees what was changed."
- **If it goes wrong:** skip Re-roll. Undo alone is enough.

### 11:00 Import (Henry)

- **Do:** Henry opens **Tools** and imports `monster-stormhide-drake.json`. Then he puts the creature on the map.
- **Show:** the new token appears, with a full sheet.
- **Say:** "This is a monster from Creature Cauldron. Our app reads their file, checks it, and makes a sheet."
- **If it fails:** the message says why in plain words. Read it out, then go on. This is a good place to show the safe failure.
- **Do not** import the Hexer, the Cinderkites or the Seer: they are already in the seed.

### 12:30 Phone (Adrian)

- **Do:** hold the phone to the camera or share its screen. Show the tabs at the bottom (Chat, Sheet, Initiative, Video, Tools). Open **Sheet**. The **"Your turn"** strip shows only if it is Adrian's turn, and only once #199 is merged. Do not count on it.
- **Say:** "Same table, same rules, on a phone."
- **If the phone cannot connect:** use the browser's phone view on a laptop (F12, then the device toolbar). Say that is what it is. See `FALLBACK.md`.

### If time allows (any part)

- **Show, one each:** hold a press still on the map for half a second to **ping** a spot, and everyone sees rings in your colour (#218; **[CHECK]** it has not been tried in a browser or on a phone yet). Click your token, then the **arrow keys** or **WASD** move it a cell at a time, with the same turn rule (#217). Mordecai's **Hold Person** asks "Pick a target." and a second pick replaces the first: a spell takes only as many targets as its slot allows (#210). Pick from the list on the sheet, not the map: for example the Hollowvale Hexer, then another name, to show the second pick replacing the first. Press **Cancel** instead of Confirm, or it spends a pact slot.

### 13:30 Close (Joe)

- **Say:** what is next after the class. [AGREE: pick two or three, for example: more of the rules, saving the campaign, layers on the map, drag and drop for images and creature files.]
- **Say:** "Thank you. Questions?"

## Rehearsal log (acceptance: at least one full, timed run over the deployed site before 2026-12-13)

File every problem as an issue. Put the issue number here.

| Run | Date | Who | Total time | Problems found (issue #) |
|---|---|---|---|---|
| 1 | | | | |
| 2 | | | | |

Timing per part (fill in on each run):

| Part | Planned | Run 1 | Run 2 |
|---|---|---|---|
| Open | 1:00 | | |
| Setup | 2:00 | | |
| The map | 1:30 | | |
| Rolls | 1:30 | | |
| An attack | 2:30 | | |
| Conditions | 1:30 | | |
| GM tools | 1:00 | | |
| Import | 1:30 | | |
| Phone | 1:00 | | |
| Close | 1:30 | | |
