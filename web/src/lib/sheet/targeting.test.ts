import { describe, expect, it } from 'vitest';
import { RollMode, TargetShape } from '@tomeandtile/contracts';
import {
	buildUseAbilityKind,
	keepTargeting,
	limitWarning,
	pickCount,
	pickHint,
	pickToken,
	picksFull,
	picksTargets,
	removePick,
	setCastLevel,
	setMode,
	startTargeting
} from './targeting';
import type { AbilityView, LevelChoice } from './view';

const ability = (over: Partial<AbilityView> = {}): AbilityView => ({
	abilityId: 'longsword',
	name: 'Longsword',
	description: '',
	cost: 1,
	kind: 'usable',
	note: '',
	rangeText: '5 ft',
	targetText: 'Up to 1 target',
	resourceText: '',
	spendText: '',
	stepLines: [],
	shape: TargetShape.CREATURES,
	attackSteps: 1,
	maxTargets: 1,
	spellLevel: 0,
	extraTargetsPerSlotLevel: 0,
	ownLevel: 0,
	castLevels: [],
	levelChoices: [],
	recharging: false,
	...over
});

// Mordecai's Hold Person as the data PR of #210 sets it: spell level 2, 1 target, +1 per level,
// cast from his 2nd-level pact slots.
const holdPerson = (over: Partial<AbilityView> = {}) =>
	ability({
		abilityId: 'spell-hold-person',
		name: 'Hold Person',
		targetText: 'Up to 1 target',
		maxTargets: 1,
		spellLevel: 2,
		extraTargetsPerSlotLevel: 1,
		ownLevel: 2,
		castLevels: [2],
		...over
	});

const choices = (...levels: number[]): LevelChoice[] => levels.map((level) => ({ level, spendText: '' }));

describe('picking targets for one attack', () => {
	it('picks a token, and takes the pick back on a second click', () => {
		let s = startTargeting(ability());
		s = pickToken(s, 'gob');
		expect(s.picks).toEqual(['gob']);
		s = pickToken(s, 'gob');
		expect(s.picks).toEqual([]);
	});

	it('with a limit of 1, a new pick replaces the old one (Hold Person)', () => {
		let s = startTargeting(holdPerson());
		expect(s.limit).toBe(1);
		s = pickToken(s, 'a');
		s = pickToken(s, 'b');
		expect(s.picks).toEqual(['b']);
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.targetTokenIds).toEqual(['b']);
	});

	it('at a limit above 1, a click past it adds nothing', () => {
		let s = startTargeting(ability({ maxTargets: 3 }));
		for (const id of ['c', 'a', 'b']) s = pickToken(s, id);
		expect(picksFull(s)).toBe(true);
		s = pickToken(s, 'd');
		expect(s.picks).toEqual(['c', 'a', 'b']);
		// A picked token can still be taken back, and then another added.
		s = pickToken(pickToken(s, 'a'), 'd');
		expect(s.picks).toEqual(['c', 'b', 'd']);
	});

	it('allows any number of picks when the ability states no limit', () => {
		let s = startTargeting(ability({ maxTargets: 0 }));
		for (const id of ['c', 'a', 'b', 'd']) s = pickToken(s, id);
		expect(s.picks).toEqual(['c', 'a', 'b', 'd']);
		expect(picksFull(s)).toBe(false);
	});

	it('warns without "normally" if picks ever got past the limit, and still builds the request', () => {
		const s = { ...startTargeting(ability()), picks: ['a', 'b'] };
		expect(limitWarning(s)).toBe(
			'Longsword has 1 target, and you picked 2. Every target is still used, and the server adds a warning. You can still confirm; the server decides what happens.'
		);
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.targetTokenIds).toEqual(['a', 'b']);
	});

	it('says a levelled spell past its limit is refused (ADR 0020)', () => {
		const s = { ...startTargeting(holdPerson()), picks: ['a', 'b'] };
		expect(limitWarning(s)).toBe(
			'Hold Person allows 1 target at this level, and you picked 2. The server refuses a spell with more targets than its level allows.'
		);
	});

	it('does not warn at or under the limit', () => {
		let s = startTargeting(ability());
		expect(limitWarning(s)).toBe('');
		s = pickToken(s, 'a');
		expect(limitWarning(s)).toBe('');
	});

	it('does not warn when the ability states no limit', () => {
		let s = startTargeting(ability({ maxTargets: 0 }));
		for (const id of ['a', 'b', 'c']) s = pickToken(s, id);
		expect(limitWarning(s)).toBe('');
	});

	it('can be confirmed with no targets (the server decides)', () => {
		const kind = buildUseAbilityKind('t1', startTargeting(ability()));
		expect(kind.case === 'useAbility' && kind.value.targetTokenIds).toEqual([]);
	});
});

