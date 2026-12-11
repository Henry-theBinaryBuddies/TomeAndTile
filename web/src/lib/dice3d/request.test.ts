import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { DieSchema, RollResultSchema } from '@tomeandtile/contracts';
import { MAX_DICE, mergeAnimations, percentileFaces, rollToAnimation, toNotation } from './request';

const die = (sides: number, value: number, dropped = false) =>
	create(DieSchema, { sides, value, dropped });
const roll = (dice: ReturnType<typeof die>[], rollId = 'r1') =>
	create(RollResultSchema, { rollId, dice });

describe('rollToAnimation', () => {
	it('keeps the server faces for every supported die', () => {
		const sides = [4, 6, 8, 10, 12, 20];
		const animation = rollToAnimation(roll(sides.map((s) => die(s, s))));
		expect(animation?.dice.map((d) => [d.sides, d.face])).toEqual(sides.map((s) => [s, s]));
		expect(animation?.rollId).toBe('r1');
	});

	it('is null for a redacted roll with no dice', () => {
		expect(rollToAnimation(roll([]))).toBeNull();
	});

	it('is null when no die can be drawn', () => {
		expect(rollToAnimation(roll([die(3, 2), die(7, 7)]))).toBeNull();
	});

	it('skips dice whose value is outside the die', () => {
		const animation = rollToAnimation(roll([die(6, 7), die(6, 0), die(6, 3)]));
		expect(animation?.dice).toEqual([{ sides: 6, face: 3, dropped: false }]);
	});

	it('shows both d20s under advantage, the dropped one last and marked', () => {
		const animation = rollToAnimation(roll([die(20, 4, true), die(20, 17)]));
		expect(animation?.dice).toEqual([
			{ sides: 20, face: 17, dropped: false },
			{ sides: 20, face: 4, dropped: true }
		]);
	});

	it('turns a percentile die into a tens die and a ones die', () => {
		const animation = rollToAnimation(roll([die(100, 37)]));
		expect(animation?.dice).toEqual([
			{ sides: 100, face: 30, dropped: false },
			{ sides: 10, face: 7, dropped: false }
		]);
	});

	it('shows at most MAX_DICE, keeping the dice that counted', () => {
		const dice = [die(6, 1, true), ...Array.from({ length: 20 }, () => die(6, 5))];
		const animation = rollToAnimation(roll(dice));
		expect(animation?.dice).toHaveLength(MAX_DICE);
		expect(animation?.dice.every((d) => !d.dropped)).toBe(true);
	});
});

describe('percentileFaces', () => {
	it.each([
		[1, 100, 1],
		[5, 100, 5],
		[10, 10, 10],
		[37, 30, 7],
		[40, 40, 10],
		[99, 90, 9],
		[100, 100, 10]
	])('%i is tens face %i and ones face %i', (value, tens, ones) => {
		expect(percentileFaces(value)).toEqual({ tens, ones });
	});

	it('always adds back to the value, with 00 as 100 and a 0 ones face as 10', () => {
		for (let v = 1; v <= 100; v++) {
			const { tens, ones } = percentileFaces(v);
			const sum = (tens % 100) + (ones % 10);
			expect(sum === 0 ? 100 : sum).toBe(v);
		}
	});
});

describe('toNotation', () => {
	it('groups dice by type and lists the faces in that order', () => {
		const animation = rollToAnimation(roll([die(6, 4), die(20, 15), die(6, 2)]))!;
		const { notation, ordered } = toNotation(animation);
		expect(notation).toBe('2d6+1d20@4,2,15');
		expect(ordered.map((d) => [d.sides, d.face])).toEqual([
			[6, 4],
			[6, 2],
			[20, 15]
		]);
	});

	it('writes 2d6+3 as the two server dice only', () => {
		const animation = rollToAnimation(roll([die(6, 5), die(6, 1)]))!;
		expect(toNotation(animation).notation).toBe('2d6@5,1');
	});

	it('writes a percentile roll as a tens die and a ones die', () => {
		const animation = rollToAnimation(roll([die(100, 100)]))!;
		expect(toNotation(animation).notation).toBe('1d100+1d10@100,10');
	});
});

describe('mergeAnimations', () => {
	it('is null for nothing', () => {
		expect(mergeAnimations([])).toBeNull();
	});

	it('puts kept dice before dropped ones and caps at MAX_DICE', () => {
		const a = rollToAnimation(roll([die(20, 5, true), die(20, 9)], 'a'))!;
		const b = rollToAnimation(roll(Array.from({ length: 14 }, () => die(6, 3)), 'b'))!;
		const merged = mergeAnimations([a, b])!;
		expect(merged.dice).toHaveLength(MAX_DICE);
		expect(merged.dice[0]).toEqual({ sides: 20, face: 9, dropped: false });
		expect(merged.dice.some((d) => d.dropped)).toBe(false);
		expect(merged.rollId).toBe('a+b');
	});
});
