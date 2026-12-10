// Sound effects for the table (#219): decided by pure functions in events.ts, made by the Web
// Audio API in synth.ts, switched on and off by settings.ts. The panels use this index only.
export {
	arrangeCues,
	createSoundWatcher,
	outcomeSound,
	OUTCOME_DELAY_MS,
	TURN_DELAY_MS,
	type Cue,
	type SoundId,
	type SoundWatcher
} from './events';
export { createCueScheduler, SETTLE_FALLBACK_MS, type CueScheduler, type CueSchedulerOptions } from './scheduler';
export { createSoundPlayer, defaultContextFactory, type SoundPlayer } from './synth';
export {
	SOUND_EFFECTS_KEY,
	SOUND_VOLUME,
	createSoundEffectsSetting,
	getSoundEffectsSetting,
	loadSoundEffects,
	type SoundEffectsSetting
} from './settings';
