import { describe, expect, it } from 'vitest';
import {
	createStepThrottle,
	focusIsOnMap,
	NUDGE_INTERVAL_MS,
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

function key(k: string, extra: Partial<KeyLike> = {}): KeyLike {
	return {
		key: k,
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
		expect(stepForKeyEvent(key('w'))).toEqual({ dx: 0, dy: -1 });
		expect(stepForKeyEvent(key('a'))).toEqual({ dx: -1, dy: 0 });
		expect(stepForKeyEvent(key('s'))).toEqual({ dx: 0, dy: 1 });
		expect(stepForKeyEvent(key('d'))).toEqual({ dx: 1, dy: 0 });
		// Caps lock or shift.
		expect(stepForKeyEvent(key('W'))).toEqual({ dx: 0, dy: -1 });
	});

	it('ignores other keys', () => {
		for (const k of ['q', 'Enter', ' ', 'Escape', 'Tab', 'w1', '']) {
			expect(stepForKeyEvent(key(k))).toBeNull();
		}
	});

	it('ignores shortcuts with ctrl, alt or meta, composing text and handled events', () => {
		expect(stepForKeyEvent(key('a', { ctrlKey: true }))).toBeNull();
		expect(stepForKeyEvent(key('a', { altKey: true }))).toBeNull();
		expect(stepForKeyEvent(key('ArrowLeft', { metaKey: true }))).toBeNull();
		expect(stepForKeyEvent(key('d', { isComposing: true }))).toBeNull();
		expect(stepForKeyEvent(key('d', { defaultPrevented: true }))).toBeNull();
	});

	it('ignores keys typed into inputs, textareas, selects and editable areas', () => {
		for (const tag of ['INPUT', 'TEXTAREA', 'SELECT']) {
			expect(stepForKeyEvent(key('w', { target: el(tag) }))).toBeNull();
		}
		expect(stepForKeyEvent(key('w', { target: el('DIV', ['[contenteditable]']) }))).toBeNull();
	});

	it('ignores keys while focus is on a panel control', () => {
		expect(stepForKeyEvent(key('ArrowLeft', { target: el('BUTTON') }))).toBeNull();
		expect(stepForKeyEvent(key('ArrowLeft', { target: el('SPAN', ['button']) }))).toBeNull();
		expect(stepForKeyEvent(key('d', { target: el('A') }))).toBeNull();
		expect(stepForKeyEvent(key('d', { target: el('DIV') }))).toBeNull();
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
		const sent: Array<[number, number]> = [];
		const step = createStepThrottle((dx, dy) => sent.push([dx, dy]), () => clock, interval);
		return {
			sent,
			step,
			at: (t: number) => {
				clock = t;
			}
		};
	}

	it('sends the first step at once and about six a second after that', () => {
		const t = setup();
		expect(t.step({ dx: 1, dy: 0 })).toBe(true);
		t.at(1050);
		expect(t.step({ dx: 1, dy: 0 })).toBe(false);
		t.at(1000 + NUDGE_INTERVAL_MS - 1);
		expect(t.step({ dx: 1, dy: 0 })).toBe(false);
		t.at(1000 + NUDGE_INTERVAL_MS);
		expect(t.step({ dx: 0, dy: 1 })).toBe(true);
		expect(t.sent).toEqual([
			[1, 0],
			[0, 1]
		]);
	});

	it('limits a held key (30 repeats a second) to the interval', () => {
		const t = setup();
		let sentCount = 0;
		for (let ms = 0; ms < 3000; ms += 33) {
			t.at(1000 + ms);
			if (t.step({ dx: 1, dy: 0 })) sentCount++;
		}
		// 3 seconds at 6 a second, plus the first.
		expect(sentCount).toBeLessThanOrEqual(19);
		expect(sentCount).toBeGreaterThanOrEqual(15);
	});

	it('does not freeze when the clock goes backwards', () => {
		const t = setup();
		t.step({ dx: 1, dy: 0 });
		t.at(10);
		expect(t.step({ dx: 1, dy: 0 })).toBe(true);
	});
});
