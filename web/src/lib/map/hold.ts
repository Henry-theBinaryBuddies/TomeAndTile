// Lets the 3D dice ask the map to hold its attack effects back while the dice are over it.
// A store, so the dice overlay and the map (separate components) need not know each other.
import { writable } from 'svelte/store';

export const mapEffectsHeld = writable(false);

/** True while the 3D dice are over the map; false releases the held effects. */
export function holdMapEffects(held: boolean): void {
	mapEffectsHeld.set(held);
}
