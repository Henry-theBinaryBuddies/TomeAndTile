import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
	AbilitySchema,
	AttackStepSchema,
	CreatureSchema,
	DamageAppliedSchema,
	DamageType,
	DieSchema,
	EffectStepSchema,
	HitOutcome,
	ResolutionSchema,
	ResolutionState,
	RollPurpose,
	RollResultSchema,
	TargetOutcomeSchema,
	TokenSchema,
	WarningSchema
} from '@tomeandtile/contracts';
import { rollAnnouncement } from './format';
import { damageText, outcomeView, resultCardView, warningText } from './result';

const roll = (total: number, label = '', notation = '1d20+5', sides = 20) =>
	create(RollResultSchema, {
		notation,
		label,
		total,
		dice: [create(DieSchema, { sides, value: Math.max(total - 5, 1) })]
	});

const tokens = {
	t1: create(TokenSchema, { tokenId: 't1', name: 'Brannoch', creatureId: 'c1' }),
	gob: create(TokenSchema, { tokenId: 'gob', name: 'Goblin' }),
	gob2: create(TokenSchema, { tokenId: 'gob2', name: '<img src=x onerror=alert(1)>' })
};

const outcome = (tokenId: string, kind: HitOutcome, over: NonNullable<Parameters<typeof create<typeof TargetOutcomeSchema>>[1]> = {}) =>
	create(TargetOutcomeSchema, { tokenId, outcome: kind, ...over });

const resolution = (over: NonNullable<Parameters<typeof create<typeof ResolutionSchema>>[1]> = {}) =>
	create(ResolutionSchema, {
		resolutionId: 'r1',
		sourceTokenId: 't1',
		abilityId: 'longsword',
		abilityName: 'Longsword',
		state: ResolutionState.DONE,
		...over
	});

const view = (r = resolution(), warnings: ReturnType<typeof warn>[] = [], creatures = {}) =>
	resultCardView(r, tokens, creatures, warnings);
const warn = (code: string) => create(WarningSchema, { code, message: 'server words' });

