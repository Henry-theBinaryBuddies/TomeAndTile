// Keyboard moves for the selected token: the arrow keys and W A S D (#217). This file only
// decides which key presses count and how often they are passed on. The renderer works out
// the destination and sends the move (crates/renderer/README.md, "Keyboard steps"); nothing
// here knows a rule or moves a token.

/** About 6 steps a second; the server accepts 20 intents a second. */
export const NUDGE_INTERVAL_MS = 1000 / 6;

/** A step in grid cells: right and down are positive. */
export interface Step {
	dx: -1 | 0 | 1;
	dy: -1 | 0 | 1;
}

/** The parts of a keyboard event this file reads. */
export interface KeyLike {
	/** The physical key (`KeyboardEvent.code`), so WASD keeps its place on any layout. */
	code: string;
	ctrlKey: boolean;
	altKey: boolean;
	metaKey: boolean;
	isComposing?: boolean;
	defaultPrevented?: boolean;
	/** True when the press is the key repeating while held (`KeyboardEvent.repeat`). */
	repeat?: boolean;
	target: unknown;
}

// Keyed by e.code (the key's place on the keyboard), not e.key (what it types).
const STEPS: Record<string, Step> = {
	ArrowUp: { dx: 0, dy: -1 },
	KeyW: { dx: 0, dy: -1 },
	ArrowDown: { dx: 0, dy: 1 },
	KeyS: { dx: 0, dy: 1 },
	ArrowLeft: { dx: -1, dy: 0 },
	KeyA: { dx: -1, dy: 0 },
	ArrowRight: { dx: 1, dy: 0 },
	KeyD: { dx: 1, dy: 0 }
};

const OWN_KEYS =
	'input, textarea, select, button, a, [contenteditable], [role="slider"], [role="textbox"]';

interface ElementLike {
	tagName?: string;
	closest?: (selector: string) => unknown;
}

/**
 * Keys count only while focus is on the page itself or on the map. Focus on anything
 * else (a text box, a select, a button or slider in a panel, a link, an editable area)
 * keeps its own use of the arrow keys and letters. A click on the map takes focus out of
 * any text box (the map blurs it), so this is the normal state after selecting a token.
 */
export function focusIsOnMap(target: unknown): boolean {
	if (target === null || typeof target !== 'object') return true;
	const el = target as ElementLike;
	const tag = (el.tagName ?? '').toLowerCase();
	// The page itself (or the document) is not an element that has its own keys.
	if (tag === 'body' || tag === 'html' || tag === '') return true;
	if (typeof el.closest !== 'function' || el.closest('#map') === null) return false;
	return el.closest(OWN_KEYS) === null;
}

/**
 * Whether a press on the map should take focus off the element that has it. Anything outside
 * the map goes (a text box, a button, a link, a panel grip, the Splitter), so focus returns to
 * the page and `focusIsOnMap` accepts the next key. The renderer stops the default on
 * pointerdown, so the browser would otherwise leave focus where it was. Focus already on the
 * page or inside the map stays put.
 */
export function shouldBlurOnMapPress(active: unknown): boolean {
	if (active === null || typeof active !== 'object') return false;
	const el = active as ElementLike;
	const tag = (el.tagName ?? '').toLowerCase();
	if (tag === 'body' || tag === 'html' || tag === '') return false;
	if (typeof el.closest !== 'function') return false;
	return el.closest('#map') === null;
}

/** The step a key press asks for, or null if it is not for the map. */
export function stepForKeyEvent(e: KeyLike): Step | null {
	if (e.defaultPrevented || e.isComposing) return null;
	if (e.ctrlKey || e.altKey || e.metaKey) return null;
	const step = Object.hasOwn(STEPS, e.code) ? STEPS[e.code] : undefined;
	if (!step || !focusIsOnMap(e.target)) return null;
	return step;
}

/**
 * Each fresh press is one step and always goes to `send`. A key held down repeats about 30
 * times a second; those repeats (`repeat` true, from `KeyboardEvent.repeat`) are passed on at
 * most once per `NUDGE_INTERVAL_MS` after the last step that went out. Extra repeats are
 * dropped, not queued, so the token stops when the key is released. Human tapping speed
 * keeps fresh presses well under the server's 20 intents a second. `now` is the clock in
 * milliseconds.
 *
 * `send` says whether a step really went out. Only then does the press use up the slot:
 * a refused step (nothing selected, not allowed) leaves the next repeat free to try.
 * The result is 'sent', 'dropped' (a held key's repeat within the interval) or 'refused'.
 */
export type StepResult = 'sent' | 'dropped' | 'refused';

export function createStepThrottle(
	send: (dx: number, dy: number) => boolean,
	now: () => number,
	intervalMs: number = NUDGE_INTERVAL_MS
): (step: Step, repeat?: boolean) => StepResult {
	let last = Number.NEGATIVE_INFINITY;
	return (step, repeat = false) => {
		const t = now();
		// A clock that went backwards must not freeze the keys.
		if (repeat && t >= last && t - last < intervalMs) return 'dropped';
		if (!send(step.dx, step.dy)) return 'refused';
		last = t;
		return 'sent';
	};
}

/**
 * Decides when a step held back as not allowed (#208) shows its notice: once per key hold, the
 * way one refusal from the server would show, not again for each of the key's repeats. Call it
 * for every step a key press asks for, with `refused` true when the step was held back. A fresh
 * press starts a new hold, so the next hold shows the notice again. Returns true to show it.
 */
export function createHoldNotice(): (key: string, repeat: boolean, refused: boolean) => boolean {
	let shownFor: string | null = null;
	return (key, repeat, refused) => {
		if (!repeat) shownFor = null;
		if (!refused || shownFor === key) return false;
		shownFor = key;
		return true;
	};
}
