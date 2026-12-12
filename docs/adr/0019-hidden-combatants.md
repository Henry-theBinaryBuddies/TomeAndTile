# 0019: Hidden combatants in the turn order

Status: Accepted (2026-12-07). Replaces the all-or-nothing encounter rule from #133.

## Context

Since #133 a non-GM viewer saw an encounter only if every combatant was a visible token. One hidden combatant hid the whole encounter from players: no turn order, no initiative rolls, no End turn. In the live check on 2026-12-06 the GM used "Select all creatures", which ticked the hidden Voidbloom Seer, and both players saw "No combat in progress". The Start dialog even said the turn order was shown to everyone.

The project owner wants a hidden creature to be able to join a fight without players seeing it.

## Decision

Decided by the project owner on 2026-12-07 (#207).

### 1. Each non-GM viewer gets their own copy

- The copy lists only the combatants whose tokens the viewer may see, in the same order, with `Combatant.order` renumbered 0..m-1 so it still equals the list index.
- `Encounter.turn_index` points at the current combatant's place in the copy. While a combatant left out of the copy has the turn, it equals m (one past the end): no listed combatant is current.
- A viewer gets no encounter at all when every combatant is hidden from them.
- An `EncounterUpdated` that would leave a viewer's copy unchanged (the turn passing from one hidden combatant to another, the GM changing a hidden combatant's initiative) is not sent to them; they see a gap in `seq`, as for any GM-only event ([0004](0004-state-model.md)).
- The GM's copy is complete and unchanged.

### 2. Rolls, turns and timers

- Initiative rolls are per token: GM-only for a hidden token, public for a visible one.
- A player cannot end a hidden combatant's turn. While one has the turn, no player combatant may move ([0018](0018-moves-only-on-your-turn.md)).
- `EncounterEnded` reaches a viewer who had a copy (at least one combatant visible to them).
- `ConditionTimer.encounter_id` is blank for a viewer only when every combatant is hidden from them.
- Hidden creatures join only when the encounter starts. Adding one to a running fight would need a new intent and is out of scope.

### 3. What players can still notice (accepted)

While a hidden creature takes its turn, players see no one marked, for as long as that turn lasts. They can tell an unseen turn is happening and roughly where it falls in the order, though not who or what. When a hidden combatant comes first, the round goes up with no one marked. No design avoids this while hidden creatures take real turns in an order everyone watches. The project owner accepted it on 2026-12-07.

## Why

- A hidden ambusher is a normal part of play; the old rule made the turn order useless whenever one was in the fight.
- Per-viewer copies use the filtering the server already does for every event.
- Past-the-end `turn_index` is already read as "nobody's turn" by the deployed web app, so no field changes meaning.

## Consequences

- Server and mock server change together; the parity tests compare their copies.
- The Start dialog's note becomes true: "Players will not see them in the turn order or their initiative rolls. On their turn, players see no one marked."
- Tests that pinned the all-or-nothing rule are rewritten.
- If this is not working by 2026-12-10, the fallback for the demo is the web-only change (Select all skips hidden creatures, honest dialog text) with the Seer kept out of the demo fight.

## Rejected

- **Keeping the marker on the last visible combatant during a hidden turn:** that player would think it is still their turn and be refused.
- **Jumping the marker to the next visible combatant early:** that player would think it is their turn too soon.
- **Delaying the round counter:** it would make condition timers' "rounds left" wrong during the gap.
- **A `turn_hidden` flag in the contract:** past-the-end already says it, and older clients already handle it.
