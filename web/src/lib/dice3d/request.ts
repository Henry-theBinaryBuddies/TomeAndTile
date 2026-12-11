// Turns the server's `RollResult` into what the 3D dice should land on. A pure function: it
// reads the server's dice and never chooses a number (ADR 0006). The roll card stays the
// authority; this only decorates it.
import type { RollResult } from '@tomeandtile/contracts';

/** Dice the animation can show. Anything else (a d3, a d7) is left out of the animation. */
export const SHOWN_SIDES = [4, 6, 8, 10, 12, 20, 100] as const;

/** Most dice thrown at once. A bigger roll shows its first dice, kept ones first. */
export const MAX_DICE = 12;

/** One physical die. A server d100 becomes two of these, a tens die and a ones die. */
export interface ThrownDie {
	/** The die type the library throws: 4, 6, 8, 10, 12, 20, or 100 for a percentile tens die. */
	sides: number;
	/** The face it must land on, in the library's own numbering (see `percentileFaces`). */
	face: number;
	/** True for a die the server dropped (the lower d20 under advantage). Shown dimmed. */
	dropped: boolean;
}

export interface DiceAnimation {
	/** Matches `RollResult.rollId`, so the same roll is never animated twice. A merged throw joins its ids with "+". */
	rollId: string;
	dice: ThrownDie[];
}

/**
 * The two faces for a percentile value 1..100. The library's tens die has faces 10, 20, ... 90
 * and 00 (given as 100); its ones die has 1 to 9 and 0 (given as 10). So 37 is 30 and 7, 40 is
 * 40 and 0, 5 is 00 and 5, and 100 is 00 and 0.
 */
export function percentileFaces(value: number): { tens: number; ones: number } {
	if (value >= 100) return { tens: 100, ones: 10 };
	const tens = Math.floor(value / 10) * 10;
	const ones = value % 10;
	return { tens: tens === 0 ? 100 : tens, ones: ones === 0 ? 10 : ones };
}

function isShown(sides: number): boolean {
	return (SHOWN_SIDES as readonly number[]).includes(sides);
}

/**
 * The animation for one roll, or `null` when there is nothing to show: a roll with no dice
 * (a redacted roll, ADR 0006's 2026-11-27 note) or one with no die the animation can draw.
 * A die whose value is outside 1..sides is skipped rather than guessed at.
 */
export function rollToAnimation(roll: Pick<RollResult, 'rollId' | 'dice'>): DiceAnimation | null {
	const thrown: ThrownDie[] = [];
	for (const die of roll.dice) {
		if (!isShown(die.sides) || !Number.isInteger(die.value) || die.value < 1 || die.value > die.sides) {
			continue;
		}
		if (die.sides === 100) {
			const { tens, ones } = percentileFaces(die.value);
			thrown.push({ sides: 100, face: tens, dropped: die.dropped });
			thrown.push({ sides: 10, face: ones, dropped: die.dropped });
		} else {
			thrown.push({ sides: die.sides, face: die.value, dropped: die.dropped });
		}
	}
	if (thrown.length === 0) return null;
	// Kept dice first, so a roll too big to show still shows what counted.
	const ordered = [...thrown.filter((d) => !d.dropped), ...thrown.filter((d) => d.dropped)];
	return { rollId: roll.rollId, dice: ordered.slice(0, MAX_DICE) };
}

/**
 * The library's notation for an animation, and the order its dice come out in. Dice of the
 * same type are grouped, in order of first appearance, and each group lists its faces in the
 * order of `ordered`. `2d6@4,2+1d20@15` throws two d6 landing on 4 and 2 and a d20 on 15.
 */
export function toNotation(animation: DiceAnimation): { notation: string; ordered: ThrownDie[] } {
	const groups = new Map<number, ThrownDie[]>();
	for (const die of animation.dice) {
		const list = groups.get(die.sides);
		if (list) list.push(die);
		else groups.set(die.sides, [die]);
	}
	const ordered = [...groups.values()].flat();
	const sets = [...groups].map(([sides, dice]) => `${dice.length}d${sides}`).join('+');
	const faces = ordered.map((d) => d.face);
	return { notation: `${sets}@${faces.join(',')}`, ordered };
}

/**
 * One animation for everything waiting: all their dice in one throw, kept dice before dropped
 * ones, at most MAX_DICE. `null` when there is nothing to throw.
 */
export function mergeAnimations(animations: DiceAnimation[]): DiceAnimation | null {
	if (animations.length === 0) return null;
	const all = animations.flatMap((a) => a.dice);
	const dice = [...all.filter((d) => !d.dropped), ...all.filter((d) => d.dropped)].slice(0, MAX_DICE);
	if (dice.length === 0) return null;
	return { rollId: animations.map((a) => a.rollId).join('+'), dice };
}
