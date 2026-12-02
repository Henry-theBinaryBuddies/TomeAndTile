// The "Animate dice" switch. It is remembered in the browser (never sent anywhere) and starts
// off for anyone whose system asks for reduced motion. A choice the person made on the switch
// wins over that default, because it is deliberate.
import { writable, type Readable } from 'svelte/store';

export const ANIMATE_DICE_KEY = 'tt:animate-dice:v1';

type Storage = Pick<globalThis.Storage, 'getItem' | 'setItem'>;

export interface AnimateDiceSetting extends Readable<boolean> {
	set(on: boolean): void;
}

/** The saved choice, or the default when there is none or storage cannot be read. */
export function loadAnimateDice(storage: Storage | undefined, reducedMotion: boolean): boolean {
	try {
		const saved = storage?.getItem(ANIMATE_DICE_KEY);
		if (saved === 'on') return true;
		if (saved === 'off') return false;
	} catch {
		// Blocked storage (private mode, cleared site data): use the default.
	}
	return !reducedMotion;
}

export function createAnimateDiceSetting(
	storage: Storage | undefined,
	reducedMotion: boolean
): AnimateDiceSetting {
	const { subscribe, set } = writable(loadAnimateDice(storage, reducedMotion));
	return {
		subscribe,
		set(on) {
			set(on);
			try {
				storage?.setItem(ANIMATE_DICE_KEY, on ? 'on' : 'off');
			} catch {
				// Not remembered; the switch still works for this visit.
			}
		}
	};
}

function prefersReducedMotion(): boolean {
	try {
		return typeof matchMedia !== 'undefined' && matchMedia('(prefers-reduced-motion: reduce)').matches;
	} catch {
		return false;
	}
}

function pageStorage(): Storage | undefined {
	try {
		return typeof localStorage === 'undefined' ? undefined : localStorage;
	} catch {
		return undefined;
	}
}

let shared: AnimateDiceSetting | undefined;

/** The page's one switch, created on first use. */
export function getAnimateDiceSetting(): AnimateDiceSetting {
	shared ??= createAnimateDiceSetting(pageStorage(), prefersReducedMotion());
	return shared;
}
