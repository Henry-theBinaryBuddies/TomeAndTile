import { describe, expect, it } from 'vitest';
import { afterEach, vi } from 'vitest';
import {
	defaultMirror,
	flipButtonLabel,
	isBackCamera,
	loadFlip,
	saveFlip,
	showMirrored,
	watchFacing
} from './mirror';

function streamWith(facingMode: string | undefined) {
	return { getVideoTracks: () => [{ getSettings: () => ({ facingMode }) }] };
}
function memory() {
	const data = new Map<string, string>();
	return {
		data,
		getItem: (k: string) => data.get(k) ?? null,
		setItem: (k: string, v: string) => void data.set(k, v),
		removeItem: (k: string) => void data.delete(k)
	};
}
const broken = {
	getItem: () => {
		throw new Error('blocked');
	},
	setItem: () => {
		throw new Error('blocked');
	},
	removeItem: () => {
		throw new Error('blocked');
	}
};

describe('isBackCamera', () => {
	it('is true only for facingMode environment', () => {
		expect(isBackCamera({ srcObject: streamWith('environment') })).toBe(true);
		expect(isBackCamera({ srcObject: streamWith('user') })).toBe(false);
		expect(isBackCamera({ srcObject: streamWith(undefined) })).toBe(false);
	});
	it('treats no stream or no video track as a front camera', () => {
		expect(isBackCamera({ srcObject: null })).toBe(false);
		expect(isBackCamera({})).toBe(false);
		expect(isBackCamera({ srcObject: { getVideoTracks: () => [] } })).toBe(false);
	});
});

describe('mirroring', () => {
	it('mirrors only your own tile, never the back camera', () => {
		expect(defaultMirror(true, false)).toBe(true);
		expect(defaultMirror(true, true)).toBe(false);
		expect(defaultMirror(false, false)).toBe(false);
		expect(defaultMirror(false, true)).toBe(false);
	});
	it('the flip choice reverses the default', () => {
		expect(showMirrored(false, false, false)).toBe(false);
		expect(showMirrored(false, false, true)).toBe(true);
		expect(showMirrored(true, false, true)).toBe(false);
		expect(showMirrored(true, true, true)).toBe(true);
	});
});

describe('remembered flip', () => {
	it('is kept per participant', () => {
		const s = memory();
		saveFlip(s, 'a', true);
		expect(loadFlip(s, 'a')).toBe(true);
		expect(loadFlip(s, 'b')).toBe(false);
		saveFlip(s, 'a', false);
		expect(loadFlip(s, 'a')).toBe(false);
		expect(s.data.size).toBe(0);
	});
	it('survives missing or blocked storage', () => {
		expect(loadFlip(undefined, 'a')).toBe(false);
		expect(() => saveFlip(undefined, 'a', true)).not.toThrow();
		expect(loadFlip(broken, 'a')).toBe(false);
		expect(() => saveFlip(broken, 'a', true)).not.toThrow();
	});
	it('labels the button with the name', () => {
		expect(flipButtonLabel('Ana')).toBe('Flip video for Ana');
	});
});

describe('watchFacing', () => {
	afterEach(() => vi.unstubAllGlobals());

	function fakeElement(facing: string) {
		const listeners = new Map<string, Set<() => void>>();
		const el = {
			srcObject: streamWith(facing) as unknown,
			addEventListener: (n: string, f: () => void) => {
				if (!listeners.has(n)) listeners.set(n, new Set());
				listeners.get(n)!.add(f);
			},
			removeEventListener: (n: string, f: () => void) => void listeners.get(n)?.delete(f),
			fire: (n: string) => listeners.get(n)?.forEach((f) => f()),
			count: (n: string) => listeners.get(n)?.size ?? 0
		};
		return el;
	}

	it('re-checks on update and sees a switch to the back camera', () => {
		const queue: Array<() => void> = [];
		vi.stubGlobal('requestAnimationFrame', (cb: () => void) => queue.push(cb));
		vi.stubGlobal('cancelAnimationFrame', () => {});
		const el = fakeElement('user');
		const seen: boolean[] = [];
		const action = watchFacing(el as unknown as HTMLMediaElement, {
			version: 1,
			onChange: (b) => seen.push(b)
		});
		expect(seen.at(-1)).toBe(false);
		el.srcObject = streamWith('environment');
		action.update({ version: 2, onChange: (b) => seen.push(b) });
		expect(seen.at(-1)).toBe(true);
		// Late swap: the next frames still report the current camera.
		el.srcObject = streamWith('user');
		while (queue.length) queue.shift()!();
		expect(seen.at(-1)).toBe(false);
		el.srcObject = streamWith('environment');
		el.fire('playing');
		expect(seen.at(-1)).toBe(true);
		action.destroy();
		expect(el.count('playing')).toBe(0);
		expect(el.count('loadedmetadata')).toBe(0);
		expect(el.count('resize')).toBe(0);
	});

	it('picks up a camera switch that lands long after the queued frames', () => {
		vi.useFakeTimers();
		try {
			const queue: Array<() => void> = [];
			vi.stubGlobal('requestAnimationFrame', (cb: () => void) => queue.push(cb));
			vi.stubGlobal('cancelAnimationFrame', () => {});
			const el = fakeElement('user');
			const seen: boolean[] = [];
			const action = watchFacing(el as unknown as HTMLMediaElement, {
				version: 1,
				onChange: (b) => seen.push(b)
			});
			action.update({ version: 2, onChange: (b) => seen.push(b) });
			while (queue.length) queue.shift()!();
			expect(seen.at(-1)).toBe(false);
			// The new track lands hundreds of ms later, with no media event.
			vi.advanceTimersByTime(600);
			el.srcObject = streamWith('environment');
			expect(seen.at(-1)).toBe(false);
			vi.advanceTimersByTime(250);
			expect(seen.at(-1)).toBe(true);
			// Polling stops after about 3 s and on destroy.
			vi.advanceTimersByTime(5000);
			const n = seen.length;
			vi.advanceTimersByTime(1000);
			expect(seen.length).toBe(n);
			action.update({ version: 3, onChange: (b) => seen.push(b) });
			action.destroy();
			const m = seen.length;
			vi.advanceTimersByTime(1000);
			expect(seen.length).toBe(m);
		} finally {
			vi.useRealTimers();
		}
	});
});
