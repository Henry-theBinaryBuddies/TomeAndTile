# Architecture decision records

One file per group of related decisions. Each records what was chosen, why, and what was rejected, so nobody (human or Claude) has to re-argue it.

- Status is one of **Accepted**, **Proposed** or **Superseded by NNNN**.
- Accepted ADRs are not edited to change the decision. Write a new ADR that supersedes the old one.
- To challenge a decision, open an issue. Do not work around it in code.

| # | Title | Status |
|---|---|---|
| [0001](0001-platform-and-language.md) | Platform and language | Accepted |
| [0002](0002-repository-and-ownership.md) | Repository, ownership and boundaries | Accepted |
| [0003](0003-contracts.md) | Schema-first Protobuf contracts | Accepted |
| [0004](0004-state-model.md) | Server-authoritative, event-sourced state | Accepted |
| [0005](0005-rules-engine.md) | 5e rules engine and automation | Accepted |
| [0006](0006-dice-and-visibility.md) | Dice, chat and hidden information | Accepted |
| [0007](0007-video-and-voice.md) | Video and voice | Accepted |
| [0008](0008-data-assets-accounts.md) | Persistence, assets, accounts and campaigns | Accepted |
| [0009](0009-extensions-and-license.md) | Extensions, content and license | Accepted |
| [0010](0010-integrations.md) | Integration with the other artifacts | Accepted |
| [0011](0011-client-ui.md) | Client UI, map and token features | Accepted |
| [0012](0012-workflow.md) | Agentic workflow, review and records | Accepted |
| [0013](0013-scope-and-schedule.md) | Class scope and schedule | Accepted |
| [0014](0014-asset-upload.md) | Where asset upload runs | Accepted |
| [0015](0015-cauldron-import.md) | Where the Creature Cauldron import runs | Accepted |
| [0016](0016-per-token-state.md) | Per-token resources and recharge | Accepted |
| [0017](0017-invite-link-sign-in.md) | Invite-link sign-in for the class demo | Accepted |
| [0018](0018-moves-only-on-your-turn.md) | Players move only on their turn during an encounter | Accepted |
| [0019](0019-hidden-combatants.md) | Hidden combatants in the turn order | Accepted |
| [0020](0020-spell-target-limits-and-upcasting.md) | Spell target limits and explicit up-casting | Accepted |
| [0021](0021-walls-block-movement.md) | Walls block token movement (Part A of #220) | Accepted |
