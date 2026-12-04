# seeds/demo-campaign.json

A `Snapshot` for the issue #159 demo campaign: the five Adventurer's Anvil party
members from `anvil/*.json` (`creatureId`s `creature-aldric`, `creature-borin`,
`creature-bronna`, `creature-kael`, `creature-mordecai`), each copied unchanged
and linked to a token, on one scene (`scene-demo`).

## Members

One GM and two players, so two people can each sign in, join the call and move
only their own characters:

| Member | Role | Controls |
|---|---|---|
| `mock-gm` (Mock GM) | GM | everything |
| `mock-player` (Mock Player) | player | Aldric, Kael, Mordecai |
| `mock-player-2` (Mock Player 2) | player | Borin, Bronna |

`mint-invites --seed` makes one link per member, so three links. Locally,
`play.bat -Demo` prints the dev sign-in URLs; the second player is
`?token=dev:mock-player-2`, opened in a private window.

Each party copy still matches its `anvil/` source exactly except for the added
`creatureId` -- checked by hand against the source files when this seed was
built (no Rust toolchain was available in that session to add the usual
`contracts/rust/tests/seeds.rs`-style check; see the open items below).

## Map and token art

- **Map:** "The Hollowvale Hexer's ruined chapel", 1680 x 1260 px = 24 x 18 cells at the scene's 70 px per cell, cell (0,0) at the top-left pixel, no grid drawn in. Made with Scenic Sorcerer (the team's map maker). Party start: the west room, cells x 1-4, y 1-9 (the tokens' current positions). Entry passage x 5-8, y 4-6. Nave x 9-18, y 1-9, with rubble perches at (10,1), (16,7) and (17,8). Altar dais x 19-22, y 2-8. Crypt door on the line y = 12 at x 13-14, crypt x 11-16, y 12-16, arcane circle at (13-15, 13-15) for the hidden monster.
- **Party tokens:** one round 512 px portrait per party member, made with Effigy Engine (the team's bust designer).
- **Files:** in `demo-assets/`, each named `<sha-256>.png`, which is its `assetId`. The seed names them by `assetId` only; copy the folder's files into `TT_ASSET_DIR` and the server fills in their links at start-up. Without the files the map and portraits are simply blank.

## Monsters

Converted from the Creature Cauldron samples in `integrations/cauldron-import/tests/samples/` by the real `tt-cauldron-import` (with #131's actions), copied unchanged except for the added `creatureId`. The importer's notes (spells whose effects aren't in the export, multiattack resolved by hand, darkvision) are expected.

| Token | Sheet | Where |
|---|---|---|
| `token-hexer` | `creature-hexer` (Hollowvale Hexer) | before the altar, cell (20,5) |
| `token-cinderkite-1`, `token-cinderkite-2` | `creature-cinderkite` (one sheet, two tokens) | on the rubble at (10,1) and (16,7) |
| `token-voidbloom` | `creature-voidbloom` (Voidbloom Seer, large) | **hidden**, on the crypt's arcane circle, for the GM to reveal |

## Tests

`crates/server/tests/demo_seed.rs` checks that the party matches `anvil/`, that the monsters are exactly the importer's output (re-run the importer if it changes), that every sheet passes the server's import checks, that tokens are linked and on the map, that only the Seer is hidden, and that every picture is in `demo-assets/` under its own hash. It lives with the server because it needs the importer and the server's checks.

## Open items (not yet in this seed)

- **Story:** no description note yet; the demo script (#162) can follow the map: the party enters from the west, the Cinderkites harry them in the nave, the Hexer holds the altar, and the Seer waits below.

## Credits

Party members: see `anvil/*.json` and `contracts/fixtures/README.md` for their
SRD 5.1 attribution (`adventurers-anvil` provenance, unchanged here).

Map: made by the Tome & Tile team with Scenic Sorcerer. Its props are from the Tom Cartos Open License Asset Bundle (https://www.tomcartos.com/), used under Tom's Open Map License: https://www.tomcartos.com/toms-open-map-license. The stamps were only shrunk and saved as WebP, never recoloured or edited. Floors, walls and doors are drawn by Scenic Sorcerer's own code.

Party tokens: made by the Tome & Tile team with Effigy Engine.
