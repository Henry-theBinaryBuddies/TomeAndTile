import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
	ConditionTimerSchema,
	CreatureSchema,
	Role,
	SetConditionsIntentSchema,
	TokenSchema
} from '@tomeandtile/contracts';
import {
	CONDITIONS_UNKNOWN,
	buildSetConditionsKind,
	canEditConditions,
	closesEditor,
	conditionChanges,
	conditionDiff,
	conditionLabel,
	conditionList,
	editorOptions,
	immuneNote,
	immunityList,
	shortList,
	roundOf,
	timerText,
	toggleCondition
} from './view';
import { conditionName } from './names';

const token = (conditions: string[], name = 'Goblin') =>
	create(TokenSchema, { tokenId: 't1', name, conditions });
const creature = (over: Parameters<typeof create<typeof CreatureSchema>>[1] = {}) =>
	create(CreatureSchema, { creatureId: 'c1', name: 'Goblin', ...over });

describe('conditionList', () => {
	it('shows the token conditions by name', () => {
		const l = conditionList(token(['prone', 'poisoned']));
		expect(l.known).toBe(true);
		expect(l.text).toBe('Prone, Poisoned');
	});

	it('shows None for a token sent without conditions, even if the creature lists some', () => {
		const l = conditionList(token([]), creature({ conditions: ['prone'] }));
		expect(l.text).toBe('None');
		expect(l.items).toEqual([]);
	});

	it('falls back to the creature when there is no token', () => {
		expect(conditionList(undefined, creature({ conditions: ['blinded'] })).text).toBe('Blinded');
		expect(conditionList(undefined, creature()).text).toBe('None');
	});

	it('says "Conditions unknown" with no token and no creature', () => {
		const l = conditionList(undefined, undefined);
		expect(l.known).toBe(false);
		expect(l.text).toBe(CONDITIONS_UNKNOWN);
	});

	it('keeps an unknown id as sent', () => {
		expect(conditionList(token(['bless', 'x'])).text).toBe('bless, x');
	});
});

describe('immunityList and shortList', () => {
	it('lists immunities apart, by name', () => {
		const names = immunityList(creature({ conditionImmunities: ['prone', 'charmed'] })).map((i) => i.name);
		expect(names).toEqual(['Prone', 'Charmed']);
		expect(immunityList(undefined)).toEqual([]);
	});

	it('shortens a long list and keeps the full list', () => {
		const items = ['prone', 'blinded', 'stunned', 'bless'].map(conditionName);
		const s = shortList(items);
		expect(s.shown.map((i) => i.name)).toEqual(['Prone', 'Blinded']);
		expect(s.hidden).toBe(2);
		expect(s.full).toBe('Prone, Blinded, Stunned, bless');
	});

	it('does not shorten a short list', () => {
		const s = shortList(['prone'].map(conditionName));
		expect(s.hidden).toBe(0);
	});
});

describe('conditionChanges', () => {
	it('says what was added and removed, once each', () => {
		const before = { t1: token(['prone']) };
		const after = { t1: token(['poisoned']) };
		expect(conditionChanges(before, after)).toEqual([
			'Goblin is now Poisoned',
			'Goblin is no longer Prone'
		]);
	});

	it('says nothing when nothing changed or the token is new', () => {
		expect(conditionChanges({ t1: token(['prone']) }, { t1: token(['prone']) })).toEqual([]);
		expect(conditionChanges({}, { t1: token(['prone']) })).toEqual([]);
	});

	it('uses Unknown for an unnamed token', () => {
		expect(conditionChanges({ t1: token([], '') }, { t1: token(['prone'], '') })).toEqual([
			'Unknown is now Prone'
		]);
	});
});

describe('the GM editor', () => {
	it('offers every SRD condition and any other id the token has', () => {
		const ids = editorOptions(['prone', 'bless']).map((o) => o.id);
		expect(ids).toContain('blinded');
		expect(ids).toContain('unconscious');
		expect(ids).toContain('bless');
		expect(ids.filter((i) => i === 'prone')).toHaveLength(1);
		expect(ids).toHaveLength(16);
	});

	it('toggles an id on and off', () => {
		expect(toggleCondition(['prone'], 'blinded')).toEqual(['prone', 'blinded']);
		expect(toggleCondition(['prone', 'blinded'], 'prone')).toEqual(['blinded']);
	});

	it('works out ids to add and to remove', () => {
		expect(conditionDiff(['prone', 'bless'], ['prone', 'blinded'])).toEqual({
			add: ['blinded'],
			remove: ['bless']
		});
	});

	it('builds one SetConditionsIntent with the adds and removes', () => {
		const kind = buildSetConditionsKind('t1', ['prone'], ['blinded'])!;
		expect(kind.case).toBe('setConditions');
		expect(kind.value).toEqual(
			create(SetConditionsIntentSchema, { tokenId: 't1', add: ['blinded'], remove: ['prone'] })
		);
	});

	it('sends nothing when nothing changed', () => {
		expect(buildSetConditionsKind('t1', ['prone'], ['prone'])).toBeNull();
	});

	it('does not send an id that is in both lists', () => {
		const kind = buildSetConditionsKind('t1', ['prone'], ['prone', 'stunned'])!;
		expect(kind.value).toMatchObject({ add: ['stunned'], remove: [] });
	});

	it('notes immunity but does not block the choice', () => {
		const c = creature({ conditionImmunities: ['poisoned'] });
		expect(immuneNote('poisoned', c)).not.toBe('');
		expect(immuneNote('prone', c)).toBe('');
		const kind = buildSetConditionsKind('t1', [], ['poisoned'])!;
		expect(kind.value).toMatchObject({ add: ['poisoned'] });
	});

	it('is for the GM only', () => {
		expect(canEditConditions(Role.GM)).toBe(true);
		expect(canEditConditions(Role.PLAYER)).toBe(false);
		expect(canEditConditions(Role.UNSPECIFIED)).toBe(false);
	});

	it('closes on Esc, but not while composing text', () => {
		expect(closesEditor({ key: 'Escape' })).toBe(true);
		expect(closesEditor({ key: 'Escape', isComposing: true })).toBe(false);
		expect(closesEditor({ key: 'Enter' })).toBe(false);
	});
});

