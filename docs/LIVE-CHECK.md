# Live check: two or three people on tt.creaturecauldron.com

About 15 minutes. It checks the deployed site the way the demo will use it: real people, different networks, a phone (#157, #160, and the reload half of #126).

## Who

| Person | Link | Device and network |
|---|---|---|
| **GM** (Henry) | Mock GM | Laptop, **on a phone hotspot** (the home network resets HTTPS to this domain) |
| **P1** | Mock Player (Aldric, Kael, Mordecai) | Laptop or phone, on their own network |
| **P2** (optional) | Mock Player 2 (Borin, Bronna) | Phone, **on mobile data**, not Wi-Fi |

## Before you start

- The GM mints the links (`mint-invites`, see `docs/DEPLOYMENT.md`) and sends each person their own link privately. Nobody pastes a link into a group chat, a screen share or this doc.
- Each person opens their link **once**, in the browser they'll test with, and keeps that tab. Sign-in lasts per tab: a new tab is signed out, and the same link in two tabs makes the call kick one of them.
- Everyone is on a voice call or in the same room, so you can say what you see.

## The checks

Tick each one, and note anything odd next to it.

### 1. Sign in
- [ ] Each person opens their link: the chapel map and the party appear, with no password.
- [ ] The address bar no longer shows `#invite=`.
- [ ] **GM** sees the Voidbloom Seer in the crypt (bottom middle). **P1/P2 do not.**

### 2. Moving tokens
- [ ] **P1** drags Aldric a few cells: everyone sees him move.
- [ ] **P1** tries to drag Borin (P2's): Borin stays put and the map pans instead, because a player can't pick up a token they don't control. If there's no P2, try a Cinderkite instead.
- [ ] **P2** drags Bronna: everyone sees it.
- [ ] **GM** moves a Cinderkite: everyone sees it.

### 3. What players can see
- [ ] **P1** opens **Sheet**: Aldric's sheet, with his hit points.
- [ ] **P1** does not see hit points for Borin, Bronna or the monsters, only their health ring.

### 4. Chat and dice
- [ ] **P1** sends a chat line: everyone sees it.
- [ ] **P1** uses **Roll dice** for `1d20`: everyone sees the same result.
- [ ] **GM** rolls with **Hide from players** ticked: GM sees it, **P1/P2 do not**.

### 5. An attack
- [ ] **P1** moves Aldric next to Cinderkite 1 (on the rubble at the top of the nave).
- [ ] **P1**: **Sheet** → Aldric → **Longsword** → tap Cinderkite 1 → **Confirm** (in the Sheet). A result card appears for everyone, and the Cinderkite's health ring changes on a hit. If the card asks for a **Confirm**, whoever it names presses it.
- [ ] **GM** presses **Undo** on that card, then **Yes**: the card says "Undone" and the hit is taken back for everyone.

### 6. An encounter
- [ ] **GM**: **Initiative** → **Start an encounter**, tick the party and the two Cinderkites, then **Start encounter**. Don't use **Select all creatures** and don't tick the Voidbloom Seer: for now, a hidden creature in the fight hides the whole encounter from players. Everyone sees the turn order. Players see exact hit points only for their own characters.
- [ ] Whoever's turn it is presses **End turn**, twice or so: the turn moves on for everyone.
- [ ] **GM**: **End encounter** → **Yes, end it**.

### 7. Video
- [ ] Everyone opens **Video** → **Join call** and allows the microphone, then presses **Turn camera on** and allows the camera (Join call turns on only the microphone). Each person sees a tile for everyone (2 or 3).
- [ ] Each person tries **Turn microphone off** and on again, and the others hear the difference.
- [ ] On the phone, sound plays. If it says **Tap to enable sound**, tap it.

### 8. Reload and drop
- [ ] With a few chat lines showing, **P1** reloads the page: still signed in, and the earlier chat and rolls come back.
- [ ] **P2** turns on airplane mode **on the phone** for about 20 seconds, while **GM** sends a chat line. A "Connection lost" notice appears; when it comes back, a "Back online" notice shows and the GM's line is there. Don't use a laptop for this yet: a laptop's connection survives a short drop without either side noticing, so no notice shows until the server sends a regular heartbeat.
- [ ] Note what video did during the drop: came back by itself, offered to rejoin, or needed **Join call** again. Any of these is fine for now; it's for #200.

### 9. End
- [ ] Everyone presses **Leave call** and closes the tab.

## Afterwards

Post the boxes that failed, and what you saw for each, as a comment on #162. If everything passes:
- #157 (deploy) can close.
- #126 (lost chat on reconnect) can close.
- #160 is Adrian's. Pass him the video results, especially the phone on mobile data.

A server restart resets the table, so the moves and rolls from this check won't carry into the demo.
