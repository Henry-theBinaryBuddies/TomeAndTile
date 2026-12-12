// Choosing targets for an ability, and the intent that comes out of it. Pure logic: it holds
// the picks and builds the request. Range and permissions are the server's business (ADR 0005).
// Picks are capped at the ability's target limit at the level it is cast at (ADR 0020), worked
// out as the server does; the server checks it again, and nothing here blocks a confirm.
import { create } from '@bufbuild/protobuf';
import { RollMode, TargetShape, UseAbilityIntentSchema } from '@tomeandtile/contracts';
import type { IntentKind } from '../net';
import { targetLimit, type AbilityView } from './view';

export interface TargetingState {
	abilityId: string;
	abilityName: string;
	shape: TargetShape;
	/** Token ids in the order they were picked. */
	picks: string[];
	mode: RollMode;
	/**
	 * Several attack steps: one pick per step, in order, and the same token may be picked again.
	 * Otherwise a click picks a token or takes the pick back.
	 */
	ordered: boolean;
	/**
	 * How many picks the ability takes: its attack steps (ordered), or its target limit at
	 * `castLevel` (see `targetLimit`). 0 if unknown.
	 */
	limit: number;
	/** `Targeting.max_targets`, kept to work the limit out again when `castLevel` changes. */
	maxTargets: number;
	/** The spell's level; 0 for anything that is not a levelled spell. */
	spellLevel: number;
	extraTargetsPerSlotLevel: number;
	/** The level it is cast at unless another is chosen; 0 for anything that is not a levelled spell. */
	ownLevel: number;
	/** The level chosen in "Cast at level". Starts at `ownLevel`, so up-casting is never automatic. */
	castLevel: number;
	/** What "Cast at level" offers; empty when the choice is not shown (see `AbilityView.levelChoices`). */
	levelChoices: number[];
}

export function startTargeting(ability: AbilityView): TargetingState {
	const ordered = ability.attackSteps > 1;
	return {
		abilityId: ability.abilityId,
		abilityName: ability.name,
		shape: ability.shape,
		picks: [],
		mode: RollMode.NORMAL,
		ordered,
		limit: ordered ? ability.attackSteps : targetLimit(ability, ability.ownLevel),
		maxTargets: ability.maxTargets,
		spellLevel: ability.spellLevel,
		extraTargetsPerSlotLevel: ability.extraTargetsPerSlotLevel,
		ownLevel: ability.ownLevel,
		castLevel: ability.ownLevel,
		levelChoices: ability.levelChoices.map((c) => c.level)
	};
}

/** True if this ability picks creatures (a self ability has nothing to pick). */
export function picksTargets(s: TargetingState): boolean {
	return s.shape === TargetShape.CREATURES;
}

/** True when an unordered pick is at its limit, so a click on another token adds nothing. */
export function picksFull(s: TargetingState): boolean {
	return !s.ordered && s.limit > 1 && s.picks.length >= s.limit;
}

/**
 * Click on a token: add it (ordered), or add it / take it back (unordered). Unordered picks stop
 * at the limit: with a limit of 1 a new pick replaces the old one, and at a higher limit a click
 * past it does nothing. The map uses this too.
 */
export function pickToken(s: TargetingState, tokenId: string): TargetingState {
	if (!picksTargets(s)) return s;
	if (s.ordered) return { ...s, picks: [...s.picks, tokenId] };
	if (s.picks.includes(tokenId)) return { ...s, picks: s.picks.filter((id) => id !== tokenId) };
	if (s.limit === 1) return { ...s, picks: [tokenId] };
	if (picksFull(s)) return s;
	return { ...s, picks: [...s.picks, tokenId] };
}

/** Take back the pick at this position. */
export function removePick(s: TargetingState, index: number): TargetingState {
	return { ...s, picks: s.picks.filter((_, i) => i !== index) };
}

export function setMode(s: TargetingState, mode: RollMode): TargetingState {
	return { ...s, mode };
}

