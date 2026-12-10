import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
	CombatantSchema,
	DieSchema,
	EncounterSchema,
	HitOutcome,
	ResolutionSchema,
	RollPurpose,
	RollResultSchema,
	TargetOutcomeSchema,
	TokenSchema,
	type Encounter,
	type Resolution,
	type Token
} from '@tomeandtile/contracts';
import type { LogEntry } from '../net';
import {
	OUTCOME_DELAY_MS,
	TURN_DELAY_MS,
	arrangeCues,
	createSoundWatcher,
	outcomeSound,
	type SoundId
} from './events';

const ME = 'me';
const names = (cues: { sound: SoundId }[]) => cues.map((c) => c.sound);

const roll = (rollId: string) =>
	create(RollResultSchema, { rollId, dice: [create(DieSchema, { sides: 20, value: 12 })] });
const rollEntry = (seq: number, rollId: string, undone = false): LogEntry => ({
	kind: 'roll',
	seq: BigInt(seq),
	atMs: 0,
	roll: roll(rollId),
	undone
});
/** A roll of one d3, which the 3D dice cannot show. */
const d3Entry = (seq: number): LogEntry => ({
	kind: 'roll',
	seq: BigInt(seq),
	atMs: 0,
	roll: create(RollResultSchema, { rollId: 'd3', dice: [create(DieSchema, { sides: 3, value: 2 })] }),
	undone: false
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
const resolution = (id: string, outcomes: HitOutcome[], withRoll = false): Resolution =>
	create(ResolutionSchema, {
		resolutionId: id,
		outcomes: outcomes.map((outcome, i) =>
			create(TargetOutcomeSchema, { outcome, roll: withRoll ? roll(`${id}-${i}`) : undefined })
		)
	});
const token = (tokenId: string, controllerUserIds: string[]): Token =>
	create(TokenSchema, { tokenId, name: tokenId, controllerUserIds });
const encounter = (turnIndex: number, round = 1, tokens = ['t-me', 't-orc']): Encounter =>
	create(EncounterSchema, {
		encounterId: 'e1',
		sceneId: 's1',
		round,
		turnIndex,
		combatants: tokens.map((tokenId, i) => create(CombatantSchema, { tokenId, initiative: 20 - i }))
	});

interface Over {
	joined?: boolean;
	log?: LogEntry[];
	resolutions?: Record<string, Resolution>;
	encounters?: Encounter[];
}
const state = (o: Over = {}) => ({
	joined: o.joined ?? true,
	userId: ME,
	log: o.log ?? [],
	resolutions: o.resolutions ?? {},
	encounters: o.encounters ?? [],
	activeSceneId: 's1',
	tokens: { 't-me': token('t-me', [ME]), 't-orc': token('t-orc', ['gm']) }
});

describe('outcomeSound', () => {
	it('maps hit, critical and miss, and nothing else', () => {
		expect(outcomeSound(HitOutcome.HIT)).toBe('hit');
		expect(outcomeSound(HitOutcome.CRITICAL_HIT)).toBe('crit');
		expect(outcomeSound(HitOutcome.MISS)).toBe('miss');
		expect(outcomeSound(HitOutcome.SAVE_FAILED)).toBeNull();
		expect(outcomeSound(HitOutcome.SAVE_SUCCEEDED)).toBeNull();
		expect(outcomeSound(HitOutcome.AUTOMATIC)).toBeNull();
		expect(outcomeSound(HitOutcome.UNSPECIFIED)).toBeNull();
	});
});

describe('arrangeCues', () => {
	it('is empty for nothing', () => {
		expect(arrangeCues([])).toEqual([]);
	});

	it('lets the dice land before the outcome and the turn', () => {
		expect(arrangeCues(['turn', 'hit', 'dice'])).toEqual([
			{ sound: 'dice', delayMs: 0 },
			{ sound: 'hit', delayMs: OUTCOME_DELAY_MS },
			{ sound: 'turn', delayMs: TURN_DELAY_MS }
		]);
	});

	it('plays an outcome at once when there are no dice', () => {
		expect(arrangeCues(['miss'])).toEqual([{ sound: 'miss', delayMs: 0 }]);
	});

	it('plays only the most striking outcome of a batch', () => {
		expect(names(arrangeCues(['miss', 'hit', 'crit']))).toEqual(['crit']);
		expect(names(arrangeCues(['miss', 'hit']))).toEqual(['hit']);
	});

	it('drops repeats', () => {
		expect(names(arrangeCues(['dice', 'dice', 'turn', 'turn']))).toEqual(['dice', 'turn']);
	});
});

describe('createSoundWatcher', () => {
	it('is silent for everything already there when the viewer joins', () => {
		const w = createSoundWatcher();
		const cues = w.observe(
			state({
				log: [rollEntry(1, 'old'), resultEntry(3, 'r0')],
				resolutions: { r0: resolution('r0', [HitOutcome.CRITICAL_HIT], true) },
				encounters: [encounter(0)]
			})
		);
		expect(cues).toEqual([]);
	});

	it('plays the dice for a new roll, once', () => {
		const w = createSoundWatcher();
		w.observe(state());
		const log = [rollEntry(1, 'a')];
		expect(names(w.observe(state({ log })))).toEqual(['dice']);
		expect(w.observe(state({ log }))).toEqual([]);
	});

	it('ignores a roll that was undone and a roll with no dice', () => {
		const w = createSoundWatcher();
		w.observe(state());
		const bare: LogEntry = {
			kind: 'roll',
			seq: 2n,
			atMs: 0,
			roll: create(RollResultSchema, { rollId: 'b' }),
			undone: false
		};
		expect(w.observe(state({ log: [rollEntry(1, 'a', true), bare] }))).toEqual([]);
	});

	it('plays dice then the outcome for a new ability result', () => {
		const w = createSoundWatcher();
		w.observe(state());
		const cues = w.observe(
			state({
				log: [resultEntry(1, 'r1')],
				resolutions: { r1: resolution('r1', [HitOutcome.HIT], true) }
			})
		);
		expect(cues).toEqual([
			{ sound: 'dice', delayMs: 0, awaitLanding: true },
			{ sound: 'hit', delayMs: OUTCOME_DELAY_MS }
		]);
	});

	it('does not wait for a landing when the 3D dice cannot show the roll', () => {
		const w = createSoundWatcher();
		w.observe(state());
		const cues = w.observe(state({ log: [d3Entry(1)] }));
		expect(cues).toEqual([{ sound: 'dice', delayMs: 0 }]);
	});

	it('does not wait for a landing for an initiative roll, which the 3D dice never throw', () => {
		const w = createSoundWatcher();
		w.observe(state());
		const initiative: LogEntry = {
			kind: 'roll',
			seq: 1n,
			atMs: 0,
			roll: create(RollResultSchema, {
				rollId: 'init',
				purpose: RollPurpose.INITIATIVE,
				dice: [create(DieSchema, { sides: 20, value: 15 })]
			}),
			undone: false
		};
		const cues = w.observe(state({ log: [initiative] }));
		expect(cues).toEqual([{ sound: 'dice', delayMs: 0 }]);
	});

	it('waits for a landing when any roll in the batch can be shown', () => {
		const w = createSoundWatcher();
		w.observe(state());
		const cues = w.observe(state({ log: [d3Entry(1), rollEntry(2, 'a')] }));
		expect(cues).toEqual([{ sound: 'dice', delayMs: 0, awaitLanding: true }]);
	});

	it.each([
		[HitOutcome.MISS, 'miss'],
		[HitOutcome.CRITICAL_HIT, 'crit']
	])('plays outcome %s as %s', (outcome, sound) => {
		const w = createSoundWatcher();
		w.observe(state());
		const cues = w.observe(
			state({ log: [resultEntry(1, 'r1')], resolutions: { r1: resolution('r1', [outcome]) } })
		);
		expect(names(cues)).toEqual([sound]);
	});

	it('plays the outcome when a pending result is settled later, and only once', () => {
		const w = createSoundWatcher();
		w.observe(state());
		const log = [resultEntry(1, 'r1')];
		const pending = state({ log, resolutions: { r1: resolution('r1', [HitOutcome.UNSPECIFIED]) } });
		expect(w.observe(pending)).toEqual([]);
		const settled = state({ log, resolutions: { r1: resolution('r1', [HitOutcome.MISS]) } });
		expect(names(w.observe(settled))).toEqual(['miss']);
		expect(w.observe(settled)).toEqual([]);
	});

	it('says your turn when the current combatant becomes a token you control', () => {
		const w = createSoundWatcher();
		w.observe(state({ encounters: [encounter(1)] }));
		expect(names(w.observe(state({ encounters: [encounter(0)] })))).toEqual(['turn']);
		// The same turn again is not a new turn.
		expect(w.observe(state({ encounters: [encounter(0)] }))).toEqual([]);
	});

	it('says your turn again in the next round', () => {
		const w = createSoundWatcher();
		w.observe(state({ encounters: [encounter(0)] }));
		w.observe(state({ encounters: [encounter(1)] }));
		expect(names(w.observe(state({ encounters: [encounter(0, 2)] })))).toEqual(['turn']);
	});

	it("is quiet on someone else's turn, and when joining in the middle of your own", () => {
		const w = createSoundWatcher();
		expect(w.observe(state({ encounters: [encounter(0)] }))).toEqual([]);
		expect(w.observe(state({ encounters: [encounter(1)] }))).toEqual([]);
	});

	it('says your turn when an encounter starts on your token', () => {
		const w = createSoundWatcher();
		w.observe(state());
		expect(names(w.observe(state({ encounters: [encounter(0)] })))).toEqual(['turn']);
	});

	it('is silent and starts fresh after a drop and rejoin', () => {
		const w = createSoundWatcher();
		w.observe(state());
		expect(w.observe(state({ joined: false }))).toEqual([]);
		expect(w.observe(state({ log: [rollEntry(1, 'a')] }))).toEqual([]);
		const more = state({ log: [rollEntry(1, 'a'), rollEntry(2, 'b')] });
		expect(names(w.observe(more))).toEqual(['dice']);
	});

	it('orders a busy batch: dice, outcome, turn', () => {
		const w = createSoundWatcher();
		w.observe(state({ encounters: [encounter(1)] }));
		const cues = w.observe(
			state({
				log: [resultEntry(2, 'r1')],
				resolutions: { r1: resolution('r1', [HitOutcome.HIT], true) },
				encounters: [encounter(0)]
			})
		);
		expect(names(cues)).toEqual(['dice', 'hit', 'turn']);
	});
});
