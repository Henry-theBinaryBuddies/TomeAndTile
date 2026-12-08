import { describe, expect, it } from 'vitest';
import { defaultMirror, flipButtonLabel, isBackCamera, loadFlip, saveFlip, showMirrored } from './mirror';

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
		expect(flipButtonLabel('Ana', false)).toBe('Flip video for Ana');
		expect(flipButtonLabel('Ana', true)).toBe('Unflip video for Ana');
	});
});