describe('resultCardView', () => {
	it('shows the ability name and the source token name', () => {
		const v = view();
		expect(v.abilityName).toBe('Longsword');
		expect(v.sourceName).toBe('Brannoch');
		expect(v.stateText).toBe('');
	});

	it('shows each target in order with its outcome in words, attack roll and damage rolls', () => {
		const v = view(
			resolution({
				outcomes: [
					outcome('gob', HitOutcome.HIT, {
						roll: roll(17, 'Longsword attack'),
						damageRolls: [roll(9, 'Slashing', '1d8+4', 8)]
					}),
					outcome('gob2', HitOutcome.CRITICAL_HIT, { roll: roll(25) }),
					outcome('gob', HitOutcome.MISS, { roll: roll(6) })
				]
			})
		);
		expect(v.targets.map((t) => t.name)).toEqual(['Goblin', '<img src=x onerror=alert(1)>', 'Goblin']);
		expect(v.targets.map((t) => t.outcome.text)).toEqual(['Hit', 'Critical hit', 'Miss']);
		expect(v.targets[0].roll?.title).toBe('Longsword attack');
		expect(v.targets[0].roll?.total).toBe(17);
		expect(v.targets[0].damageRolls.map((d) => d.total)).toEqual([9]);
		expect(v.targets[1].damageRolls).toEqual([]);
	});

	it('takes every number from the server and computes none', () => {
		// A hit with a damage roll whose total does not match its dice: shown as sent.
		const odd = create(RollResultSchema, {
			notation: '1d8+4',
			total: 99,
			dice: [create(DieSchema, { sides: 8, value: 1 })]
		});
		const v = view(resolution({ outcomes: [outcome('gob', HitOutcome.HIT, { roll: roll(3), damageRolls: [odd] })] }));
		expect(v.targets[0].damageRolls[0].total).toBe(99);
		expect(v.targets[0].roll?.total).toBe(3);
	});

	it('says the roll is unknown when the server sent none, never zero', () => {
		const v = view(resolution({ outcomes: [outcome('gob', HitOutcome.MISS)] }));
		expect(v.targets[0].roll).toBeNull();
		expect(v.targets[0].rollNote).toBe('Roll: unknown');
	});

	it('says no roll was needed for a failed save with no roll', () => {
		const v = view(resolution({ outcomes: [outcome('gob', HitOutcome.SAVE_FAILED)] }));
		expect(v.targets[0].roll).toBeNull();
		expect(v.targets[0].rollNote).toBe('No roll needed');
		expect(v.targets[0].outcome.text).toBe('Failed the save');
	});

	it('shows the roll, not the note, for a failed save that has a roll', () => {
		const v = view(resolution({ outcomes: [outcome('gob', HitOutcome.SAVE_FAILED, { roll: roll(4) })] }));
		expect(v.targets[0].rollNote).toBe('');
	});

	it('still says unknown for a passed save or a miss with no roll', () => {
		const v = view(resolution({ outcomes: [outcome('a', HitOutcome.SAVE_SUCCEEDED), outcome('b', HitOutcome.MISS)] }));
		expect(v.targets.map((t) => t.rollNote)).toEqual(['Roll: unknown', 'Roll: unknown']);
	});

	it('does not call a missing roll unknown when none was needed', () => {
		const v = view(resolution({ outcomes: [outcome('gob', HitOutcome.AUTOMATIC)] }));
		expect(v.targets[0].rollNote).toBe('');
		expect(v.targets[0].outcome.text).toBe('Automatic');
	});

	it('says Unknown for a missing token or ability name, never a guess', () => {
		const v = resultCardView(
			resolution({ sourceTokenId: 'nobody', abilityName: ' ', outcomes: [outcome('ghost', HitOutcome.HIT)] }),
			tokens,
			{},
			[]
		);
		expect(v.sourceName).toBe('Unknown');
		expect(v.abilityName).toBe('Unknown ability');
		expect(v.targets[0].name).toBe('Unknown');
	});

	it('says an unspecified outcome is unknown', () => {
		expect(outcomeView(HitOutcome.UNSPECIFIED).text).toBe('Unknown');
		expect(outcomeView(HitOutcome.SAVE_FAILED).text).toBe('Failed the save');
		expect(outcomeView(HitOutcome.SAVE_SUCCEEDED).text).toBe('Saved');
	});

	it('shows the state while the resolution is not finished', () => {
		expect(view(resolution({ state: ResolutionState.TARGETING })).stateText).toBe('In progress');
		expect(view(resolution({ state: ResolutionState.DAMAGE })).stateText).toBe('In progress');
		expect(view(resolution({ state: ResolutionState.CANCELLED })).stateText).toBe('Cancelled');
	});

	it('says the state is unknown when the server sent none, instead of "In progress"', () => {
		expect(view(resolution({ state: ResolutionState.UNSPECIFIED })).stateText).toBe('State unknown');
	});

	it('keeps text from the server as plain text', () => {
		const v = view(resolution({ abilityName: '<b>Smite</b>', outcomes: [outcome('gob2', HitOutcome.HIT)] }));
		expect(v.abilityName).toBe('<b>Smite</b>');
		expect(v.targets[0].name).toBe('<img src=x onerror=alert(1)>');
	});
});

describe('multi-attack', () => {
	const steps = (n: number) =>
		Array.from({ length: n }, () =>
			create(EffectStepSchema, { step: { case: 'attack', value: create(AttackStepSchema, { toHitBonus: 5 }) } })
		);
	const multiCreature = create(CreatureSchema, {
		creatureId: 'c1',
		abilities: [create(AbilitySchema, { abilityId: 'longsword', steps: steps(2) })]
	});
	const single = create(CreatureSchema, {
		creatureId: 'c1',
		abilities: [create(AbilitySchema, { abilityId: 'longsword', steps: steps(1) })]
	});

	it('numbers attacks from step_index when outcomes come from different steps', () => {
		const v = view(
			resolution({
				outcomes: [
					outcome('gob', HitOutcome.HIT, { stepIndex: 0, roll: roll(15) }),
					outcome('gob', HitOutcome.MISS, { stepIndex: 1, roll: roll(4) })
				]
			})
		);
		expect(v.targets.map((t) => t.attackNumber)).toEqual([1, 2]);
		expect(v.announcement).toContain('attack 2 Goblin: Miss');
	});

	it('numbers a lone outcome when the sheet shows the ability has several attacks', () => {
		const v = view(
			resolution({ outcomes: [outcome('gob', HitOutcome.HIT, { stepIndex: 1, roll: roll(15) })] }),
			[],
			{ c1: multiCreature }
		);
		expect(v.targets[0].attackNumber).toBe(2);
	});

	it('shows no attack number for a single attack', () => {
		const v = view(resolution({ outcomes: [outcome('gob', HitOutcome.HIT, { roll: roll(15) })] }), [], {
			c1: single
		});
		expect(v.targets[0].attackNumber).toBeNull();
	});

	it('shows no attack number when several targets share one step', () => {
		const v = view(
			resolution({
				outcomes: [outcome('gob', HitOutcome.HIT), outcome('gob2', HitOutcome.MISS)]
			})
		);
		expect(v.targets.map((t) => t.attackNumber)).toEqual([null, null]);
	});
});

