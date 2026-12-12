import { describe, expect, it } from 'vitest';
import {
	createHoldNotice,
	createStepThrottle,
	focusIsOnMap,
	NUDGE_INTERVAL_MS,
	shouldBlurOnMapPress,
	stepForKeyEvent,
	type KeyLike
} from './keys';

/** A stand-in for a DOM element: `closest` answers true for the selectors listed. */
function el(tagName: string, inside: string[] = []) {
	return {
		tagName,
		closest: (selector: string) => {
			const parts = selector.split(',').map((s) => s.trim());
			return parts.some((p) => inside.includes(p)) ? {} : null;
		}
	};
}

/** A key event; `k` is the physical key (`code`), which is what the handler reads. */
function key(k: string, extra: Partial<KeyLike> = {}): KeyLike {
	return {
		code: k,
		ctrlKey: false,
		altKey: false,
		metaKey: false,
		target: el('BODY'),
		...extra
	};
}

describe('stepForKeyEvent', () => {
	it('maps the arrow keys and WASD to one-cell steps', () => {
		expect(stepForKeyEvent(key('ArrowUp'))).toEqual({ dx: 0, dy: -1 });
		expect(stepForKeyEvent(key('ArrowDown'))).toEqual({ dx: 0, dy: 1 });
		expect(stepForKeyEvent(key('ArrowLeft'))).toEqual({ dx: -1, dy: 0 });
		expect(stepForKeyEvent(key('ArrowRight'))).toEqual({ dx: 1, dy: 0 });
		expect(stepForKeyEvent(key('KeyW'))).toEqual({ dx: 0, dy: -1 });
		expect(stepForKeyEvent(key('KeyA'))).toEqual({ dx: -1, dy: 0 });
		expect(stepForKeyEvent(key('KeyS'))).toEqual({ dx: 0, dy: 1 });
		expect(stepForKeyEvent(key('KeyD'))).toEqual({ dx: 1, dy: 0 });
	});

	it('goes by the key position, not the letter it types', () => {
		// AZERTY: the key in the W position types "z"; the key typing "w" is elsewhere.
		const azertyUp = { ...key('KeyW'), key: 'z' };
		expect(stepForKeyEvent(azertyUp)).toEqual({ dx: 0, dy: -1 });
		const typesW = { ...key('KeyZ'), key: 'w' };
		expect(stepForKeyEvent(typesW)).toBeNull();
		// Dvorak: the D position types "e".
		const dvorakRight = { ...key('KeyD'), key: 'e' };
		expect(stepForKeyEvent(dvorakRight)).toEqual({ dx: 1, dy: 0 });
	});

	it('ignores other keys', () => {
		for (const k of ['KeyQ', 'Enter', 'Space', 'Escape', 'Tab', 'toString', '']) {
			expect(stepForKeyEvent(key(k))).toBeNull();
		}
	});

	it('ignores shortcuts with ctrl, alt or meta, composing text and handled events', () => {
		expect(stepForKeyEvent(key('KeyA', { ctrlKey: true }))).toBeNull();
		expect(stepForKeyEvent(key('KeyA', { altKey: true }))).toBeNull();
		expect(stepForKeyEvent(key('ArrowLeft', { metaKey: true }))).toBeNull();
		expect(stepForKeyEvent(key('KeyD', { isComposing: true }))).toBeNull();
		expect(stepForKeyEvent(key('KeyD', { defaultPrevented: true }))).toBeNull();
	});

	it('ignores keys typed into inputs, textareas, selects and editable areas', () => {
		for (const tag of ['INPUT', 'TEXTAREA', 'SELECT']) {
			expect(stepForKeyEvent(key('KeyW', { target: el(tag) }))).toBeNull();
		}
		expect(stepForKeyEvent(key('KeyW', { target: el('DIV', ['[contenteditable]']) }))).toBeNull();
	});

	it('ignores keys while focus is on a panel control', () => {
		expect(stepForKeyEvent(key('ArrowLeft', { target: el('BUTTON') }))).toBeNull();
		expect(stepForKeyEvent(key('ArrowLeft', { target: el('SPAN', ['button']) }))).toBeNull();
		expect(stepForKeyEvent(key('KeyD', { target: el('A') }))).toBeNull();
		expect(stepForKeyEvent(key('KeyD', { target: el('DIV') }))).toBeNull();
	});
});

describe('focusIsOnMap', () => {
	it('accepts the page and the map', () => {
		expect(focusIsOnMap(null)).toBe(true);
		expect(focusIsOnMap(el('BODY'))).toBe(true);
		expect(focusIsOnMap(el('HTML'))).toBe(true);
		expect(focusIsOnMap(el('CANVAS', ['#map']))).toBe(true);
	});

	it('refuses a map child that has its own keys', () => {
		expect(focusIsOnMap(el('INPUT', ['#map', 'input']))).toBe(false);
	});
});

