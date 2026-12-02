// Finds the rolls the viewer has just received, so each one is animated once. It reads the
// panel state and never changes it. Rolls already in the log when the viewer joins (or
// rejoins after a drop) are history: they are marked as seen and not animated.
import type { PanelState } from '../net';
import { rollToAnimation, type DiceAnimation } from './request';

type WatchedState = Pick<PanelState, 'joined' | 'log' | 'resolutions'>;

export interface RollWatcher {
	/** The animations for rolls that arrived since the last call, oldest first. */
	observe(state: WatchedState): DiceAnimation[];
}

type Roll = Parameters<typeof rollToAnimation>[0];

/** Every roll in the log, with a key that stays the same when the same event is seen again. */
function rollsIn(state: WatchedState): Array<{ key: string; roll: Roll }> {
	const found: Array<{ key: string; roll: Roll }> = [];
	for (const entry of state.log) {
		if (entry.undone) continue;
		if (entry.kind === 'roll') {
			found.push({ key: `roll:${entry.roll.rollId || entry.seq}`, roll: entry.roll });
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
					found.push({ key: `roll:${id}`, roll });
				});
			});
		}
	}
	return found;
}

export function createRollWatcher(): RollWatcher {
	const seen = new Set<string>();
	let wasJoined = false;
	return {
		observe(state) {
			if (!state.joined) {
				wasJoined = false;
				return [];
			}
			const rolls = rollsIn(state);
			const primed = wasJoined;
			wasJoined = true;
			const fresh: DiceAnimation[] = [];
			for (const { key, roll } of rolls) {
				if (seen.has(key)) continue;
				seen.add(key);
				if (!primed) continue;
				const animation = rollToAnimation(roll);
				if (animation) fresh.push(animation);
			}
			return fresh;
		}
	};
}
