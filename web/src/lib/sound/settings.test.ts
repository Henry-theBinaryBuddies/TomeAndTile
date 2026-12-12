import { get } from 'svelte/store';
import { describe, expect, it } from 'vitest';
import { SOUND_EFFECTS_KEY, SOUND_VOLUME, createSoundEffectsSetting, loadSoundEffects } from './settings';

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

describe('loadSoundEffects', () => {
	it('is on by default, with or without storage', () => {
		expect(loadSoundEffects(memory())).toBe(true);
		expect(loadSoundEffects(undefined)).toBe(true);
	});

	it('uses a saved choice, and ignores junk', () => {
		expect(loadSoundEffects(memory({ [SOUND_EFFECTS_KEY]: 'off' }))).toBe(false);
		expect(loadSoundEffects(memory({ [SOUND_EFFECTS_KEY]: 'on' }))).toBe(true);
		expect(loadSoundEffects(memory({ [SOUND_EFFECTS_KEY]: 'loud' }))).toBe(true);
	});

	it('falls back to on when storage throws', () => {
		expect(loadSoundEffects(broken)).toBe(true);
	});
});

describe('createSoundEffectsSetting', () => {
	it('remembers the choice', () => {
		const storage = memory();
		const setting = createSoundEffectsSetting(storage);
		setting.set(false);
		expect(get(setting)).toBe(false);
		expect(storage.data[SOUND_EFFECTS_KEY]).toBe('off');
		expect(get(createSoundEffectsSetting(storage))).toBe(false);
	});

	it('still switches when storage cannot be written', () => {
		const setting = createSoundEffectsSetting(broken);
		setting.set(false);
		expect(get(setting)).toBe(false);
	});
});

it('keeps the volume moderate', () => {
	expect(SOUND_VOLUME).toBeGreaterThan(0);
	expect(SOUND_VOLUME).toBeLessThanOrEqual(0.5);
});