/**
 * "Cast at level": the limit follows the level, and a lower limit drops picks from the end. A
 * multiattack keeps one pick per attack step whatever the level.
 */
export function setCastLevel(s: TargetingState, castLevel: number): TargetingState {
	if (s.ordered) return { ...s, castLevel };
	const limit = targetLimit(
		{
			shape: s.shape,
			attackSteps: 1,
			maxTargets: s.maxTargets,
			spellLevel: s.spellLevel,
			extraTargetsPerSlotLevel: s.extraTargetsPerSlotLevel
		},
		castLevel
	);
	const picks = limit > 0 && s.picks.length > limit ? s.picks.slice(0, limit) : s.picks;
	return { ...s, castLevel, limit, picks };
}

/** How many times this token is picked. */
export function pickCount(s: TargetingState, tokenId: string): number {
	return s.picks.filter((id) => id === tokenId).length;
}

/** The one line that says what to pick. */
export function pickHint(s: TargetingState): string {
	if (s.ordered) {
		const each = s.limit > 0 ? `each of the ${s.limit} attacks` : 'each attack';
		return `Pick a target for ${each}, in order. The same target can be picked again.`;
	}
	if (s.limit === 1) return 'Pick a target.';
	if (s.limit > 1) return `Pick up to ${s.limit} targets.`;
	return 'Pick one or more targets.';
}

/**
 * A note, never a block, when the picks do not fit the ability. It says what the server will
 * do: a multi-attack ignores extra picks and does not roll attacks that have no pick
 * (`extra_targets_ignored`, ADR 0005). Unordered picks are capped at the limit, so the last case
 * is only reached if they got past it: a levelled spell is then refused (`over_target_limit`,
 * ADR 0020), and anything else uses every target with a `too_many_targets` warning.
 */
export function limitWarning(s: TargetingState): string {
	const picked = s.picks.length;
	const note = 'You can still confirm; the server decides what happens.';
	if (s.ordered) {
		if (picked > 0 && picked < s.limit) {
			const later = s.limit - picked;
			return `${s.abilityName} has ${s.limit} attacks, and you picked ${picked}. The ${later === 1 ? 'last attack' : `last ${later} attacks`} will not be rolled. ${note}`;
		}
		if (picked > s.limit) {
			return `${s.abilityName} has ${s.limit} attacks, and you picked ${picked}. The extra ${picked - s.limit === 1 ? 'pick is' : 'picks are'} ignored. ${note}`;
		}
		return '';
	}
	if (s.limit <= 0 || picked <= s.limit) return '';
	const targets = `${s.limit} ${s.limit === 1 ? 'target' : 'targets'}`;
	if (s.spellLevel > 0) {
		return `${s.abilityName} allows ${targets} at this level, and you picked ${picked}. The server refuses a spell with more targets than its level allows.`;
	}
	return `${s.abilityName} has ${targets}, and you picked ${picked}. Every target is still used, and the server adds a warning. ${note}`;
}

/** True while the person is still looking at the character the picking started for. */
export function keepTargeting(startedFor: string, shownCreatureId: string): boolean {
	return startedFor === shownCreatureId;
}

/**
 * The request to send. Targets go in pick order. `slotLevel` is sent only when another level
 * than the ability's own was chosen; 0 means its own level.
 */
export function buildUseAbilityKind(sourceTokenId: string, s: TargetingState): IntentKind {
	return {
		case: 'useAbility',
		value: create(UseAbilityIntentSchema, {
			sourceTokenId,
			abilityId: s.abilityId,
			targetTokenIds: picksTargets(s) ? s.picks : [],
			mode: s.mode,
			slotLevel: sentSlotLevel(s)
		})
	};
}

/** The `slot_level` to send: the chosen level when it is not the ability's own, else 0. */
export function sentSlotLevel(s: TargetingState): number {
	return s.castLevel !== s.ownLevel ? s.castLevel : 0;
}
