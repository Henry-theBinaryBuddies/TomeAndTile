import { describe, expect, it } from 'vitest';
import { installPinchGuard, type PinchTarget } from './pinch';

interface Registration {
	type: string;
	options?: AddEventListenerOptions | boolean;
}

// An EventTarget that also remembers how each listener was registered and answers matchMedia.
function fakeWindow(fine: boolean) {
	const target = new EventTarget();
	const added: Registration[] = [];
	const removed: Registration[] = [];
	const win: PinchTarget = {
		addEventListener: (type, listener, options) => {
			added.push({ type, options });
			target.addEventListener(type, listener, options);
		},
		removeEventListener: (type, listener, options) => {
			removed.push({ type, options });
			target.removeEventListener(type, listener, options);
		},
		matchMedia: (query) => ({ matches: fine && query === '(pointer: fine)' })
	};
	return { win, target, added, removed };
}

function fire(target: EventTarget, type: string, init: { ctrlKey?: boolean } = {}): Event {
	const e = new Event(type, { cancelable: true, bubbles: true });
	Object.defineProperty(e, 'ctrlKey', { value: init.ctrlKey ?? false });
	target.dispatchEvent(e);
	return e;
}

describe('installPinchGuard', () => {
	it('registers a non-passive wheel listener', () => {
		const { win, added } = fakeWindow(false);
		installPinchGuard(win);
		const wheel = added.filter((a) => a.type === 'wheel');
		expect(wheel).toHaveLength(1);
		expect((wheel[0].options as AddEventListenerOptions).passive).toBe(false);
	});

	it('cancels a wheel event with ctrlKey and leaves a plain wheel alone', () => {
		const { win, target } = fakeWindow(false);
		installPinchGuard(win);
		expect(fire(target, 'wheel', { ctrlKey: true }).defaultPrevented).toBe(true);
		expect(fire(target, 'wheel', { ctrlKey: false }).defaultPrevented).toBe(false);
	});

	it('does not stop propagation, so the map canvas still sees the pinch', () => {
		const { win, target } = fakeWindow(false);
		installPinchGuard(win);
		let later = false;
		target.addEventListener('wheel', () => (later = true));
		fire(target, 'wheel', { ctrlKey: true });
		expect(later).toBe(true);
	});

	it('cancels Safari gesture events only with a fine pointer', () => {
		const desktop = fakeWindow(true);
		installPinchGuard(desktop.win);
		expect(fire(desktop.target, 'gesturestart').defaultPrevented).toBe(true);
		expect(fire(desktop.target, 'gesturechange').defaultPrevented).toBe(true);
		expect(desktop.added.every((a) => (a.options as AddEventListenerOptions).passive === false)).toBe(true);

		const touch = fakeWindow(false);
		installPinchGuard(touch.win);
		expect(fire(touch.target, 'gesturestart').defaultPrevented).toBe(false);
		expect(fire(touch.target, 'gesturechange').defaultPrevented).toBe(false);
	});

	it('works without matchMedia', () => {
		const { win, target } = fakeWindow(true);
		delete win.matchMedia;
		installPinchGuard(win);
		expect(fire(target, 'wheel', { ctrlKey: true }).defaultPrevented).toBe(true);
		expect(fire(target, 'gesturestart').defaultPrevented).toBe(false);
	});

	it('removes every listener it added', () => {
		const { win, target, added, removed } = fakeWindow(true);
		const remove = installPinchGuard(win);
		remove();
		expect(removed.map((r) => r.type).sort()).toEqual(added.map((a) => a.type).sort());
		expect(fire(target, 'wheel', { ctrlKey: true }).defaultPrevented).toBe(false);
		expect(fire(target, 'gesturestart').defaultPrevented).toBe(false);
	});
});