describe('createStepThrottle', () => {
	function setup(interval?: number) {
		let clock = 1000;
		let accept = true;
		const sent: Array<[number, number]> = [];
		const step = createStepThrottle(
			(dx, dy) => {
				if (!accept) return false;
				sent.push([dx, dy]);
				return true;
			},
			() => clock,
			interval
		);
		return {
			sent,
			step,
			accept: (v: boolean) => {
				accept = v;
			},
			at: (t: number) => {
				clock = t;
			}
		};
	}

	it('sends the first step at once and repeats about six a second after that', () => {
		const t = setup();
		expect(t.step({ dx: 1, dy: 0 })).toBe('sent');
		t.at(1050);
		expect(t.step({ dx: 1, dy: 0 }, true)).toBe('dropped');
		t.at(1000 + NUDGE_INTERVAL_MS - 1);
		expect(t.step({ dx: 1, dy: 0 }, true)).toBe('dropped');
		t.at(1000 + NUDGE_INTERVAL_MS);
		expect(t.step({ dx: 0, dy: 1 }, true)).toBe('sent');
		expect(t.sent).toEqual([
			[1, 0],
			[0, 1]
		]);
	});

	it('sends every fresh press, even quick taps 100 ms apart', () => {
		const t = setup();
		expect(t.step({ dx: 1, dy: 0 }, false)).toBe('sent');
		t.at(1100);
		expect(t.step({ dx: 1, dy: 0 }, false)).toBe('sent');
		t.at(1200);
		expect(t.step({ dx: 1, dy: 0 })).toBe('sent');
		expect(t.sent).toEqual([
			[1, 0],
			[1, 0],
			[1, 0]
		]);
	});

	it('throttles a repeat that follows a fresh press', () => {
		const t = setup();
		expect(t.step({ dx: 1, dy: 0 })).toBe('sent');
		t.at(1033);
		expect(t.step({ dx: 1, dy: 0 }, true)).toBe('dropped');
	});

	it('limits a held key (30 repeats a second) to the interval', () => {
		const t = setup();
		let sentCount = 0;
		for (let ms = 0; ms < 3000; ms += 33) {
			t.at(1000 + ms);
			// The first event is the press itself; the rest are the key repeating.
			if (t.step({ dx: 1, dy: 0 }, ms > 0) === 'sent') sentCount++;
		}
		// 3 seconds at 6 a second, plus the first.
		expect(sentCount).toBeLessThanOrEqual(19);
		expect(sentCount).toBeGreaterThanOrEqual(15);
	});

	it('does not freeze when the clock goes backwards', () => {
		const t = setup();
		t.step({ dx: 1, dy: 0 });
		t.at(10);
		expect(t.step({ dx: 1, dy: 0 })).toBe('sent');
	});

	it('does not use up the slot when the step is refused', () => {
		const t = setup();
		t.accept(false);
		expect(t.step({ dx: 1, dy: 0 })).toBe('refused');
		// Selected now: the very next press goes out, with no wait.
		t.accept(true);
		expect(t.step({ dx: 1, dy: 0 })).toBe('sent');
		expect(t.sent).toEqual([[1, 0]]);
	});
});

describe('shouldBlurOnMapPress', () => {
	it('releases focus held by any element outside the map', () => {
		for (const tag of ['INPUT', 'TEXTAREA', 'BUTTON', 'A', 'DIV']) {
			expect(shouldBlurOnMapPress(el(tag))).toBe(true);
		}
		// The Splitter and panel grips are tabindex elements, not form controls.
		expect(shouldBlurOnMapPress(el('DIV'))).toBe(true);
	});

	it('leaves the page and anything inside the map alone', () => {
		expect(shouldBlurOnMapPress(el('BODY'))).toBe(false);
		expect(shouldBlurOnMapPress(el('HTML'))).toBe(false);
		expect(shouldBlurOnMapPress(el('CANVAS', ['#map']))).toBe(false);
		expect(shouldBlurOnMapPress(null)).toBe(false);
	});
});

describe('createHoldNotice', () => {
	it('shows a held-back step once per key hold, not once per repeat', () => {
		const notice = createHoldNotice();
		expect(notice('KeyD', false, true)).toBe(true);
		expect(notice('KeyD', true, true)).toBe(false);
		expect(notice('KeyD', true, true)).toBe(false);
		// Released and pressed again: a new hold.
		expect(notice('KeyD', false, true)).toBe(true);
	});

	it('shows nothing for steps that were not held back', () => {
		const notice = createHoldNotice();
		expect(notice('KeyD', false, false)).toBe(false);
		expect(notice('KeyD', true, false)).toBe(false);
	});

	it('shows it when a hold that was moving the token starts being held back', () => {
		const notice = createHoldNotice();
		expect(notice('KeyD', false, true)).toBe(true);
		// The next hold moves at first (the turn came), then is held back (the turn ended).
		expect(notice('KeyD', false, false)).toBe(false);
		expect(notice('KeyD', true, false)).toBe(false);
		expect(notice('KeyD', true, true)).toBe(true);
		expect(notice('KeyD', true, true)).toBe(false);
	});

	it('treats a press of another key as a new hold', () => {
		const notice = createHoldNotice();
		expect(notice('KeyD', false, true)).toBe(true);
		expect(notice('ArrowUp', false, true)).toBe(true);
		expect(notice('ArrowUp', true, true)).toBe(false);
	});
});
