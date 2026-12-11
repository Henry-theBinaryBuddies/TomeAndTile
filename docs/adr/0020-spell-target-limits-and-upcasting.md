# 0020: Spell target limits and explicit up-casting

Status: Accepted (2026-12-07). Amends [0005](0005-rules-engine.md) for levelled spells.

## Context

[0005](0005-rules-engine.md) makes target counts and missing resources warnings: the ability still resolves. In the live check on 2026-12-06, Hold Person let a player pick several targets while the sheet said "Up to 1 target". Every extra target was resolved for the same single slot: in a test, Magic Missile on three targets did full damage to each for one 1st-level slot. Nothing modelled casting a spell with a higher-level slot.

The project owner decided that a player may not pick more targets than a spell allows unless they choose to up-cast it, and that up-casting must check they actually have the slot.

## Decision

Decided by the project owner on 2026-12-07 (#210).

### 1. Levelled spells carry their level

- `Ability.spell_level`: 1 to 9 for a levelled spell, 0 for anything else.
- `Targeting.extra_targets_per_slot_level`: how many more creatures for each level above `spell_level` (Hold Person: 1).
- `UseAbilityIntent.slot_level`: the level to cast at. 0 means the level of the slot `resource_key` names.

### 2. Refusals, not warnings, for levelled spells

- **Target limit:** `max_targets + extra_targets_per_slot_level x (cast level - spell_level)`, when `max_targets` is not 0. A levelled spell that lists more targets than that is refused with `over_target_limit`. Multiattack abilities keep their rule (extra entries ignored).
- **Slots:** a levelled spell needs an unused `spell_slot_<n>` or `pact_slot_<n>` of the level it is cast at, also at its own level. Otherwise it is refused with `bad_slot_level`, as is a `slot_level` below `spell_level`, above 9, or set on a non-spell. The chosen slot is spent instead of `resource_key`.
- **The GM is not exempt.**
- Everything else keeps 0005's track-and-warn: weapons, features, non-slot resources, range.

### 3. The sheet makes up-casting a choice

The web app caps target picks at the current limit, shows one clear hint ("Pick a target." or "Pick up to N targets."), and offers "Cast at level" only when more than one slot level is available. Choosing a higher level raises the limit and spends that slot.

## Why

- Free extra targets were an exploit, not a house rule.
- A refusal tells the player before anything is rolled; a warning after the fact cannot be taken back cleanly.
- Making up-casting explicit matches how it is played at a table: you say which slot you spend.

## Consequences

- Two new refusal codes in the contract; the warnings `too_many_targets` and `not_enough_resource` no longer apply to levelled spells.
- The party data (Adventurer's Anvil exports and the demo seed, kept identical) needs spell levels; Charm Person cast from a 2nd-level pact slot then allows 2 targets, as the SRD says.
- Nothing in the demo party can up-cast today (Mordecai's pact slots are all 2nd level), so the visible change for the demo is the cap and the clear hint.
- Up-cast damage and healing scaling (extra dice per level) is not modelled yet.

## Rejected

- **Ignoring extra targets silently:** the player would not learn why a target was skipped.
- **A GM exemption for house rules:** not wanted; the GM can edit hit points and conditions directly.
- **Keeping slot shortages as warnings:** contradicts "check they actually have the slot".
