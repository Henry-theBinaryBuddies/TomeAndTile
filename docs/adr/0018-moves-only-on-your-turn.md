# 0018: Players move only on their turn during an encounter

Status: Accepted (2026-12-07). Amends [0005](0005-rules-engine.md) for token movement only.

## Context

[0005](0005-rules-engine.md) says the engine tracks and warns and never blocks: turn order and movement are tracked, and a violation attaches a warning while the action still goes through. In practice no movement warning was ever built: `move_token` checks only that a player controls a visible token.

In the live check with the team on 2026-12-06, players moved their tokens freely while it was someone else's turn. The project owner decided this must not happen at the table.

## Decision

Decided by the project owner on 2026-12-07 (#208).

### 1. A hard block, for players

- During a running encounter on a token's scene, a player's move of a token that is a combatant is refused unless it is that combatant's turn. The refusal is `IntentRejected` with code `not_your_turn`; nothing is applied.
- A player who controls several combatants moves only the one whose turn it is.
- While a combatant hidden from the player has the turn ([0019](0019-hidden-combatants.md)), no player combatant may move, with the same `not_your_turn`, so the refusal reveals nothing a normal turn would not.
- The GM can always move any token.
- A player's token that is not in the encounter (a familiar, a token created after the start) moves freely. The GM decides who is in the fight by ticking tokens.

### 2. What stays track-and-warn

- Abilities used out of turn still resolve, as [0005](0005-rules-engine.md) says. Only movement is gated.
- Movement distance is not checked (`Combatant.movement_used_feet` stays for warnings only).

### 3. Where it is enforced

- The server enforces it; the mock server mirrors the check for parity (#135), as the one named exception to "no permissions logic in the mock".
- Before the class demo the renderer does not know whose turn it is: a refused drag snaps back and the map shows "Not your turn". Teaching the renderer to refuse the drag itself comes after the class.

## Why

- The table should feel like a table: on someone else's turn your miniature stays put.
- A refusal is clearer than a warning that scrolls past in chat.
- Server-side only keeps one source of truth; a client stricter than the server could lock a player out of their own turn.

## Consequences

- A new refusal code, `not_your_turn`, documented on `MoveTokenIntent`. Older web builds show the generic "The server could not do that (not_your_turn)."
- The demo script gets the GM to press End turn until it is Aldric's turn before John drags him; `SetInitiativeIntent` keeps the turn where it was, so reordering does not help.
- Tests that move player tokens during an encounter must move the current combatant or move as the GM.

## Rejected

- **A warning only (0005 as written):** what the team saw in the live check; it does not stop the move.
- **Blocking abilities too:** not asked for, and it would change the demo's attack scene.
- **Renderer-side refusal before the demo:** needs the renderer to track encounters; more risk than the snap-back for the same result.
