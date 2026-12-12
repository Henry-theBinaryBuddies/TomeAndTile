// Finds the rolls the viewer has just received, so each one is animated once. It reads the
// panel state and never changes it. Rolls already in the log when the viewer joins (or
// rejoins after a drop) are history: they are marked as seen and not animated.
import { RollPurpose, type RollResult } from '@tomeandtile/contracts';
import type { PanelState } from '../net';
import { rollToAnimation, type DiceAnimation } from './request';

type WatchedState = Pick<PanelState, 'joined' | 'log' | 'resolutions'>;

export interface RollWatcher {
	/**
	 * The animations for rolls that arrived since the last call, oldest first, and the ids of
	 * rolls that were undone since (so one still waiting to be thrown can be dropped).
	 */
	observe(state: WatchedState): { fresh: DiceAnimation[]; undone: string[] };
}

type Roll = RollResult;

/** Every roll in the log, with a key that stays the same when the same event is seen again. */
function rollsIn(state: WatchedState): Array<{ key: string; roll: Roll; undone: boolean }> {
	const found: Array<{ key: string; roll: Roll; undone: boolean }> = [];
	for (const entry of state.log) {
		if (entry.kind === 'roll') {
			found.push({
				key: `roll:${entry.roll.rollId || entry.seq}`,
				roll: entry.roll,
				undone: entry.undone
			});
		} else if (entry.kind === 'result') {
			const resolution = state.resolutions[entry.resolutionId];
			if (!resolution) continue;
			resolution.outcomes.forEach((outcome, o) => {
				const rolls = [
					...(outcome.roll ? [outcome.roll] : []),
					...outcome.damageRolls,
					...outcome.healingRolls
				];
				rolls.forEach((roll, r) => {
					const id = roll.rollId || `${entry.resolutionId}:${o}:${r}`;
					found.push({ key: `roll:${id}`, roll, undone: entry.undone });
				});
			});
		}
	}
	return found;
}

/** Initiative is a bookkeeping roll, not a show: it is not thrown. */
export function isShown(roll: Roll): boolean {
	return roll.purpose !== RollPurpose.INITIATIVE;
}

export function createRollWatcher(): RollWatcher {
	const seen = new Set<string>();
	const reported = new Set<string>();
	let wasJoined = false;
	return {
		observe(state) {
			if (!state.joined) {
				wasJoined = false;
				return { fresh: [], undone: [] };
			}
			const rolls = rollsIn(state);
			const primed = wasJoined;
			wasJoined = true;
			const fresh: DiceAnimation[] = [];
			const undone: string[] = [];
			for (const { key, roll, undone: isUndone } of rolls) {
				if (isUndone) {
					if (roll.rollId && seen.has(key) && !reported.has(key)) undone.push(roll.rollId);
					reported.add(key);
					seen.add(key);
					continue;
				}
				if (seen.has(key)) continue;
				seen.add(key);
				if (!primed || !isShown(roll)) continue;
				const animation = rollToAnimation(roll);
				if (animation) fresh.push(animation);
			}
			return { fresh, undone };
		}
	};
}
