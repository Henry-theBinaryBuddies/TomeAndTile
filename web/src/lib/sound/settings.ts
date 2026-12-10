// The "Sound effects" switch. Remembered in the browser (never sent anywhere), on by default
// at a moderate volume. A choice made on the switch is deliberate and wins over the default.
import { writable, type Readable } from 'svelte/store';

export const SOUND_EFFECTS_KEY = 'tt:sound-effects:v1';

/** Master volume, 0 to 1. Moderate: the effects sit under voices from the video panel. */
export const SOUND_VOLUME = 0.35;

type Storage = Pick<globalThis.Storage, 'getItem' | 'setItem'>;

export interface SoundEffectsSetting extends Readable<boolean> {
	set(on: boolean): void;
}

/** The saved choice, or on when there is none or storage cannot be read. */
export function loadSoundEffects(storage: Storage | undefined): boolean {
	try {
		const saved = storage?.getItem(SOUND_EFFECTS_KEY);
		if (saved === 'on') return true;
		if (saved === 'off') return false;
	} catch {
		// Blocked storage (private mode, cleared site data): use the default.
	}
	return true;
}

export function createSoundEffectsSetting(storage: Storage | undefined): SoundEffectsSetting {
	const { subscribe, set } = writable(loadSoundEffects(storage));
	return {
		subscribe,
		set(on) {
			set(on);
			try {
				storage?.setItem(SOUND_EFFECTS_KEY, on ? 'on' : 'off');
			} catch {
				// Not remembered; the switch still works for this visit.
			}
		}
	};
}

function pageStorage(): Storage | undefined {
	try {
		return typeof localStorage === 'undefined' ? undefined : localStorage;
	} catch {
		return undefined;
	}
}

let shared: SoundEffectsSetting | undefined;

/** The page's one switch, created on first use. */
export function getSoundEffectsSetting(): SoundEffectsSetting {
	shared ??= createSoundEffectsSetting(pageStorage());
	return shared;
}
