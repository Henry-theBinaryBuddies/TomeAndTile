import { get } from 'svelte/store';
import { describe, expect, it } from 'vitest';
import { ANIMATE_DICE_KEY, createAnimateDiceSetting, loadAnimateDice } from './settings';

const memory = (initial: Record<string, string> = {}) => {
	const data = { ...initial };
	return {
		data,
		getItem: (k: string) => data[k] ?? null,
		setItem: (k: string, v: string) => void (data[k] = v)
	};
};
const broken = {
	getItem: (): string | null => {
		throw new Error('blocked');
	},
	setItem: (): void => {
		throw new Error('blocked');
	}
};

describe('loadAnimateDice', () => {
	it('is on by default', () => {
		expect(loadAnimateDice(memory(), false)).toBe(true);
		expect(loadAnimateDice(undefined, false)).toBe(true);
	});

	it('is off by default when the system asks for reduced motion', () => {
		expect(loadAnimateDice(memory(), true)).toBe(false);
		expect(loadAnimateDice(undefined, true)).toBe(false);
	});

	it('uses the saved choice either way', () => {
		expect(loadAnimateDice(memory({ [ANIMATE_DICE_KEY]: 'off' }), false)).toBe(false);
		expect(loadAnimateDice(memory({ [ANIMATE_DICE_KEY]: 'on' }), true)).toBe(true);
	});

	it('ignores a saved value it does not know', () => {
		expect(loadAnimateDice(memory({ [ANIMATE_DICE_KEY]: 'maybe' }), false)).toBe(true);
	});

	it('falls back to the default when storage throws', () => {
		expect(loadAnimateDice(broken, false)).toBe(true);
		expect(loadAnimateDice(broken, true)).toBe(false);
	});
});

describe('createAnimateDiceSetting', () => {
	it('remembers the switch', () => {
		const storage = memory();
		const setting = createAnimateDiceSetting(storage, false);
		setting.set(false);
		expect(get(setting)).toBe(false);
		expect(storage.data[ANIMATE_DICE_KEY]).toBe('off');
		expect(get(createAnimateDiceSetting(storage, false))).toBe(false);
	});

	it('still switches when storage throws', () => {
		const setting = createAnimateDiceSetting(broken, false);
		expect(() => setting.set(false)).not.toThrow();
		expect(get(setting)).toBe(false);
	});
});
