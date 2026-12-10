// Plays animations, everything waiting merged into one throw, through a renderer that is
// loaded only when it is first needed. It never throws into the page: a renderer that fails to
// load (no WebGL, say) turns the animation off for the rest of the visit and the roll cards
// carry on unchanged.
import { mergeAnimations, type DiceAnimation } from './request';

/** What the 3D library is wrapped to. Nothing library-specific appears in it. */
export interface DiceRenderer {
	/** Throw the dice so they land on the animation's faces. Resolves once they have landed. */
	throw(animation: DiceAnimation): Promise<void>;
	/** Remove every die from the stage. */
	clear(): void;
}

export interface DicePlayerOptions {
	/** Loads the renderer. Called once, on the first animation that is allowed to play. */
	load: () => Promise<DiceRenderer>;
	/** Read when an animation is offered and again before it starts. */
	isEnabled: () => boolean;
	/** The stage shows while this is true, and is hidden when it turns false. */
	onActive?: (active: boolean) => void;
	/**
	 * Called each time a throw ends, because the dice landed or the cap ran out. `remaining` is
	 * how many animations are still waiting. Also called with 0 when the renderer failed, so
	 * anything waiting on a landing is let go, and with 0 when the player is stopped or the
	 * switch turns off with animations still waiting.
	 */
	onSettled?: (remaining: number) => void;
	/** Called once if the renderer fails, after which nothing will animate this visit. */
	onFailed?: () => void;
	/** How long landed dice stay on screen. */
	holdMs?: number;
	/** The longest an animation may take before the next one starts anyway. */
	maxThrowMs?: number;
}

export interface DicePlayer {
	play(animations: DiceAnimation[]): void;
	/** Take rolls that are still waiting (not yet thrown) out of the queue, by roll id. */
	remove(rollIds: string[]): void;
	/** Stop now and forget anything queued (the switch was turned off, or the page is closing). Reports a settle of 0. */
	stop(): void;
}

export function createDicePlayer(options: DicePlayerOptions): DicePlayer {
	const holdMs = options.holdMs ?? 1000;
	const maxThrowMs = options.maxThrowMs ?? 3500;
	let renderer: DiceRenderer | undefined;
	let broken = false;
	let queue: DiceAnimation[] = [];
	let running = false;
	let generation = 0;
	let wake: (() => void) | undefined;

	function pause(ms: number): Promise<void> {
		return new Promise((resolve) => {
			const timer = setTimeout(done, ms);
			function done() {
				clearTimeout(timer);
				wake = undefined;
				resolve();
			}
			wake = done;
		});
	}

	function clearStage() {
		try {
			renderer?.clear();
		} catch {
			// Nothing left to clean up.
		}
	}

	async function run() {
		running = true;
		const mine = generation;
		try {
			while (queue.length > 0 && mine === generation) {
				if (!options.isEnabled()) {
					queue = [];
					options.onSettled?.(0);
					break;
				}
				options.onActive?.(true);
				renderer ??= await options.load();
				if (mine !== generation) break;
				// Everything waiting goes out as one throw. Merged after the load, so rolls that
				// arrived (or were undone) while the library loaded are included (or left out).
				const next = mergeAnimations(queue);
				queue = [];
				if (!next) {
					// Everything waiting was undone before it was thrown: nothing will land.
					options.onSettled?.(0);
					break;
				}
				let timer: ReturnType<typeof setTimeout> | undefined;
				const cap = new Promise<void>((resolve) => (timer = setTimeout(resolve, maxThrowMs)));
				await Promise.race([renderer.throw(next), cap]).finally(() => clearTimeout(timer));
				if (mine !== generation) break;
				options.onSettled?.(queue.length);
				// Landed dice stay a moment, unless another roll is waiting.
				if (queue.length === 0) await pause(holdMs);
			}
		} catch {
			broken = true;
			queue = [];
			options.onFailed?.();
			options.onSettled?.(0);
		} finally {
			if (mine === generation) {
				clearStage();
				options.onActive?.(false);
				running = false;
			}
		}
	}

	return {
		play(animations) {
			if (broken || animations.length === 0 || !options.isEnabled()) return;
			queue = [...queue, ...animations];
			if (running) wake?.();
			else void run();
		},
		remove(rollIds) {
			if (rollIds.length === 0) return;
			const gone = new Set(rollIds);
			queue = queue.filter((a) => !gone.has(a.rollId));
		},
		stop() {
			generation++;
			queue = [];
			wake?.();
			if (running) {
				running = false;
				clearStage();
				options.onActive?.(false);
			}
			// Nothing queued will land now, so anything waiting on a landing is let go.
			options.onSettled?.(0);
		}
	};
}