describe('warnings', () => {
	it('have plain words for the four ability codes', () => {
		const texts = ['out_of_range', 'too_many_targets', 'not_enough_resource', 'extra_targets_ignored'].map(warningText);
		expect(new Set(texts).size).toBe(4);
		for (const t of texts) expect(t).not.toMatch(/_/);
	});

	it('have plain words for the two codes a token update can bring', () => {
		for (const code of ['duration_not_tracked', 'no_hit_points']) {
			expect(warningText(code)).not.toMatch(/_|server added a note/);
		}
		expect(warningText('duration_not_tracked')).not.toBe(warningText('no_hit_points'));
	});

	it('have a fallback for an unknown code that never shows the server message', () => {
		expect(warningText('brand_new')).toBe('The server added a note about this (brand_new).');
		expect(warningText('')).toContain('no reason given');
		expect(view(resolution(), [warn('brand_new')]).warnings.join()).not.toContain('server words');
	});

	it('come through in the card in order', () => {
		const v = view(resolution(), [warn('out_of_range'), warn('not_enough_resource')]);
		expect(v.warnings).toEqual([warningText('out_of_range'), warningText('not_enough_resource')]);
	});
});

describe('who rolled what', () => {
	const savingThrow = () =>
		create(RollResultSchema, {
			notation: '1d20+1',
			label: 'DEX save',
			total: 9,
			purpose: RollPurpose.SAVE,
			dice: [create(DieSchema, { sides: 20, value: 8 })]
		});
	const withOutcome = (kind: HitOutcome, roll = savingThrow()) =>
		view(resolution({ outcomes: [outcome('gob', kind, { roll })] }));

	it('names the target as the roller of a saving throw it failed', () => {
		const target = withOutcome(HitOutcome.SAVE_FAILED).targets[0];
		expect(target.rollWho).toBe('Goblin');
	});

	it('names the target as the roller of a saving throw it passed', () => {
		const target = withOutcome(HitOutcome.SAVE_SUCCEEDED).targets[0];
		expect(target.rollWho).toBe('Goblin');
	});

	it('goes by the roll\'s purpose when the outcome does not say it is a save', () => {
		const target = withOutcome(HitOutcome.UNSPECIFIED).targets[0];
		expect(target.rollWho).toBe('Goblin');
	});

	it('keeps the attacker as the roller of an attack roll', () => {
		const attack = roll(17, 'Attack');
		const hit = withOutcome(HitOutcome.HIT, attack).targets[0];
		const miss = withOutcome(HitOutcome.MISS, attack).targets[0];
		expect(hit.rollWho).toBe('Brannoch');
		expect(miss.rollWho).toBe('Brannoch');
	});

	it('says the target rolled in the screen-reader sentence for a save', () => {
		const target = withOutcome(HitOutcome.SAVE_FAILED).targets[0];
		const sentence = rollAnnouncement(target.rollWho, target.roll!);
		expect(sentence.startsWith('Goblin rolled')).toBe(true);
		expect(sentence).not.toContain('Brannoch');
	});

	it('shows an unknown target as Unknown, not as the attacker', () => {
		const save = view(
			resolution({ outcomes: [outcome('nobody', HitOutcome.SAVE_FAILED, { roll: savingThrow() })] })
		);
		expect(save.targets[0].rollWho).toBe('Unknown');
	});
});

