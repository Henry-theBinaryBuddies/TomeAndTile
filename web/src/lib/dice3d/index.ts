// The 3D dice animation, behind a small interface (see web/media for the pattern). The panels
// use this index only; the library itself is imported in library.ts and nowhere else.
export { rollToAnimation, mergeAnimations, toNotation, percentileFaces, MAX_DICE, type DiceAnimation, type ThrownDie } from './request';
export { createDicePlayer, type DicePlayer, type DiceRenderer, type DicePlayerOptions } from './player';
export { createRollWatcher, isShown, type RollWatcher } from './watcher';
export { createSettleSignal, diceSettled, type SettleSignal } from './settle';
export {
	ANIMATE_DICE_KEY,
	createAnimateDiceSetting,
	getAnimateDiceSetting,
	loadAnimateDice,
	type AnimateDiceSetting
} from './settings';
export { loadRenderer } from './library';
