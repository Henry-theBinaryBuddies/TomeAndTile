# seeds/demo-campaign.json

A `Snapshot` for the issue #159 demo campaign: the five Adventurer's Anvil party
members from `anvil/*.json` (`creatureId`s `creature-aldric`, `creature-borin`,
`creature-bronna`, `creature-kael`, `creature-mordecai`), each copied unchanged
and linked to a token controlled by `mock-player`, on one scene (`scene-demo`).

Each party copy still matches its `anvil/` source exactly except for the added
`creatureId` -- checked by hand against the source files when this seed was
built (no Rust toolchain was available in that session to add the usual
`contracts/rust/tests/seeds.rs`-style check; see the open items below).

## Open items (not yet in this seed)

- **Map:** the scene has no `background` asset and is named "Demo encounter
  (map pending, see seed README)" as a placeholder. Needs a real map image
  (Scenic Sorcerer or another licence that allows use), its credit/licence
  recorded here once chosen, and the grid's `cellSize`/`offset` fitted to it.
  Asked on issue #159 for a source; nothing fabricated in its place.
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

Map: TBD.
