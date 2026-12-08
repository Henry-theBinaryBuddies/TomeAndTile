// The only file that imports `@3d-dice/dice-box-threejs` (tools/check-deps.sh enforces it). It is
// reached with a dynamic import, so the library is a separate chunk that the page downloads
// when the first roll is animated and not before. No library type leaves this file.
//
// Why this package and not `@3d-dice/dice-box`: only this one can be told which face each
// die must land on (`2d6@4,2`), so the dice show the server's numbers (ADR 0006). It draws
// plain coloured dice and needs no texture, sound, worker or wasm file, so the build has no
// extra static assets and the page's content security policy needs no change.
import type { DiceRenderer } from './player';
import { toNotation, type DiceAnimation } from './request';

/** The few parts of the library this file uses. */
interface Box {
	diceList: Array<{ material: unknown }>;
	initialize(): Promise<void>;
	roll(notation: string): Promise<unknown>;
	clearDice(): void;
}

/** How faded a die the server dropped looks. */
const DROPPED_OPACITY = 0.3;

// One colour for every die. The face numbers stay readable on it.
const DICE_COLORS = {
	name: 'tome-and-tile',
	foreground: '#1d1a16',
	background: '#f1e6cf',
	outline: 'none',
	texture: 'none',
	material: 'plastic'
};

interface Fadeable {
	clone(): Fadeable;
	transparent: boolean;
	opacity: number;
}

/** Fade one die. Its materials are copied first, because dice of one type share theirs. */
function fade(die: { material: unknown }): void {
	const faded = (m: Fadeable) => {
		const copy = m.clone();
		copy.transparent = true;
		copy.opacity = DROPPED_OPACITY;
		return copy;
	};
	die.material = Array.isArray(die.material)
		? die.material.map(faded)
		: faded(die.material as Fadeable);
}

/**
 * Create the 3D stage inside the element matching `selector` and return the renderer for it.
 * The element must be in the page and have a size, because the library reads it.
 */
export async function loadRenderer(selector: string): Promise<DiceRenderer> {
	const { default: DiceBox } = await import('@3d-dice/dice-box-threejs');
	const box = new DiceBox(selector, {
		assetPath: '/',
		sounds: false,
		shadows: false,
		// Heavier gravity and a softer throw so the dice fall and settle sooner (#215, tuned by eye).
		gravity_multiplier: 700,
		strength: 0.7,
		theme_customColorset: DICE_COLORS
	}) as Box;
	await box.initialize();
	return {
		async throw(animation: DiceAnimation) {
			const { notation, ordered } = toNotation(animation);
			// `roll` spawns the dice before it returns its promise, so they can be faded at once.
			const landing = box.roll(notation);
			ordered.forEach((die, i) => {
				const spawned = box.diceList[i];
				if (die.dropped && spawned) fade(spawned);
			});
			await landing;
		},
		clear() {
			box.clearDice();
		}
	};
}
