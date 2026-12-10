import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Cue } from './events';
import { createCueScheduler, SETTLE_FALLBACK_MS } from './scheduler';

const batch: Cue[] = [
	{ sound: 'dice', delayMs: 0, awaitLanding: true },
	{ sound: 'crit', delayMs: 450 }
];

function setup(opts: { animate: boolean | (() => boolean); enabled?: () => boolean }) {
	const played: string[] = [];
	let listener: (remaining: number) => void = () => {};
	const unsubscribe = vi.fn();
	const scheduler = createCueScheduler({
		play: (c) => played.push(c.sound),
		isEnabled: opts.enabled ?? (() => true),
		willAnimate: typeof opts.animate === 'function' ? opts.animate : () => opts.animate as boolean,
		onSettled: (l) => {
			listener = l;
			return unsubscribe;
		}
	});
	return { scheduler, played, settle: (n: number) => listener(n), unsubscribe };
}

describe('createCueScheduler', () => {
	beforeEach(() => vi.useFakeTimers());
	afterEach(() => vi.useRealTimers());

	it('plays at once, with the usual spacing, when the dice will not animate', () => {
		const { scheduler, played } = setup({ animate: false });
		scheduler.schedule(batch);
		expect(played).toEqual(['dice']);
		vi.advanceTimersByTime(450);
		expect(played).toEqual(['dice', 'crit']);
	});

	it('holds a batch with dice until the throw lands, then spaces the outcome', () => {
		const { scheduler, played, settle } = setup({ animate: true });
		scheduler.schedule(batch);
		vi.advanceTimersByTime(5000);
		expect(played).toEqual([]);
		settle(0);
		expect(played).toEqual(['dice']);
		vi.advanceTimersByTime(450);
		expect(played).toEqual(['dice', 'crit']);
	});

	it('keeps waiting while more throws are queued', () => {
		const { scheduler, played, settle } = setup({ animate: true });
		scheduler.schedule(batch);
		settle(1);
		expect(played).toEqual([]);
		settle(0);
		expect(played).toEqual(['dice']);
	});

	it('does not hold a batch that has no dice', () => {
		const { scheduler, played } = setup({ animate: true });
		scheduler.schedule([{ sound: 'turn', delayMs: 0 }]);
		expect(played).toEqual(['turn']);
	});

	it('plays dice the 3D throw cannot show at once, even with the animation on', () => {
		const { scheduler, played } = setup({ animate: true });
		scheduler.schedule([
			{ sound: 'dice', delayMs: 0 },
			{ sound: 'hit', delayMs: 450 }
		]);
		expect(played).toEqual(['dice']);
		vi.advanceTimersByTime(450);
		expect(played).toEqual(['dice', 'hit']);
	});

	it('plays at once once the renderer has failed', () => {
		let failed = false;
		const { scheduler, played, settle } = setup({ animate: () => !failed });
		scheduler.schedule(batch);
		// The renderer fails: the player lets the held batch go and marks the signal failed.
		failed = true;
		settle(0);
		expect(played).toEqual(['dice']);
		scheduler.schedule(batch);
		expect(played).toEqual(['dice', 'dice']);
	});

	it('only a throw that never reports waits for the fallback', () => {
		const { scheduler, played } = setup({ animate: true });
		scheduler.schedule(batch);
		vi.advanceTimersByTime(SETTLE_FALLBACK_MS - 1);
		expect(played).toEqual([]);
		vi.advanceTimersByTime(1);
		expect(played).toEqual(['dice']);
	});

	it('stays silent when the switch is turned off while waiting', () => {
		let on = true;
		const { scheduler, played, settle } = setup({ animate: true, enabled: () => on });
		scheduler.schedule(batch);
		on = false;
		settle(0);
		vi.advanceTimersByTime(1000);
		expect(played).toEqual([]);
	});

	it('plays a held batch only once', () => {
		const { scheduler, played, settle } = setup({ animate: true });
		scheduler.schedule(batch);
		settle(0);
		settle(0);
		vi.advanceTimersByTime(SETTLE_FALLBACK_MS);
		expect(played).toEqual(['dice', 'crit']);
	});

	it('dispose cancels everything pending and stops listening', () => {
		const { scheduler, played, settle, unsubscribe } = setup({ animate: true });
		scheduler.schedule(batch);
		scheduler.dispose();
		settle(0);
		vi.advanceTimersByTime(SETTLE_FALLBACK_MS);
		expect(played).toEqual([]);
		expect(unsubscribe).toHaveBeenCalled();
	});
});
