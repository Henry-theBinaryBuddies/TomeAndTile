import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createDicePlayer, type DiceRenderer } from './player';
import type { DiceAnimation } from './request';

const anim = (rollId: string, sides = 20, dropped = false): DiceAnimation => ({
	rollId,
	dice: [{ sides, face: 7, dropped }]
});

function fakeRenderer() {
	const thrown: string[] = [];
	const animations: DiceAnimation[] = [];
	const renderer: DiceRenderer = {
		throw: vi.fn(async (a: DiceAnimation) => {
			thrown.push(a.rollId);
			animations.push(a);
		}),
		clear: vi.fn()
	};
	return { renderer, thrown, animations };
}

/** A renderer whose throws stay in the air until the test lets them land. */
function pendingRenderer() {
	const animations: DiceAnimation[] = [];
	const landers: Array<() => void> = [];
	const renderer: DiceRenderer = {
		throw: vi.fn(
			(a: DiceAnimation) =>
				new Promise<void>((resolve) => {
					animations.push(a);
					landers.push(resolve);
				})
		),
		clear: vi.fn()
	};
	return { renderer, animations, land: (i: number) => landers[i]() };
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

	it('throws the d20 and the d8 of an attack together', async () => {
		const { renderer, animations } = fakeRenderer();
		const player = createDicePlayer({ load: async () => renderer, isEnabled: () => true });
		player.play([anim('atk', 20), anim('dmg', 8)]);
		await vi.advanceTimersByTimeAsync(0);
		expect(renderer.throw).toHaveBeenCalledTimes(1);
		expect(animations[0].dice.map((d) => d.sides)).toEqual([20, 8]);
	});

	it('puts five rolls that arrive mid-throw into the next throw', async () => {
		const { renderer, animations, land } = pendingRenderer();
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			holdMs: 100,
			maxThrowMs: 60_000
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		for (const id of ['b', 'c', 'd', 'e', 'f']) player.play([anim(id)]);
		expect(renderer.throw).toHaveBeenCalledTimes(1);
		land(0);
		await vi.advanceTimersByTimeAsync(0);
		expect(renderer.throw).toHaveBeenCalledTimes(2);
		expect(animations[1].dice).toHaveLength(5);
		expect(animations[1].rollId).toBe('b+c+d+e+f');
	});

	it('caps a throw at 12 dice, kept dice first', async () => {
		const { renderer, animations, land } = pendingRenderer();
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			holdMs: 100,
			maxThrowMs: 60_000
		});
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('x1', 6, true), anim('x2', 6, true)]);
		for (let i = 0; i < 12; i++) player.play([anim(`k${i}`, 8)]);
		land(0);
		await vi.advanceTimersByTimeAsync(0);
		const dice = animations[1].dice;
		expect(dice).toHaveLength(12);
		expect(dice.every((d) => !d.dropped)).toBe(true);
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

	it('reports each landing with how many are still waiting', async () => {
		const { renderer, land } = pendingRenderer();
		const settled: number[] = [];
		const player = createDicePlayer({
			load: async () => renderer,
			isEnabled: () => true,
			onSettled: (n) => settled.push(n),
			holdMs: 500
		});
		// a and b go out as one throw; c arrives while it is in the air and waits for the next.
		player.play([anim('a'), anim('b')]);
		await vi.advanceTimersByTimeAsync(0);
		player.play([anim('c')]);
		land(0);
		await vi.advanceTimersByTimeAsync(0);
		expect(settled).toEqual([1]);
		land(1);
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

	it('lets waiting sounds go when every waiting roll is undone while the library loads', async () => {
		const settled: number[] = [];
		const { renderer } = fakeRenderer();
		let finishLoad: (r: DiceRenderer) => void = () => {};
		const player = createDicePlayer({
			load: () => new Promise<DiceRenderer>((resolve) => (finishLoad = resolve)),
			isEnabled: () => true,
			onSettled: (n) => settled.push(n)
		});
		player.play([anim('a')]);
		player.remove(['a']);
		finishLoad(renderer);
		await vi.advanceTimersByTimeAsync(0);
		expect(renderer.throw).not.toHaveBeenCalled();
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
		player.play([anim('a')]);
		await vi.advanceTimersByTimeAsync(0);
		// b waits for the next throw, then the switch turns off before it goes out.
		player.play([anim('b')]);
		on = false;
		land();
		await vi.advanceTimersByTimeAsync(0);
		expect(settled).toEqual([1, 0]);
	});
});
