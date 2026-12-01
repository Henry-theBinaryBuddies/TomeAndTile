// The one place layout state lives (docked edge, collapsed, floating position).
// Panel components read it and call these actions; they hold no layout state of
// their own, so a docking library can replace the buttons later without touching them.
import { writable, type Readable } from 'svelte/store';
import * as model from './model';
import type { Edge, LayoutState, PanelId, Placement, Viewport } from './model';

// v2: the default arrangement changed and docks and panels have sizes. A layout saved under v1
// is not read, so everyone starts from the new default once. The old v1 entry is removed.
export const LAYOUT_STORAGE_KEY = 'tt:layout:v2';
const OLD_LAYOUT_STORAGE_KEY = 'tt:layout:v1';

type Storage = Pick<globalThis.Storage, 'getItem' | 'setItem'> &
	Partial<Pick<globalThis.Storage, 'removeItem'>>;

export interface LayoutStore extends Readable<LayoutState> {
	setPlacement(id: PanelId, placement: Placement, vp: Viewport): void;
	dock(id: PanelId, edge: Edge): void;
	setFloatPosition(id: PanelId, x: number, y: number, vp: Viewport): void;
	moveFloat(id: PanelId, dx: number, dy: number, vp: Viewport): void;
	toggleCollapsed(id: PanelId): void;
	setDockSize(edge: Edge, px: number, vp: Viewport): void;
	nudgeDock(edge: Edge, delta: number, vp: Viewport): void;
	resizePanels(edge: Edge, id: PanelId, delta: number, totalPx: number): void;
	/**
	 * Drag support: apply a divider move of `delta` px, counted from `base` (the layout when the drag
	 * began), so a pointer that goes past a limit and comes back stays in step with the divider.
	 */
	resizePanelsFrom(base: LayoutState, edge: Edge, id: PanelId, delta: number, totalPx: number): void;
	clamp(vp: Viewport): void;
	reset(): void;
}

function load(storage: Storage | undefined): LayoutState {
	try {
		storage?.removeItem?.(OLD_LAYOUT_STORAGE_KEY);
	} catch {
		// Not being able to tidy the old entry is harmless.
	}
	try {
		const raw = storage?.getItem(LAYOUT_STORAGE_KEY);
		return raw ? model.parseLayout(JSON.parse(raw)) : model.defaultLayout();
	} catch {
		return model.defaultLayout();
	}
}

export function createLayoutStore(storage?: Storage): LayoutStore {
	const { subscribe, update, set } = writable<LayoutState>(load(storage));
	subscribe((state) => {
		try {
			storage?.setItem(LAYOUT_STORAGE_KEY, JSON.stringify(state));
		} catch {
			// Private mode or a full disk: the layout simply is not remembered.
		}
	});
	return {
		subscribe,
		setPlacement: (id, placement, vp) => update((s) => model.setPlacement(s, id, placement, vp)),
		dock: (id, edge) => update((s) => model.dockPanel(s, id, edge)),
		setFloatPosition: (id, x, y, vp) => update((s) => model.setFloatPosition(s, id, x, y, vp)),
		moveFloat: (id, dx, dy, vp) => update((s) => model.moveFloat(s, id, dx, dy, vp)),
		toggleCollapsed: (id) => update((s) => model.toggleCollapsed(s, id)),
		setDockSize: (edge, px, vp) => update((s) => model.setDockSize(s, edge, px, vp)),
		nudgeDock: (edge, delta, vp) => update((s) => model.nudgeDock(s, edge, delta, vp)),
		resizePanels: (edge, id, delta, totalPx) =>
			update((s) => model.resizePanels(s, edge, id, delta, totalPx)),
		resizePanelsFrom: (base, edge, id, delta, totalPx) =>
			set(model.resizePanels(base, edge, id, delta, totalPx)),
		clamp: (vp) => update((s) => model.clampAll(s, vp)),
		reset: () => set(model.defaultLayout())
	};
}

export const layout = createLayoutStore(typeof localStorage === 'undefined' ? undefined : localStorage);
