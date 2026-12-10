// Decides which sound effect goes with what the viewer has just received. Pure: it reads the
// panel state and never changes it, and it knows nothing about audio. Everything already in
// the state when the viewer joins (or rejoins after a drop) is history and stays silent.
import { HitOutcome, type RollResult } from '@tomeandtile/contracts';
import { isShown, rollToAnimation } from '../dice3d';
import { currentEncounter, turnKey } from '../initiative';
import type { PanelState } from '../net';

export type SoundId = 'dice' | 'hit' | 'miss' | 'crit' | 'turn';

/** A sound and how long after "now" to start it, so a hit lands after the dice do. */
export interface Cue {
	sound: SoundId;
	delayMs: number;
	/**
	 * Set on the dice cue when at least one of its rolls has dice the 3D throw can show, so the
	 * batch may wait for that throw to land. Rolls it cannot show (only a d3, say) never wait.
	 */
	awaitLanding?: true;
}

type WatchedState = Pick<
	PanelState,
	'joined' | 'userId' | 'log' | 'resolutions' | 'encounters' | 'activeSceneId' | 'tokens'
>;

type OutcomeSound = 'hit' | 'miss' | 'crit';

/** The sound for a server outcome, or null when it has none (saves, automatic, unknown). */
export function outcomeSound(outcome: HitOutcome): OutcomeSound | null {
	switch (outcome) {
		case HitOutcome.HIT:
			return 'hit';
		case HitOutcome.CRITICAL_HIT:
			return 'crit';
		case HitOutcome.MISS:
			return 'miss';
		default:
			return null;
	}
}

/** Only the most striking outcome of a batch is played: a critical, else a hit, else a miss. */
const OUTCOME_ORDER: readonly OutcomeSound[] = ['crit', 'hit', 'miss'];

/** Time given to the dice to land before the outcome sound, and to both before "your turn". */
export const OUTCOME_DELAY_MS = 450;
export const TURN_DELAY_MS = 600;

/**
 * Puts one batch of sounds in order, drops repeats, and spaces them so they do not pile up.
 * `diceAnimate` says the batch has a roll the 3D dice will throw.
 */
export function arrangeCues(sounds: readonly SoundId[], diceAnimate = false): Cue[] {
	const has = (s: SoundId) => sounds.includes(s);
	const outcome = OUTCOME_ORDER.find(has);
	const cues: Cue[] = [];
	if (has('dice')) {
		const dice: Cue = { sound: 'dice', delayMs: 0 };
		if (diceAnimate) dice.awaitLanding = true;
		cues.push(dice);
	}
	if (outcome) cues.push({ sound: outcome, delayMs: has('dice') ? OUTCOME_DELAY_MS : 0 });
	if (has('turn')) cues.push({ sound: 'turn', delayMs: cues.length > 0 ? TURN_DELAY_MS : 0 });
	return cues;
}

export interface SoundWatcher {
	/** The cues for what arrived since the last call. */
	observe(state: WatchedState): Cue[];
}

/** Every roll with dice, and whether the 3D dice will throw it (the same tests the dice watcher uses). */
function rollKeys(state: WatchedState): Array<{ key: string; animates: boolean }> {
	const keys: Array<{ key: string; animates: boolean }> = [];
	const add = (r: RollResult | undefined, fallback: string) => {
		if (r && r.dice.length > 0) {
			keys.push({ key: `roll:${r.rollId || fallback}`, animates: isShown(r) && rollToAnimation(r) !== null });
		}
	};
	for (const entry of state.log) {
		if (entry.undone) continue;
		if (entry.kind === 'roll') {
			add(entry.roll, String(entry.seq));
		} else if (entry.kind === 'result') {
			state.resolutions[entry.resolutionId]?.outcomes.forEach((o, i) => {
				[...(o.roll ? [o.roll] : []), ...o.damageRolls, ...o.healingRolls].forEach((r, j) =>
					add(r, `${entry.resolutionId}:${i}:${j}`)
				);
			});
		}
	}
	return keys;
}

function outcomeKeys(state: WatchedState): Array<{ key: string; sound: OutcomeSound }> {
	const found: Array<{ key: string; sound: OutcomeSound }> = [];
	for (const entry of state.log) {
		if (entry.kind !== 'result' || entry.undone) continue;
		state.resolutions[entry.resolutionId]?.outcomes.forEach((o, i) => {
			const sound = outcomeSound(o.outcome);
			if (sound) found.push({ key: `outcome:${entry.resolutionId}:${i}`, sound });
		});
	}
	return found;
}

/** The key of the turn it is now, but only when the current combatant is a token this viewer controls. */
function myTurnKey(state: WatchedState): string | null {
	if (state.userId === '') return null;
	const encounter = currentEncounter(state.encounters, state.activeSceneId);
	const current = encounter?.combatants[encounter.turnIndex];
	if (!encounter || !current) return null;
	const token = state.tokens[current.tokenId];
	return token?.controllerUserIds.includes(state.userId) ? turnKey(encounter) : null;
}

export function createSoundWatcher(): SoundWatcher {
	const seen = new Set<string>();
	let wasJoined = false;
	let lastMyTurn: string | null = null;
	return {
		observe(state) {
			if (!state.joined) {
				wasJoined = false;
				return [];
			}
			const primed = wasJoined;
			wasJoined = true;
			const sounds: SoundId[] = [];
			const fresh = (key: string) => {
				if (seen.has(key)) return false;
				seen.add(key);
				return primed;
			};
			let diceAnimate = false;
			for (const { key, animates } of rollKeys(state)) {
				if (!fresh(key)) continue;
				sounds.push('dice');
				diceAnimate ||= animates;
			}
			for (const { key, sound } of outcomeKeys(state)) if (fresh(key)) sounds.push(sound);
			const mine = myTurnKey(state);
			if (primed && mine !== null && mine !== lastMyTurn) sounds.push('turn');
			lastMyTurn = mine;
			return arrangeCues(sounds, diceAnimate);
		}
	};
}
