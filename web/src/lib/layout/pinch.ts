// A touchpad pinch arrives as a `wheel` event with `ctrlKey` set, and the browser answers it by
// zooming the whole page. That shrinks the window in CSS pixels and squeezes every panel, so the
// page cancels it. The map canvas cancels its own pinch first (and zooms the map), because this
// listener sits on `window` and runs after it. It never stops propagation, so nothing is hidden
// from the canvas. A plain wheel is left alone so panels still scroll, and keyboard zoom
// (Ctrl+plus, Ctrl+minus, Ctrl+0) and the browser's zoom menu are not wheel events and still work.

/** The slice of `window` the guard needs, so tests can pass a plain `EventTarget`. */
export interface PinchTarget {
	addEventListener(type: string, listener: (e: Event) => void, options?: AddEventListenerOptions): void;
	removeEventListener(type: string, listener: (e: Event) => void, options?: EventListenerOptions): void;
	matchMedia?: (query: string) => { matches: boolean };
}

const NON_PASSIVE = { passive: false } as const;

/**
 * Cancel page zoom from a pinch. Returns a function that removes every listener it added.
 * Desktop Safari reports a pinch as `gesturestart` and `gesturechange` instead of a ctrl-wheel, so
 * those are cancelled too, but only with a fine pointer: on a phone they would block the user's own
 * pinch-zoom of the page.
 */
export function installPinchGuard(target: PinchTarget): () => void {
	const cancelCtrlWheel = (e: Event) => {
		if ((e as WheelEvent).ctrlKey) e.preventDefault();
	};
	const cancel = (e: Event) => e.preventDefault();

	target.addEventListener('wheel', cancelCtrlWheel, NON_PASSIVE);
	const added: [string, (e: Event) => void][] = [['wheel', cancelCtrlWheel]];

	let fine = false;
	try {
		fine = target.matchMedia?.('(pointer: fine)').matches === true;
	} catch {
		fine = false;
	}
	if (fine) {
		for (const type of ['gesturestart', 'gesturechange']) {
			target.addEventListener(type, cancel, NON_PASSIVE);
			added.push([type, cancel]);
		}
	}

	return () => {
		for (const [type, listener] of added) target.removeEventListener(type, listener);
	};
}
