// Display-only mirroring for video tiles. Nothing here changes what is sent to other people.
// Your own preview is mirrored like Zoom or Meet (not for a phone's back camera); a per-tile
// "Flip video" choice, remembered per participant, corrects a tile whose camera software
// already mirrors it. The two combine: a flip undoes the default.

type StorageLike = Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>;

const KEY_PREFIX = 'tt:video-flip:v1:';

/** The back camera of a phone (`facingMode` 'environment'). A missing value counts as front. */
export function isBackCamera(element: { srcObject?: unknown }): boolean {
	const stream = element.srcObject as { getVideoTracks?: () => MediaStreamTrack[] } | null | undefined;
	if (!stream || typeof stream.getVideoTracks !== 'function') return false;
	try {
		return stream.getVideoTracks()[0]?.getSettings?.().facingMode === 'environment';
	} catch {
		return false;
	}
}

/** Your own picture is mirrored by default, except from the back camera. Never anyone else's. */
export function defaultMirror(isLocal: boolean, backCamera: boolean): boolean {
	return isLocal && !backCamera;
}

/** Whether the tile's picture is drawn flipped: the default, reversed by the "Flip video" choice. */
export function showMirrored(isLocal: boolean, backCamera: boolean, flipped: boolean): boolean {
	return defaultMirror(isLocal, backCamera) !== flipped;
}

/** The remembered "Flip video" choice for one participant. Any storage failure means not flipped. */
export function loadFlip(storage: StorageLike | undefined, participantId: string): boolean {
	try {
		return storage?.getItem(KEY_PREFIX + participantId) === '1';
	} catch {
		return false;
	}
}

export function saveFlip(storage: StorageLike | undefined, participantId: string, flipped: boolean): void {
	try {
		if (flipped) storage?.setItem(KEY_PREFIX + participantId, '1');
		else storage?.removeItem(KEY_PREFIX + participantId);
	} catch {
		// Storage can be blocked or full; the choice then lasts only until the page closes.
	}
}

export function browserStorage(): StorageLike | undefined {
	try {
		return typeof localStorage === 'undefined' ? undefined : localStorage;
	} catch {
		return undefined;
	}
}

/** Fixed name: a toggle button's label must not change with its state, `aria-pressed` carries that. */
export function flipButtonLabel(name: string): string {
	return `Flip video for ${name}`;
}

/**
 * Svelte action: tells `onChange` whether the element is showing a back camera, now and whenever
 * the stream's metadata loads (the track is attached by the `track` action just before this runs).
 * Change `version` to check again. A camera switch mid-call swaps the track inside the same stream
 * without a metadata event, so each update also re-checks on the next two animation frames, and
 * 'playing' re-checks too.
 */
export function watchFacing(
	element: HTMLMediaElement,
	params: { version?: unknown; onChange: (back: boolean) => void }
) {
	let current = params;
	const check = () => current.onChange(isBackCamera(element));
	const frames: number[] = [];
	const raf = (globalThis as { requestAnimationFrame?: (cb: () => void) => number }).requestAnimationFrame;
	const caf = (globalThis as { cancelAnimationFrame?: (id: number) => void }).cancelAnimationFrame;
	function checkSoon() {
		if (typeof raf !== 'function') return;
		// The device switch may finish after the selection changes: look again after a frame or two.
		frames.push(
			raf(() => {
				check();
				frames.push(raf(check));
			})
		);
	}
	const events = ['loadedmetadata', 'resize', 'playing'];
	for (const name of events) element.addEventListener(name, check);
	check();
	checkSoon();
	return {
		update(next: typeof params) {
			current = next;
			check();
			checkSoon();
		},
		destroy() {
			for (const name of events) element.removeEventListener(name, check);
			if (typeof caf === 'function') for (const id of frames) caf(id);
		}
	};
}
