# seeds/demo-campaign.json

A `Snapshot` for the issue #159 demo campaign: the five Adventurer's Anvil party
members from `anvil/*.json` (`creatureId`s `creature-aldric`, `creature-borin`,
`creature-bronna`, `creature-kael`, `creature-mordecai`), each copied unchanged
and linked to a token controlled by `mock-player`, on one scene (`scene-demo`).

Each party copy still matches its `anvil/` source exactly except for the added
`creatureId` -- checked by hand against the source files when this seed was
built (no Rust toolchain was available in that session to add the usual
`contracts/rust/tests/seeds.rs`-style check; see the open items below).

## Map and token art

- **Map:** "The Hollowvale Hexer's ruined chapel", 1680 x 1260 px = 24 x 18 cells at the scene's 70 px per cell, cell (0,0) at the top-left pixel, no grid drawn in. Made with Scenic Sorcerer (the team's map maker). Party start: the west room, cells x 1-4, y 1-9 (the tokens' current positions). Entry passage x 5-8, y 4-6. Nave x 9-18, y 1-9, with rubble perches at (10,1), (16,7) and (17,8). Altar dais x 19-22, y 2-8. Crypt door on the line y = 12 at x 13-14, crypt x 11-16, y 12-16, arcane circle at (13-15, 13-15) for the hidden monster.
- **Party tokens:** one round 512 px portrait per party member, made with Effigy Engine (the team's bust designer).
- **Files:** in `demo-assets/`, each named `<sha-256>.png`, which is its `assetId`. The seed names them by `assetId` only; copy the folder's files into `TT_ASSET_DIR` and the server fills in their links at start-up. Without the files the map and portraits are simply blank.

## Open items (not yet in this seed)

- **Monsters:** none yet. The issue asks for two or three converted from
  Creature Cauldron files (`integrations/cauldron-import/tests/samples/`)
  through the real `tt-cauldron-import` importer, with one hidden
  (`Token.hidden`) for the GM to reveal. Converting them by hand without
  running the importer would mean guessing field values the importer itself
  is supposed to produce and validate -- against `integrations/CLAUDE.md`'s
  "never guess a missing field" rule -- so this needs an actual `cargo run`
  against the importer, which this session didn't have.
- **Story:** no description note yet; add one once the map and monsters are
  in, so it can reference both.
- **Seed test:** `contracts/rust/tests/` is @Henry-theBinaryBuddies's area
  (see root `CLAUDE.md`); a `seeds.rs`-style test for this file should be
  added there, by him or with his sign-off.

## Credits

Party members: see `anvil/*.json` and `contracts/fixtures/README.md` for their
SRD 5.1 attribution (`adventurers-anvil` provenance, unchanged here).

Map: made by the Tome & Tile team with Scenic Sorcerer. Its props are from the Tom Cartos Open License Asset Bundle (https://www.tomcartos.com/), used under Tom's Open Map License: https://www.tomcartos.com/toms-open-map-license. The stamps were only shrunk and saved as WebP, never recoloured or edited. Floors, walls and doors are drawn by Scenic Sorcerer's own code.

Party tokens: made by the Tome & Tile team with Effigy Engine.