describe('picking targets for a multi-attack', () => {
	const multi = () => startTargeting(ability({ name: 'Multiattack', attackSteps: 2 }));

	it('takes one pick per click, in order, and allows the same token again', () => {
		let s = multi();
		expect(s.ordered).toBe(true);
		s = pickToken(pickToken(s, 'gob'), 'gob');
		expect(s.picks).toEqual(['gob', 'gob']);
		expect(pickCount(s, 'gob')).toBe(2);
	});

	it('removes the pick at a position', () => {
		let s = multi();
		s = pickToken(pickToken(pickToken(s, 'a'), 'b'), 'c');
		s = removePick(s, 1);
		expect(s.picks).toEqual(['a', 'c']);
	});

	it('warns about more picks than attacks, without blocking', () => {
		let s = multi();
		for (const id of ['a', 'b', 'c']) s = pickToken(s, id);
		expect(limitWarning(s)).toContain('has 2 attacks, and you picked 3');
		expect(buildUseAbilityKind('t1', s).case).toBe('useAbility');
	});
});

describe('mode and the request', () => {
	it('sends the source token, ability, targets in pick order and the chosen mode', () => {
		let s = startTargeting(ability({ maxTargets: 2 }));
		s = pickToken(pickToken(s, 'x'), 'y');
		s = setMode(s, RollMode.ADVANTAGE);
		const kind = buildUseAbilityKind('token-brannoch', s);
		expect(kind.case).toBe('useAbility');
		if (kind.case !== 'useAbility') return;
		expect(kind.value.sourceTokenId).toBe('token-brannoch');
		expect(kind.value.abilityId).toBe('longsword');
		expect(kind.value.targetTokenIds).toEqual(['x', 'y']);
		expect(kind.value.mode).toBe(RollMode.ADVANTAGE);
		// Cast at its own level: no slot level is sent.
		expect(kind.value.slotLevel).toBe(0);
	});

	it('starts in normal mode and can be set to disadvantage', () => {
		const s = startTargeting(ability());
		expect(s.mode).toBe(RollMode.NORMAL);
		expect(setMode(s, RollMode.DISADVANTAGE).mode).toBe(RollMode.DISADVANTAGE);
	});

	it('uses a self ability on itself: no targets can be picked or sent', () => {
		let s = startTargeting(ability({ shape: TargetShape.SELF, maxTargets: 0 }));
		expect(picksTargets(s)).toBe(false);
		s = pickToken(s, 'gob');
		expect(s.picks).toEqual([]);
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.targetTokenIds).toEqual([]);
	});
});

describe('warnings say what the server will do', () => {
	const multi = (attacks: number) => startTargeting(ability({ name: 'Multiattack', attackSteps: attacks }));

	it('multi-attack with too few picks: the later attacks will not be rolled', () => {
		const s = pickToken(multi(3), 'a');
		expect(limitWarning(s)).toBe(
			'Multiattack has 3 attacks, and you picked 1. The last 2 attacks will not be rolled. You can still confirm; the server decides what happens.'
		);
		expect(limitWarning(pickToken(pickToken(multi(3), 'a'), 'b'))).toContain('The last attack will not be rolled.');
	});

	it('multi-attack with no picks yet says nothing extra (the hint already asks for picks)', () => {
		expect(limitWarning(multi(2))).toBe('');
	});

	it('multi-attack with the right number of picks says nothing', () => {
		expect(limitWarning(pickToken(pickToken(multi(2), 'a'), 'a'))).toBe('');
	});

	it('multi-attack with too many picks: the extra ones are ignored', () => {
		let s = multi(2);
		for (const id of ['a', 'b', 'c']) s = pickToken(s, id);
		expect(limitWarning(s)).toBe(
			'Multiattack has 2 attacks, and you picked 3. The extra pick is ignored. You can still confirm; the server decides what happens.'
		);
		s = pickToken(s, 'd');
		expect(limitWarning(s)).toContain('The extra picks are ignored.');
	});

	it('one attack: picks stop at the limit, so there is nothing to warn about', () => {
		let s = startTargeting(ability({ maxTargets: 2 }));
		for (const id of ['a', 'b', 'c']) s = pickToken(s, id);
		expect(s.picks).toEqual(['a', 'b']);
		expect(limitWarning(s)).toBe('');
	});

	it('never blocks a confirm for any of these', () => {
		const s = pickToken(multi(3), 'a');
		expect(buildUseAbilityKind('t1', s).case).toBe('useAbility');
	});
});

