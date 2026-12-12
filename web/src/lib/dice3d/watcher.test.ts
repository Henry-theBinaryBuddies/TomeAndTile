import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
	DieSchema,
	ResolutionSchema,
	RollResultSchema,
	TargetOutcomeSchema,
	type Resolution,
	RollPurpose,
	type RollResult
} from '@tomeandtile/contracts';
import type { LogEntry } from '../net';
import { createRollWatcher } from './watcher';

const roll = (
	rollId: string,
	sides = 20,
	value = 11,
	dice = true,
	purpose = RollPurpose.UNSPECIFIED
): RollResult =>
	create(RollResultSchema, {
		rollId,
		purpose,
		dice: dice ? [create(DieSchema, { sides, value })] : []
	});
const rollEntry = (seq: number, r: RollResult, undone = false): LogEntry => ({
	kind: 'roll',
	seq: BigInt(seq),
	atMs: 0,
	roll: r,
	undone
});
const resultEntry = (seq: number, resolutionId: string): LogEntry => ({
	kind: 'result',
	seq: BigInt(seq),
	seqs: [BigInt(seq)],
	atMs: 0,
	resolutionId,
	clientIntentId: '',
	warnings: [],
	undone: false
});
const resolution = (id: string, rolls: RollResult[], damage: RollResult[] = []): Resolution =>
	create(ResolutionSchema, {
		resolutionId: id,
		outcomes: [create(TargetOutcomeSchema, { roll: rolls[0], damageRolls: damage })]
	});
const state = (joined: boolean, log: LogEntry[], resolutions: Record<string, Resolution> = {}) => ({
	joined,
	log,
	resolutions
});

describe('createRollWatcher', () => {
	it('does not animate rolls already in the log when the viewer joins', () => {
		const w = createRollWatcher();
		expect(w.observe(state(true, [rollEntry(1, roll('old'))])).fresh).toEqual([]);
	});

	it('animates a roll that arrives afterwards, once', () => {
		const w = createRollWatcher();
		w.observe(state(true, []));
		const log = [rollEntry(1, roll('a', 20, 17))];
		const first = w.observe(state(true, log)).fresh;
		expect(first.map((a) => a.rollId)).toEqual(['a']);
		expect(w.observe(state(true, log)).fresh).toEqual([]);
	});

	it('does not animate before joining, or a redacted roll', () => {
		const w = createRollWatcher();
		expect(w.observe(state(false, [rollEntry(1, roll('x'))])).fresh).toEqual([]);
		w.observe(state(true, []));
		expect(w.observe(state(true, [rollEntry(2, roll('hidden', 20, 1, false))])).fresh).toEqual([]);
	});

	it('skips an undone roll', () => {
		const w = createRollWatcher();
		w.observe(state(true, []));
		expect(w.observe(state(true, [rollEntry(1, roll('u'), true)])).fresh).toEqual([]);
	});

	it('animates the attack and damage rolls of a resolution, and later ones when it updates', () => {
		const w = createRollWatcher();
		w.observe(state(true, []));
		const log = [resultEntry(5, 'res')];
		const attack = roll('atk');
		const dmg = roll('dmg', 8, 5);
		const first = w.observe(state(true, log, { res: resolution('res', [attack], [dmg]) })).fresh;
		expect(first.map((a) => a.rollId)).toEqual(['atk', 'dmg']);
		const dmg2 = roll('dmg2', 6, 3);
		const second = w.observe(state(true, log, { res: resolution('res', [attack], [dmg, dmg2]) })).fresh;
		expect(second.map((a) => a.rollId)).toEqual(['dmg2']);
	});

	it('treats rolls that return after a dropped connection as history', () => {
		const w = createRollWatcher();
		w.observe(state(true, []));
		w.observe(state(false, []));
		expect(w.observe(state(true, [rollEntry(1, roll('missed'))])).fresh).toEqual([]);
	});

	it('does not animate an initiative roll', () => {
		const w = createRollWatcher();
		w.observe(state(true, []));
		const initiative = Array.from({ length: 7 }, (_, i) =>
			rollEntry(i + 1, roll(`init${i}`, 20, 14, true, RollPurpose.INITIATIVE))
		);
		expect(w.observe(state(true, initiative)).fresh).toEqual([]);
		const free = roll('free', 20, 9, true, RollPurpose.FREEFORM);
		const mixed = [...initiative, rollEntry(8, free)];
		expect(w.observe(state(true, mixed)).fresh.map((a) => a.rollId)).toEqual(['free']);
	});

	it('reports a roll undone after it was seen, once', () => {
		const w = createRollWatcher();
		w.observe(state(true, []));
		w.observe(state(true, [rollEntry(1, roll('a'))]));
		const undone = [rollEntry(1, roll('a'), true)];
		expect(w.observe(state(true, undone)).undone).toEqual(['a']);
		expect(w.observe(state(true, undone)).undone).toEqual([]);
	});
});
