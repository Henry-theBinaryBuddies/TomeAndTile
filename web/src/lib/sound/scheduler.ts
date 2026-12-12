// Plays the cues the watcher decides on, at the right moment. A batch whose dice the 3D throw
// will show is held until that throw lands (otherwise the clatter and the crit would sound
// while the dice are still in the air). With the dice animation off, on a phone, when the
// renderer has failed, or for dice the throw cannot show, it plays at once. The fallback wait
// only covers a throw that never reports.
import type { Cue } from './events';

/** Longest a batch waits for the dice to land: the throw cap plus time to load the library. */
export const SETTLE_FALLBACK_MS = 10_000;

export interface CueSchedulerOptions {
	play: (cue: Cue) => void;
	/** Read when a cue is due, so a switch turned off meanwhile silences it. */
	isEnabled: () => boolean;
	/** True while the 3D dice will animate this viewer's rolls (switch on, not a phone, renderer working). */
	willAnimate: () => boolean;
	/** Listen for a throw landing; returns the unsubscribe function. */
	onSettled: (listener: (remaining: number) => void) => () => void;
	fallbackMs?: number;
}

export interface CueScheduler {
	schedule(cues: readonly Cue[]): void;
	dispose(): void;
}

export function createCueScheduler(options: CueSchedulerOptions): CueScheduler {
	const fallbackMs = options.fallbackMs ?? SETTLE_FALLBACK_MS;
	const timers = new Set<ReturnType<typeof setTimeout>>();
	const waiting = new Set<{ cues: readonly Cue[]; timer: ReturnType<typeof setTimeout> }>();

	function after(ms: number, run: () => void) {
		const timer = setTimeout(() => {
			timers.delete(timer);
			run();
		}, ms);
		timers.add(timer);
	}

	function start(cues: readonly Cue[]) {
		for (const cue of cues) {
			const fire = () => {
				if (options.isEnabled()) options.play(cue);
			};
			if (cue.delayMs <= 0) fire();
			else after(cue.delayMs, fire);
		}
	}

	function release(batch: { cues: readonly Cue[]; timer: ReturnType<typeof setTimeout> }) {
		if (!waiting.delete(batch)) return;
		clearTimeout(batch.timer);
		start(batch.cues);
	}

	const unsubscribe = options.onSettled((remaining) => {
		if (remaining > 0) return;
		for (const batch of [...waiting]) release(batch);
	});

	return {
		schedule(cues) {
			if (cues.length === 0) return;
			if (cues.some((c) => c.awaitLanding) && options.willAnimate()) {
				const batch = { cues, timer: setTimeout(() => release(batch), fallbackMs) };
				waiting.add(batch);
				return;
			}
			start(cues);
		},
		dispose() {
			unsubscribe();
			for (const t of timers) clearTimeout(t);
			timers.clear();
			for (const batch of waiting) clearTimeout(batch.timer);
			waiting.clear();
		}
	};
}