describe('a condition the server repeated', () => {
	it('is shown once, so the list can be keyed by id', () => {
		const l = conditionList(token(['prone', 'prone', 'poisoned']));
		expect(l.items.map((i) => i.id)).toEqual(['prone', 'poisoned']);
		expect(l.text).toBe('Prone, Poisoned');
	});

	it('gets one checkbox in the editor, also for an id that is not an SRD one', () => {
		const ids = editorOptions(['bless', 'bless', 'prone']).map((o) => o.id);
		expect(ids.filter((i) => i === 'bless')).toHaveLength(1);
		expect(ids.filter((i) => i === 'prone')).toHaveLength(1);
	});

	it('is removed once, not twice, when it is unticked', () => {
		expect(conditionDiff(['prone', 'prone'], [])).toEqual({ add: [], remove: ['prone'] });
		expect(buildSetConditionsKind('t1', ['prone', 'prone'], ['prone'])).toBeNull();
	});
});

describe('timers from the server', () => {
	const timer = (over: Parameters<typeof create<typeof ConditionTimerSchema>>[1] = {}) =>
		create(ConditionTimerSchema, {
			effectId: 'poisoned',
			encounterId: 'enc-1',
			sourceTokenId: 't2',
			endsRound: 4,
			...over
		});
	const names = { t2: { name: 'Ember Wisp' } };

	it('words the start of the source turn', () => {
		expect(timerText([timer()], names)).toEqual({
			short: 'ends round 4',
			long: "Ends at the start of Ember Wisp's turn in round 4."
		});
	});

	it('words the end of the source turn', () => {
		expect(timerText([timer({ atEndOfTurn: true })], names)?.long).toBe(
			"Ends at the end of Ember Wisp's turn in round 4."
		);
	});

	it('says so when the source token is not known', () => {
		expect(timerText([timer()], {})?.long).toBe("Ends at the start of its source's turn in round 4.");
	});

	it('says how many rounds are left when the current round is known', () => {
		expect(timerText([timer()], names, 2)).toEqual({
			short: '2 rounds left',
			long: "Ends at the start of Ember Wisp's turn in round 4. That is 2 rounds from now."
		});
		expect(timerText([timer()], names, 3)?.short).toBe('1 round left');
		expect(timerText([timer()], names, 3)?.long).toContain('1 round from now');
	});

	it('says this round when it ends in the current round', () => {
		expect(timerText([timer({ atEndOfTurn: true })], names, 4)).toEqual({
			short: 'ends this round',
			long: "Ends at the end of Ember Wisp's turn in round 4. That is this round."
		});
	});

	it('falls back to the round number when the round is unknown or already past', () => {
		expect(timerText([timer()], names)?.short).toBe('ends round 4');
		expect(timerText([timer()], names, 6)?.short).toBe('ends round 4');
		expect(timerText([timer()], names, 6)?.long).toBe("Ends at the start of Ember Wisp's turn in round 4.");
	});

	it('finds the round of the encounter that holds the token', () => {
		const encounters = [
			{ round: 2, combatants: [{ tokenId: 'a' }] },
			{ round: 5, combatants: [{ tokenId: 'b' }, { tokenId: 'c' }] }
		];
		expect(roundOf(encounters, 'c')).toBe(5);
		expect(roundOf(encounters, 'a')).toBe(2);
		expect(roundOf(encounters, 'z')).toBeUndefined();
		expect(roundOf([], 'a')).toBeUndefined();
	});

	it('shows the remaining rounds in the list', () => {
		const t = create(TokenSchema, { tokenId: 't1', name: 'Goblin', conditions: ['poisoned'], conditionTimers: [timer()] });
		expect(conditionList(t, undefined, names, 2).text).toBe('Poisoned (2 rounds left)');
		expect(conditionList(t, undefined, names).text).toBe('Poisoned (ends round 4)');
	});

	it('has nothing to say when there is no timer', () => {
		expect(timerText([], names)).toBeUndefined();
	});

	it('is attached to the condition named by effect_id, and to no other', () => {
		const t = create(TokenSchema, {
			tokenId: 't1',
			name: 'Goblin',
			conditions: ['poisoned', 'prone'],
			conditionTimers: [timer()]
		});
		const l = conditionList(t, undefined, names);
		const [poisoned, prone] = l.items;
		expect(poisoned.timer?.short).toBe('ends round 4');
		expect(prone.timer).toBeUndefined();
		expect(l.text).toBe('Poisoned (ends round 4), Prone');
		expect(conditionLabel(prone)).toBe('Prone');
	});

	it('is part of the full text for screen readers and the tooltip', () => {
		const t = create(TokenSchema, {
			tokenId: 't1',
			name: 'Goblin',
			conditions: ['poisoned'],
			conditionTimers: [timer()]
		});
		expect(shortList(conditionList(t, undefined, names).items).full).toBe('Poisoned (ends round 4)');
	});

	it('is not invented: a condition with no timer shows none', () => {
		expect(conditionList(token(['poisoned'])).items[0].timer).toBeUndefined();
	});
});
