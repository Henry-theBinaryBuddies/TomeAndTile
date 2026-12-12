// A request to open the how-to card again, from a button that lives somewhere else (the layout
// menu). It is a counter, so pressing the button twice is two requests.
import { writable } from 'svelte/store';

export const howToRequests = writable(0);

export function requestHowTo(): void {
	howToRequests.update((n) => n + 1);
}

/**
 * True while the how-to card is open. The map reads it so that the first Escape closes the card
 * and only a second one ends target picking, whichever page listener happens to run first.
 */
export const howToOpen = writable(false);
