// A request to open the how-to card again, from a button that lives somewhere else (the layout
// menu). It is a counter, so pressing the button twice is two requests.
import { writable } from 'svelte/store';

export const howToRequests = writable(0);

export function requestHowTo(): void {
	howToRequests.update((n) => n + 1);
}