describe('the hint', () => {
	it('reads "Pick a target." for Hold Person, never the old two-part text', () => {
		const hint = pickHint(startTargeting(holdPerson()));
		expect(hint).toBe('Pick a target.');
		expect(hint).not.toContain('Pick one or more targets. Up to 1 target.');
	});

	it('says how many at a limit above 1, and "one or more" when the limit is unknown', () => {
		expect(pickHint(startTargeting(ability({ maxTargets: 3 })))).toBe('Pick up to 3 targets.');
		expect(pickHint(startTargeting(ability({ maxTargets: 0 })))).toBe('Pick one or more targets.');
	});

	it('asks a multi-attack for one target per attack, in order', () => {
		expect(pickHint(startTargeting(ability({ attackSteps: 3 })))).toBe(
			'Pick a target for each of the 3 attacks, in order. The same target can be picked again.'
		);
	});

	it('follows the chosen cast level', () => {
		const s = setCastLevel(startTargeting(holdPerson({ castLevels: [2, 3], levelChoices: choices(2, 3) })), 3);
		expect(pickHint(s)).toBe('Pick up to 2 targets.');
	});
});

describe('cast at level (ADR 0020)', () => {
	// A 1st-level spell with +1 target per level, on a token with 1st- and 2nd-level slots left.
	const charm = () =>
		ability({
			abilityId: 'spell-charm-person',
			name: 'Charm Person',
			maxTargets: 1,
			spellLevel: 1,
			extraTargetsPerSlotLevel: 1,
			ownLevel: 1,
			castLevels: [1, 2],
			levelChoices: choices(1, 2)
		});

	it('starts at the ability\'s own level, so up-casting is never automatic', () => {
		const s = startTargeting(charm());
		expect(s.castLevel).toBe(1);
		expect(s.limit).toBe(1);
		expect(s.levelChoices).toEqual([1, 2]);
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.slotLevel).toBe(0);
	});

	it('cast at level 2: the limit is 2, and slot level 2 is sent', () => {
		let s = setCastLevel(startTargeting(charm()), 2);
		expect(s.limit).toBe(2);
		for (const id of ['a', 'b', 'c']) s = pickToken(s, id);
		expect(s.picks).toEqual(['a', 'b']);
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.slotLevel).toBe(2);
		expect(kind.case === 'useAbility' && kind.value.targetTokenIds).toEqual(['a', 'b']);
	});

	it('lowering the level drops picks from the end', () => {
		let s = setCastLevel(startTargeting(charm()), 2);
		s = pickToken(pickToken(s, 'a'), 'b');
		s = setCastLevel(s, 1);
		expect(s.limit).toBe(1);
		expect(s.picks).toEqual(['a']);
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.slotLevel).toBe(0);
	});

	it('Charm Person cast from a 2nd-level pact slot takes 2 targets with no choice to make', () => {
		let s = startTargeting(ability({ ...charm(), ownLevel: 2, castLevels: [2], levelChoices: [] }));
		expect(s.limit).toBe(2);
		expect(s.levelChoices).toEqual([]);
		s = pickToken(pickToken(s, 'a'), 'b');
		expect(s.picks).toEqual(['a', 'b']);
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.slotLevel).toBe(0);
	});

	it('a multi-attack keeps one pick per attack whatever the level', () => {
		const s = setCastLevel(startTargeting(ability({ attackSteps: 3, maxTargets: 3, spellLevel: 2, ownLevel: 2 })), 3);
		expect(s.limit).toBe(3);
		expect(s.castLevel).toBe(3);
	});
});

describe('Scorching Ray (multiattack) is untouched', () => {
	it('still takes 3 ordered picks, allows the same token again, and ignores extras', () => {
		let s = startTargeting(
			ability({ abilityId: 'spell-scorching-ray', name: 'Scorching Ray', attackSteps: 3, maxTargets: 3, targetText: '3 attacks, one target each' })
		);
		expect(s.ordered).toBe(true);
		expect(s.limit).toBe(3);
		for (const id of ['a', 'a', 'b', 'c']) s = pickToken(s, id);
		expect(s.picks).toEqual(['a', 'a', 'b', 'c']);
		expect(limitWarning(s)).toContain('The extra pick is ignored.');
		const kind = buildUseAbilityKind('t1', s);
		expect(kind.case === 'useAbility' && kind.value.slotLevel).toBe(0);
	});
});

describe('keeping targeting open', () => {
	it('keeps it while the same character is shown, so an unrelated update does not end it', () => {
		expect(keepTargeting('creature-brannoch', 'creature-brannoch')).toBe(true);
	});

	it('ends it when another character is shown, or none', () => {
		expect(keepTargeting('creature-brannoch', 'creature-tamsin')).toBe(false);
		expect(keepTargeting('creature-brannoch', '')).toBe(false);
	});
});
