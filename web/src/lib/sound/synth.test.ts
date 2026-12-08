import { describe, expect, it, vi } from 'vitest';
import type { SoundId } from './events';
import { createSoundPlayer } from './synth';

const ALL: SoundId[] = ['dice', 'hit', 'miss', 'crit', 'turn', 'chat'];

/** Just enough of an AudioContext to count what the sounds ask for. */
function fakeContext(state: AudioContextState = 'suspended') {
	const node = () => ({
		gain: { value: 1, setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() },
		frequency: { value: 0, setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() },
		connect: vi.fn((to: unknown) => to),
		start: vi.fn(),
		stop: vi.fn()
	});
	const ctx = {
		state,
		currentTime: 10,
		sampleRate: 8000,
		destination: {},
		resume: vi.fn(() => {
			ctx.state = 'running';
			return Promise.resolve();
		}),
		createGain: vi.fn(node),
		createOscillator: vi.fn(node),
		createBiquadFilter: vi.fn(node),
		createBufferSource: vi.fn(node),
		createBuffer: vi.fn((_c: number, length: number) => ({ getChannelData: () => new Float32Array(length) }))
	};
	return ctx;
}
const asContext = (c: ReturnType<typeof fakeContext>) => c as unknown as AudioContext;

describe('createSoundPlayer', () => {
	it('does not throw when Web Audio is missing', () => {
		const player = createSoundPlayer(() => null);
		expect(() => {
			player.unlock();
			for (const s of ALL) player.play(s);
		}).not.toThrow();
	});

	it('does not throw when making the context throws', () => {
		const player = createSoundPlayer(() => {
			throw new Error('no audio');
		});
		expect(() => {
			player.unlock();
			player.play('hit');
		}).not.toThrow();
	});

	it('is silent until unlocked, then starts the engine and resumes it', () => {
		const ctx = fakeContext();
		const make = vi.fn(() => asContext(ctx));
		const player = createSoundPlayer(make);
		player.play('hit');
		expect(make).not.toHaveBeenCalled();
		player.unlock();
		player.unlock();
		expect(make).toHaveBeenCalledTimes(1);
		expect(ctx.resume).toHaveBeenCalled();
	});

	it.each(ALL)('plays %s with real nodes, scheduled from the context clock', (sound) => {
		const ctx = fakeContext('running');
		const player = createSoundPlayer(() => asContext(ctx));
		player.unlock();
		player.play(sound, 500);
		const started = [...ctx.createOscillator.mock.results, ...ctx.createBufferSource.mock.results];
		expect(started.length).toBeGreaterThan(0);
		for (const r of started) {
			const start = (r.value as { start: ReturnType<typeof vi.fn> }).start;
			expect(start).toHaveBeenCalled();
			expect(start.mock.calls[0][0]).toBeGreaterThanOrEqual(10.5);
		}
	});

	it('swallows an error thrown while a sound is made', () => {
		const ctx = fakeContext('running');
		const player = createSoundPlayer(() => asContext(ctx));
		player.unlock();
		ctx.createOscillator.mockImplementation(() => {
			throw new Error('boom');
		});
		expect(() => player.play('chat')).not.toThrow();
	});

	it('does not play on a closed context', () => {
		const ctx = fakeContext('closed');
		const player = createSoundPlayer(() => asContext(ctx));
		player.unlock();
		player.play('hit');
		expect(ctx.createOscillator).not.toHaveBeenCalled();
	});
});
