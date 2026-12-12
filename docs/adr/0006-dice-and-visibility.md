# 0006: Dice, chat and hidden information

Status: Accepted (2026-11-12)

## Decision

### Dice
- The server rolls every die. A client can ask for a roll; it can never supply a result.
- Full dice notation is supported (`2d20kh1+5`, `8d6`, exploding and reroll rules), with one-click advantage and disadvantage on sheet rolls.
- The client plays a 3D dice animation that lands on the server's result.
- The animation uses the dice-box library family (`@3d-dice/dice-box`, MIT), already used on the portfolio site (decided 2026-11-12). It lives in `web/` behind a small interface, the same way `web/media` wraps its video library, and is Milestone 4 work.
- Open point, to settle before Milestone 4: the animation must show the server's numbers, never its own. `@3d-dice/dice-box` decides results with its physics; its sibling `@3d-dice/dice-box-threejs` documents notation that pins each die's face (`2d6@4,2`). Check whether the main package can do the same; if not, use the sibling. If neither lands reliably, the roll card's numbers are authoritative and the animation is decoration.
- Each roll is a roll card in chat showing every die, every modifier and its source, with GM buttons to re-roll, halve or undo.

### Roll visibility
- **Player rolls are always public.** Everyone at the table sees them, so the table polices itself.
- **Only the GM can hide a roll.** The roll-visibility field on a roll request is honoured only when the sender has the GM role; the server forces every other roll to public.
- Private text whispers are not in scope.

### Hidden information
- The GM configures what players see about creatures they do not control. The default is health states only ("Healthy", "Bloodied", "Near death"), never numbers and never the stat block.
- The GM can reveal exact HP, AC or the whole sheet per creature.
- Filtering happens on the server. Hidden data is never sent to a browser that may not see it.

## Why

- Server rolls and server filtering are the only defences that survive someone opening the browser's developer tools.
- Public player rolls were chosen over private rolls deliberately, to discourage cheating.

## Rejected

- **Player private rolls and whispers:** against the communal-policing goal.
- **Client-side hiding:** trivially bypassed.
- **A roll-audit screen:** not wanted. Rolls are still in the event log because undo needs them.

## Result cards follow "never the stat block" (2026-11-27)

The project owner decided that "never the stat block" covers result cards. For a viewer who cannot see a creature's sheet, `ResolutionUpdated` (and public `DiceRolled`) is redacted: rolls made by that creature keep the total, critical and fumble flags and labels but lose dice, modifiers and notation (the total plus the die would give the modifier away); a target's `damage` list (applied against rolled, which reveals resistances) is dropped, while `damage_rolls` stay; and the warnings `too_many_targets`, `out_of_range`, `ability_recharging`, `not_enough_resource` and `condition_immune` are removed when they would describe a sheet the viewer cannot see. Also hidden from non-GM viewers: the source and encounter of condition timers when they are hidden, and `condition_immune` on token updates. The GM's copy is complete. Details: `crates/server/README.md`.

## Hidden combatants in the turn order (2026-12-07)

Replaces the all-or-nothing encounter rule of #133; decided by the project owner in #207 and recorded in [0019](0019-hidden-combatants.md). Each non-GM viewer gets their own copy of an encounter: only the combatants whose tokens they may see, in the same order, with `order` renumbered, and `turn_index` one past the end while a hidden combatant has the turn. They get no encounter when every combatant is hidden. An `EncounterUpdated` that leaves their copy unchanged is not sent to them. A hidden combatant's initiative roll is GM-only and every other one is public. `EncounterEnded` reaches a viewer who had a copy, and a condition timer's `encounter_id` is blanked only when every combatant is hidden.

Accepted residue: while a hidden combatant takes its turn, players see no one marked, so they can tell an unseen turn is happening and roughly where it falls; a timer that ends between two hidden turns still updates the visible token it was on; and the withheld events leave gaps in `seq` ([0004](0004-state-model.md)), one per hidden combatant inside the batch of initiative rolls.

## Dice animation library (2026-12-01)

The open point above is settled: **`@3d-dice/dice-box-threejs` 0.0.12 (MIT)**, not `@3d-dice/dice-box`.

- **Why not `@3d-dice/dice-box` 1.1.4:** it has no way to name a face. Its `roll()` takes only `qty` and `sides`, throws the die with its physics and reads the result from the way the mesh comes to rest. There is no `@` notation and no option for a forced value, so it cannot show the server's number.
- **Why the sibling:** its notation accepts `2d6@4,2`. After the throw is simulated it swaps the face labels on the die so the chosen number is the one on top. The landing is therefore the server's number by construction, not by luck. It supports d4, d6, d8, d10, d12, d20 and the percentile pair.
- **Percentile:** a server d100 is thrown as the library's tens die (faces 10 to 90 and 00) and a ones die (1 to 9 and 0). 37 is 30 and 7, 40 is 40 and 0, 5 is 00 and 5, 100 is 00 and 0.
- **Dropped dice:** the library has no dimming, so the wrapper fades the dropped die's materials after spawning it. Advantage and disadvantage show both d20s, the dropped one see-through.
- **Limits:** at most 12 dice are thrown at once, kept dice first. A die with a side count the library does not draw (a d3, say) is left out. The roll card is always complete and always the authority.
- **Checked 2026-12-01 in a browser:** every face of d6, d8, d10, d12 and d20, and percentile values 1, 5, 10, 37, 40, 99 and 100, landed on the requested number (the library's own result matched each time), and a mixed throw matched apart from the d4 report described next. Rolls made from the chat panel (2d6+3, advantage, d100) matched their cards. One known fault in the library: for a d4 it re-labels the die correctly but reports a stale, random result. The wrapper never reads the library's result, and re-reading the d4's landed face from the die itself gave the requested number 8 times out of 8, so the d4 shows the right number even though the library's own report would not.
- **Assets:** plain coloured dice need no texture, sound, worker or wasm file, so the build copies nothing extra and the content security policy is unchanged. Textures and sounds in the package are not used.
- **Packaging:** it is imported only in `web/src/lib/dice3d/library.ts` by a dynamic `import()`, so it is a separate chunk. `tools/check-deps.sh` enforces both rules. Its licence is in `LICENSES.md`.
