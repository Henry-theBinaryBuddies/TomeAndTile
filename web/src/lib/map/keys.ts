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
	key: string;
	ctrlKey: boolean;
	altKey: boolean;
	metaKey: boolean;
	isComposing?: boolean;
	defaultPrevented?: boolean;
	target: unknown;
}

const STEPS: Record<string, Step> = {
	arrowup: { dx: 0, dy: -1 },
	w: { dx: 0, dy: -1 },
	arrowdown: { dx: 0, dy: 1 },
	s: { dx: 0, dy: 1 },
	arrowleft: { dx: -1, dy: 0 },
	a: { dx: -1, dy: 0 },
	arrowright: { dx: 1, dy: 0 },
	d: { dx: 1, dy: 0 }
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
 * keeps its own use of the arrow keys and letters. Clicking the map leaves focus on the
 * page body, so this is the normal state after selecting a token.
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

/** The step a key press asks for, or null if it is not for the map. */
export function stepForKeyEvent(e: KeyLike): Step | null {
	if (e.defaultPrevented || e.isComposing) return null;
	if (e.ctrlKey || e.altKey || e.metaKey) return null;
	const step = STEPS[e.key.toLowerCase()];
	if (!step || !focusIsOnMap(e.target)) return null;
	return step;
}

/**
 * Passes a step on at most once per `NUDGE_INTERVAL_MS`. A key held down repeats faster than
 * that, and the extra presses are dropped, not queued, so the token stops when the key is
 * released. `now` is the clock in milliseconds.
 */
export function createStepThrottle(
	send: (dx: number, dy: number) => void,
	now: () => number,
	intervalMs: number = NUDGE_INTERVAL_MS
): (step: Step) => boolean {
	let last = Number.NEGATIVE_INFINITY;
	return (step) => {
		const t = now();
		// A clock that went backwards must not freeze the keys.
		if (t >= last && t - last < intervalMs) return false;
		last = t;
		send(step.dx, step.dy);
		return true;
	};
}
