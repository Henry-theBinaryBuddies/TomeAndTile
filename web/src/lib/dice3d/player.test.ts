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

	it('plays a waiting roll at once instead of holding the landed dice', async () => {
		const { renderer, thrown } = fakeRenderer();
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			holdMs: 60_000
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('b')]);
		await vi.advanceTimersByTimeAsync(0);
		expect(thrown).toEqual(['a', 'b']);
	});

	it('does not stack a long run of rolls', async () => {
		const { renderer, thrown } = fakeRenderer();
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			holdMs: 100,
			maxQueue: 2
		});
		player.play(Array.from({ length: 20 }, (_, i) => anim(`r${i}`)));
		await vi.advanceTimersByTimeAsync(5000);
		expect(thrown).toEqual(['r18', 'r19']);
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

	it('reports each landing with how many are still waiting', async () => {
		const { renderer } = fakeRenderer();
		const settled: number[] = [];
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			onSettled: (n) => settled.push(n),
			holdMs: 500
		});
		player.play([anim('a'), anim('b')]);
		await vi.advanceTimersByTimeAsync(0);
		expect(settled).toEqual([1, 0]);
	});

	it('reports a landing when the cap runs out on a stuck throw', async () => {
		const stuck: DiceRenderer = { throw: () => new Promise(() => {}), clear: vi.fn() };
		const settled: number[] = [];
		const player = createDicePlayer({
			load: async () => stuck,
			isEnabled: () => true,
			onSettled: (n) => settled.push(n),
			maxThrowMs: 1000,
			holdMs: 500
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(999);
		expect(settled).toEqual([]);
		await vi.advanceTimersByTimeAsync(1);
		expect(settled).toEqual([0]);
	});

	it('lets waiting sounds go when the renderer cannot load', async () => {
		const settled: number[] = [];
		const player = createDicePlayer({
			load: async () => {
				throw new Error('no webgl');
			},
			isEnabled: () => true,
			onSettled: (n) => settled.push(n)
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		expect(settled).toEqual([0]);
	});

	it('reports the failure once, and later rolls neither load nor wait', async () => {
		const load = vi.fn(async (): Promise<DiceRenderer> => {
			throw new Error('no webgl');
		});
		const onFailed = vi.fn();
		const player = createDicePlayer({ load, isEnabled: () => true, onFailed });
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('b')]);
		await vi.advanceTimersByTimeAsync(10_000);
		expect(onFailed).toHaveBeenCalledTimes(1);
		expect(load).toHaveBeenCalledTimes(1);
	});

	it('lets waiting sounds go when stopped mid-throw', async () => {
		const stuck: DiceRenderer = { throw: () => new Promise(() => {}), clear: vi.fn() };
		const settled: number[] = [];
		const player = createDicePlayer({
			load: async () => stuck,
			isEnabled: () => true,
			onSettled: (n) => settled.push(n)
		});
		player.play([anim('a'), anim('b')]);
		await vi.advanceTimersByTimeAsync(100);
		player.stop();
		expect(settled).toEqual([0]);
		await vi.advanceTimersByTimeAsync(10_000);
		expect(settled).toEqual([0]);
	});

	it('lets waiting sounds go when the switch turns off before a queued throw', async () => {
		let on = true;
		const settled: number[] = [];
		const { renderer } = fakeRenderer();
		let land: () => void = () => {};
		renderer.throw = () => new Promise<void>((resolve) => (land = resolve));
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => on,
			onSettled: (n) => settled.push(n)
		});
		player.play([anim('a'), anim('b')]);
		await vi.advanceTimersByTimeAsync(0);
		on = false;
		land();
		await vi.advanceTimersByTimeAsync(0);
		expect(settled).toEqual([1, 0]);
	});
});
