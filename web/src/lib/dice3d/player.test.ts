import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createDicePlayer, type DiceRenderer } from './player';
import type { DiceAnimation } from './request';

const anim = (rollId: string): DiceAnimation => ({
	rollId,
	dice: [{ sides: 20, face: 7, dropped: false }]
});

function fakeRenderer() {
	const thrown: string[] = [];
	const renderer: DiceRenderer = {
		throw: vi.fn(async (a: DiceAnimation) => {
			thrown.push(a.rollId);
		}),
		clear: vi.fn()
	};
	return { renderer, thrown };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe('createDicePlayer', () => {
	it('never loads the library while the switch is off', async () => {
		const load = vi.fn();
		const player = createDicePlayer({ load, isEnabled: () => false });
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(10_000);
		expect(load).not.toHaveBeenCalled();
	});

	it('loads once, on the first animation, and throws what it was given', async () => {
		const { renderer, thrown } = fakeRenderer();
		const load = vi.fn(async () => renderer);
		const active: boolean[] = [];
		const player = createDicePlayer({
			load,
			isEnabled: () => true,
			onActive: (on) => active.push(on),
			holdMs: 1000
		});
		expect(load).not.toHaveBeenCalled();
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		expect(load).toHaveBeenCalledTimes(1);
		expect(thrown).toEqual(['a']);
		expect(active).toEqual([true]);
		await vi.advanceTimersByTimeAsync(1000);
		expect(renderer.clear).toHaveBeenCalled();
		expect(active).toEqual([true, false]);
		player.play([anim('b')]);
		await vi.advanceTimersByTimeAsync(0);
		expect(load).toHaveBeenCalledTimes(1);
		expect(thrown).toEqual(['a', 'b']);
	});

	it('merges everything waiting into one throw', async () => {
		const { renderer, thrown } = fakeRenderer();
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			holdMs: 100
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('b'), anim('c')]);
		player.play([anim('d')]);
		await vi.advanceTimersByTimeAsync(5000);
		expect(thrown).toEqual(['a', 'b+c+d']);
	});

	it('removes a waiting roll that was undone, but not the one playing', async () => {
		const { renderer, thrown } = fakeRenderer();
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			holdMs: 100
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('b'), anim('c')]);
		player.remove(['b', 'a']);
		await vi.advanceTimersByTimeAsync(5000);
		expect(thrown).toEqual(['a', 'c']);
	});

	it('stops and clears when told to', async () => {
		const { renderer, thrown } = fakeRenderer();
		const active: boolean[] = [];
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			onActive: (on) => active.push(on),
			holdMs: 5000
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('b')]);
		player.stop();
		await vi.advanceTimersByTimeAsync(10_000);
		expect(thrown).toEqual(['a']);
		expect(renderer.clear).toHaveBeenCalled();
		expect(active.at(-1)).toBe(false);
	});

	it('gives up quietly when the library fails to load', async () => {
		const load = vi.fn(async (): Promise<DiceRenderer> => {
			throw new Error('no webgl');
		});
		const active: boolean[] = [];
		const player = createDicePlayer({
			load,
			isEnabled: () => true,
			onActive: (on) => active.push(on)
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('b')]);
		await vi.advanceTimersByTimeAsync(0);
		expect(load).toHaveBeenCalledTimes(1);
		expect(active.at(-1)).toBe(false);
	});

	it('moves on when a throw never reports landing', async () => {
		const stuck: DiceRenderer = { throw: () => new Promise(() => {}), clear: vi.fn() };
		const active: boolean[] = [];
		const player = createDicePlayer({
			load: async () => stuck,
			isEnabled: () => true,
			onActive: (on) => active.push(on),
			maxThrowMs: 1000,
			holdMs: 500
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(1600);
		expect(active.at(-1)).toBe(false);
	});
});
