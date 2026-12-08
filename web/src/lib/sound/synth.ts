// The sound effects themselves, made with the Web Audio API from oscillators and noise, so there
// are no audio files and no licences. Each sound is a few lines. Nothing here throws when Web
// Audio is missing or refuses to start: the game is silent then, and works the same.
import type { SoundId } from './events';
import { SOUND_VOLUME } from './settings';

type Make = () => AudioContext | null;

export interface SoundPlayer {
	/** Start the audio engine. Call it from a user gesture; browsers keep audio locked until then. */
	unlock(): void;
	/** Play a sound `delayMs` from now. Silent until unlocked, and when Web Audio is missing. */
	play(sound: SoundId, delayMs?: number): void;
}

/** The page's AudioContext, or null where there is none (old browsers, tests). */
export function defaultContextFactory(): AudioContext | null {
	try {
		const Ctor =
			globalThis.AudioContext ??
			(globalThis as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
		return Ctor ? new Ctor() : null;
	} catch {
		return null;
	}
}

interface Voice {
	ctx: AudioContext;
	out: AudioNode;
	noise: AudioBuffer;
	t: number;
}

/** A sine, triangle or similar tone that falls or rises in pitch while it fades out. */
function tone(v: Voice, at: number, type: OscillatorType, from: number, to: number, len: number, gain: number) {
	const osc = v.ctx.createOscillator();
	const g = v.ctx.createGain();
	osc.type = type;
	osc.frequency.setValueAtTime(from, v.t + at);
	osc.frequency.exponentialRampToValueAtTime(Math.max(to, 1), v.t + at + len);
	g.gain.setValueAtTime(gain, v.t + at);
	g.gain.exponentialRampToValueAtTime(0.0001, v.t + at + len);
	osc.connect(g).connect(v.out);
	osc.start(v.t + at);
	osc.stop(v.t + at + len + 0.02);
}

/** A burst of filtered noise that fades out. */
function burst(v: Voice, at: number, filter: BiquadFilterType, freq: number, len: number, gain: number) {
	const src = v.ctx.createBufferSource();
	const f = v.ctx.createBiquadFilter();
	const g = v.ctx.createGain();
	src.buffer = v.noise;
	f.type = filter;
	f.frequency.value = freq;
	g.gain.setValueAtTime(gain, v.t + at);
	g.gain.exponentialRampToValueAtTime(0.0001, v.t + at + len);
	src.connect(f).connect(g).connect(v.out);
	src.start(v.t + at);
	src.stop(v.t + at + len + 0.02);
}

const SOUNDS: Record<SoundId, (v: Voice) => void> = {
	// Dice landing: a short clatter of four clicks.
	dice(v) {
		[0, 0.07, 0.15, 0.27].forEach((at, i) => burst(v, at, 'bandpass', 2200 + i * 300, 0.05, 0.6 - i * 0.1));
	},
	// A hit: a low thump with a crack of noise.
	hit(v) {
		tone(v, 0, 'sine', 190, 55, 0.18, 0.9);
		burst(v, 0, 'lowpass', 1800, 0.07, 0.5);
	},
	// A miss: a quiet swish.
	miss(v) {
		burst(v, 0, 'highpass', 3000, 0.22, 0.3);
	},
	// A critical hit: a heavier thump and two bright rising notes.
	crit(v) {
		tone(v, 0, 'sine', 220, 50, 0.24, 1);
		burst(v, 0, 'lowpass', 2200, 0.1, 0.6);
		tone(v, 0.12, 'triangle', 660, 660, 0.18, 0.4);
		tone(v, 0.22, 'triangle', 990, 990, 0.3, 0.4);
	},
	// Your turn: two soft rising notes.
	turn(v) {
		tone(v, 0, 'sine', 523, 523, 0.16, 0.5);
		tone(v, 0.14, 'sine', 784, 784, 0.28, 0.5);
	},
	// Someone else's chat line: a soft tick.
	chat(v) {
		tone(v, 0, 'sine', 1300, 1100, 0.05, 0.25);
	}
};

function noiseBuffer(ctx: AudioContext): AudioBuffer {
	const buffer = ctx.createBuffer(1, Math.floor(ctx.sampleRate * 0.5), ctx.sampleRate);
	const data = buffer.getChannelData(0);
	for (let i = 0; i < data.length; i++) data[i] = Math.random() * 2 - 1;
	return buffer;
}

export function createSoundPlayer(make: Make = defaultContextFactory): SoundPlayer {
	let ctx: AudioContext | null = null;
	let master: GainNode | null = null;
	let noise: AudioBuffer | null = null;
	let failed = false;

	function start(): boolean {
		if (ctx) return true;
		if (failed) return false;
		try {
			ctx = make();
			if (!ctx) {
				failed = true;
				return false;
			}
			master = ctx.createGain();
			master.gain.value = SOUND_VOLUME;
			master.connect(ctx.destination);
			noise = noiseBuffer(ctx);
			return true;
		} catch {
			ctx = null;
			failed = true;
			return false;
		}
	}

	return {
		unlock() {
			try {
				if (!start() || !ctx) return;
				if (ctx.state === 'suspended') void ctx.resume().catch(() => {});
			} catch {
				// Audio stays locked; nothing to do.
			}
		},
		play(sound, delayMs = 0) {
			// Never started means no gesture yet: the browser would keep it silent anyway.
			if (!ctx || !master || !noise || ctx.state !== 'running') return;
			try {
				SOUNDS[sound]({ ctx, out: master, noise, t: ctx.currentTime + Math.max(0, delayMs) / 1000 });
			} catch {
				// A failed sound is a missing sound, never an error.
			}
		}
	};
}
