// A one-way signal from the 3D dice player to anything that should wait for the dice to land
// (the sound effects). The player says each time a throw ends; listeners never reach back.
export interface SettleSignal {
	/** A throw ended. `remaining` is how many animations are still waiting. */
	notify(remaining: number): void;
	/** Listen for landings. Returns the function that stops listening. */
	subscribe(listener: (remaining: number) => void): () => void;
}

export function createSettleSignal(): SettleSignal {
	const listeners = new Set<(remaining: number) => void>();
	return {
		notify(remaining) {
			for (const listener of [...listeners]) listener(remaining);
		},
		subscribe(listener) {
			listeners.add(listener);
			return () => listeners.delete(listener);
		}
	};
}

/** The page's one signal, shared by the dice overlay and the sound effects. */
export const diceSettled = createSettleSignal();