describe('applied damage, healing and dropping to 0', () => {
	const dmg = (type: DamageType, rolled: number, applied: number) =>
		create(DamageAppliedSchema, { type, rolled, applied });
	const one = (o: ReturnType<typeof outcome>) => view(resolution({ outcomes: [o] })).targets[0];

	it('shows the damage the server applied, as "7 fire"', () => {
		const t = one(outcome('gob', HitOutcome.HIT, { damage: [dmg(DamageType.FIRE, 7, 7)] }));
		expect(t.damage).toEqual(['7 fire']);
	});

	it('shows the rolled figure too when a save halved the damage', () => {
		const t = one(
			outcome('gob', HitOutcome.SAVE_SUCCEEDED, { damage: [dmg(DamageType.FIRE, 14, 7)] })
		);
		expect(t.outcome.text).toBe('Saved');
		expect(t.damage).toEqual(['7 fire (rolled 14)']);
	});

	it('shows a resisted hit as applied and rolled, without inventing a reason', () => {
		const t = one(outcome('gob', HitOutcome.HIT, { damage: [dmg(DamageType.SLASHING, 9, 4)] }));
		expect(t.damage).toEqual(['4 slashing (rolled 9)']);
		expect(JSON.stringify(t)).not.toMatch(/resist|immune|half/i);
	});

	it('shows 0 applied when the server said 0, with the rolled figure', () => {
		const t = one(outcome('gob', HitOutcome.HIT, { damage: [dmg(DamageType.POISON, 5, 0)] }));
		expect(t.damage).toEqual(['0 poison (rolled 5)']);
	});

	it('lists one entry per damage type', () => {
		const t = one(
			outcome('gob', HitOutcome.HIT, {
				damage: [dmg(DamageType.SLASHING, 6, 6), dmg(DamageType.FIRE, 3, 3)]
			})
		);
		expect(t.damage).toEqual(['6 slashing', '3 fire']);
	});

	it('says "damage" when the type is unset', () => {
		expect(damageText(dmg(DamageType.UNSPECIFIED, 4, 4))).toBe('4 damage');
	});

	it('shows only the rolls, not "0 damage", when the server sent no damage list', () => {
		const t = one(
			outcome('gob', HitOutcome.HIT, { damageRolls: [roll(7, 'Damage', '1d8+3', 8)] })
		);
		expect(t.damage).toEqual([]);
		expect(t.damageRolls).toHaveLength(1);
	});

	it('shows healing above 0 as "Healed 8" and nothing for 0', () => {
		expect(one(outcome('t1', HitOutcome.AUTOMATIC, { healing: 8 })).healing).toBe('Healed 8');
		expect(one(outcome('t1', HitOutcome.AUTOMATIC, { healing: 0 })).healing).toBeNull();
	});

	describe('healing rolls', () => {
		const heal = (total: number, over: Parameters<typeof create<typeof RollResultSchema>>[1] = {}) =>
			create(RollResultSchema, {
				notation: '2d8+3',
				label: 'Healing',
				purpose: RollPurpose.HEALING,
				total,
				dice: [create(DieSchema, { sides: 8, value: 4 }), create(DieSchema, { sides: 8, value: 4 })],
				...over
			});

		it('shows the dice and total of a heal with a roll, beside "Healed N"', () => {
			const t = one(outcome('t1', HitOutcome.AUTOMATIC, { healing: 8, healingRolls: [heal(11)] }));
			expect(t.healingRolls).toHaveLength(1);
			expect(t.healingRolls[0].total).toBe(11);
			expect(t.healingRolls[0].title).toBe('Healing');
			expect(t.healingRolls[0].dice.map((d) => d.text)).toEqual(['d8: 4', 'd8: 4']);
			expect(t.healing).toBe('Healed 8');
		});

		it('has no healing line for a flat step with no healing dice', () => {
			const t = one(outcome('t1', HitOutcome.AUTOMATIC, { healing: 5 }));
			expect(t.healingRolls).toEqual([]);
			expect(t.healing).toBe('Healed 5');
		});

		it('keeps a healing roll out of the damage rolls', () => {
			const t = one(
				outcome('t1', HitOutcome.AUTOMATIC, { healing: 8, healingRolls: [heal(11)], damageRolls: [] })
			);
			expect(t.damageRolls).toEqual([]);
		});

		it('shows a redacted monster roll as a name and a total, with nothing invented', () => {
			const hidden = create(RollResultSchema, { label: '', notation: '', total: 9, purpose: RollPurpose.HEALING });
			const t = one(outcome('gob', HitOutcome.AUTOMATIC, { healing: 9, healingRolls: [hidden] }));
			expect(t.healingRolls[0]).toMatchObject({ title: 'Healing', total: 9, dice: [], modifiers: [], notation: '' });
		});

		it('keeps the server label of a redacted roll when it has one', () => {
			const hidden = create(RollResultSchema, { label: 'Second Wind', notation: '', total: 9 });
			expect(one(outcome('t1', HitOutcome.AUTOMATIC, { healingRolls: [hidden] })).healingRolls[0].title).toBe('Second Wind');
		});

		it('puts the roll in the screen reader announcement', () => {
			const v = view(
				resolution({
					outcomes: [outcome('t1', HitOutcome.AUTOMATIC, { healing: 8, healingRolls: [heal(11)] })]
				})
			);
			expect(v.announcement).toBe('Brannoch used Longsword. Brannoch: Automatic, healed 8 (rolled 11).');
		});

		it('says the roll even when nothing was healed', () => {
			const v = view(
				resolution({ outcomes: [outcome('t1', HitOutcome.AUTOMATIC, { healing: 0, healingRolls: [heal(11)] })] })
			);
			expect(v.announcement).toBe('Brannoch used Longsword. Brannoch: Automatic, healing roll 11.');
		});

		it('says the heal, then the conditions applied, in one sentence', () => {
			const v = view(
				resolution({
					outcomes: [
						outcome('t1', HitOutcome.AUTOMATIC, { healing: 8, healingRolls: [heal(11)], effectsApplied: ['bless'] })
					]
				})
			);
			expect(v.announcement).toBe('Brannoch used Longsword. Brannoch: Automatic, healed 8 (rolled 11), bless.');
		});

		it('keeps the old sentence for a flat heal', () => {
			const v = view(resolution({ outcomes: [outcome('t1', HitOutcome.AUTOMATIC, { healing: 8 })] }));
			expect(v.announcement).toBe('Brannoch used Longsword. Brannoch: Automatic, healed 8.');
		});
	});

	it('flags a drop to 0 and says nothing about death saves', () => {
		const t = one(
			outcome('gob', HitOutcome.HIT, {
				damage: [dmg(DamageType.SLASHING, 9, 9)],
				droppedToZero: true
			})
		);
		expect(t.droppedToZero).toBe(true);
		expect(JSON.stringify(t)).not.toMatch(/death|dying|dead/i);
		expect(one(outcome('gob', HitOutcome.HIT)).droppedToZero).toBe(false);
	});

	it('puts damage, healing and the drop in the screen reader announcement', () => {
		const v = view(
			resolution({
				outcomes: [
					outcome('gob', HitOutcome.HIT, {
						damage: [dmg(DamageType.FIRE, 14, 7)],
						droppedToZero: true
					}),
					outcome('t1', HitOutcome.AUTOMATIC, { healing: 8 })
				]
			})
		);
		expect(v.announcement).toBe(
			'Brannoch used Longsword. Goblin: Hit, 7 fire (rolled 14), dropped to 0; Brannoch: Automatic, healed 8.'
		);
	});

	it('shows applied conditions by name and an unknown id as sent', () => {
		const t = one(outcome('gob', HitOutcome.SAVE_FAILED, { effectsApplied: ['poisoned', 'bless'] }));
		expect(t.effects).toEqual(['Poisoned', 'bless']);
		expect(one(outcome('gob', HitOutcome.HIT)).effects).toEqual([]);
	});

	it('says the condition in the announcement and has words for the immune warning', () => {
		const v = view(
			resolution({ outcomes: [outcome('gob', HitOutcome.SAVE_FAILED, { effectsApplied: ['poisoned'] })] })
		);
		expect(v.announcement).toContain('Goblin: Failed the save, Poisoned');
		expect(warningText('condition_immune')).not.toMatch(/server added a note/);
	});

	it('gives the GM buttons the token id and the total applied damage of the row', () => {
		const t = one(
			outcome('gob', HitOutcome.HIT, {
				damage: [dmg(DamageType.SLASHING, 6, 6), dmg(DamageType.FIRE, 7, 3)]
			})
		);
		expect(t.tokenId).toBe('gob');
		expect(t.appliedTotal).toBe(9);
		const none = one(outcome('gob', HitOutcome.MISS));
		expect(none.appliedTotal).toBeNull();
	});

	it('keeps untrusted names as plain text', () => {
		const t = one(outcome('gob2', HitOutcome.HIT));
		expect(t.name).toBe('<img src=x onerror=alert(1)>');
	});
});
