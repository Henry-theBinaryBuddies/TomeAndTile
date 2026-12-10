// Pure layout logic for the panel shell. No Svelte, no DOM, so it is fully
// unit-testable. Every function returns a new state and never mutates its input.
// The store (store.ts) wraps these; the panel components never touch this directly.

export const PANEL_IDS = ['chat', 'sheet', 'initiative', 'video', 'tools'] as const;
export type PanelId = (typeof PANEL_IDS)[number];

export const EDGES = ['left', 'right', 'top', 'bottom'] as const;
export type Edge = (typeof EDGES)[number];

export const PLACEMENTS = [...EDGES, 'floating'] as const;
export type Placement = (typeof PLACEMENTS)[number];

export const PANEL_TITLES: Record<PanelId, string> = {
	chat: 'Chat',
	sheet: 'Sheet',
	initiative: 'Initiative',
	video: 'Video',
	tools: 'Tools'
};

export const PLACEMENT_LABELS: Record<Placement, string> = {
	left: 'Dock left',
	right: 'Dock right',
	top: 'Dock top',
	bottom: 'Dock bottom',
	floating: 'Floating'
};

export interface Rect {
	x: number;
	y: number;
	w: number;
	h: number;
}

export interface PanelState {
	placement: Placement;
	collapsed: boolean;
	/**
	 * Relative size inside its dock: a panel with share 2 gets twice the room of one with share 1
	 * (it becomes the panel's flex-grow). Only meaningful while docked.
	 */
	share: number;
	/** Position and size used while floating. Kept when docked so floating again restores it. */
	rect: Rect;
}

export interface LayoutState {
	panels: Record<PanelId, PanelState>;
	/** Size of each docked edge in px: the width of the left and right docks, the height of top and bottom. */
	docks: Record<Edge, number>;
	/** Stacking order: position inside a docked edge, and which floating panel is on top (last). */
	order: PanelId[];
}

export interface Viewport {
	width: number;
	height: number;
}

export const FLOAT_SIZE = { w: 320, h: 360 } as const;
export const MIN_FLOAT = { w: 200, h: 120 } as const;

// The default is made for the map: it fills the centre, initiative is a slim bar across the top,
// the sheet is on the left, chat is on the right with the video tiles above it, and the GM tools
// are a small tab under the sheet that opens like a drawer.
const DEFAULT_PLACEMENT: Record<PanelId, Edge> = {
	chat: 'right',
	video: 'right',
	initiative: 'top',
	sheet: 'left',
	tools: 'left'
};

const DEFAULT_SHARE: Record<PanelId, number> = {
	chat: 2,
	video: 1,
	initiative: 1,
	sheet: 3,
	tools: 1
};

const DEFAULT_COLLAPSED: Record<PanelId, boolean> = {
	chat: false,
	video: false,
	initiative: false,
	sheet: false,
	tools: true
};

export const DEFAULT_DOCKS: Record<Edge, number> = { top: 112, left: 280, right: 300, bottom: 200 };

/** The smallest a dock can be dragged to. */
export const MIN_DOCK: Record<Edge, number> = { top: 72, bottom: 72, left: 200, right: 200 };

/**
 * A top or bottom dock that holds more than the initiative bar (a sheet or chat, say) needs room
 * to be read: 10rem at the default font size, the minimum from #137.
 */
export const MIN_DOCK_WITH_CONTENT = 160;

/** Docks may take at most this share of the window across (or down), so the map always keeps the rest. */
export const MAX_DOCK_SHARE = 0.7;

/** The smallest a docked panel can be dragged to, along its dock: columns are tall, rows are wide. */
export const MIN_PANEL_PX = { column: 160, row: 240 } as const;

const STACK_ORDER: PanelId[] = ['initiative', 'sheet', 'tools', 'video', 'chat'];

export function defaultLayout(): LayoutState {
	const panels = {} as Record<PanelId, PanelState>;
	PANEL_IDS.forEach((id, i) => {
		panels[id] = {
			placement: DEFAULT_PLACEMENT[id],
			collapsed: DEFAULT_COLLAPSED[id],
			share: DEFAULT_SHARE[id],
			rect: { x: 96 + i * 32, y: 96 + i * 32, ...FLOAT_SIZE }
		};
	});
	return { panels, docks: { ...DEFAULT_DOCKS }, order: [...STACK_ORDER] };
}

function clamp(n: number, lo: number, hi: number): number {
	return Math.min(Math.max(n, lo), Math.max(lo, hi));
}

/** Keep a floating rectangle fully inside the viewport. */
export function clampRect(rect: Rect, vp: Viewport): Rect {
	const w = Math.min(Math.max(rect.w, MIN_FLOAT.w), vp.width);
	const h = Math.min(Math.max(rect.h, MIN_FLOAT.h), vp.height);
	return {
		w,
		h,
		x: clamp(rect.x, 0, vp.width - w),
		y: clamp(rect.y, 0, vp.height - h)
	};
}

function sameRect(a: Rect, b: Rect): boolean {
	return a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;
}

function patchPanel(state: LayoutState, id: PanelId, patch: Partial<PanelState>): LayoutState {
	return { ...state, panels: { ...state.panels, [id]: { ...state.panels[id], ...patch } } };
}

function bringToEnd(order: PanelId[], id: PanelId): PanelId[] {
	return [...order.filter((p) => p !== id), id];
}

export function dockPanel(state: LayoutState, id: PanelId, edge: Edge): LayoutState {
	return { ...patchPanel(state, id, { placement: edge }), order: bringToEnd(state.order, id) };
}

export function floatPanel(state: LayoutState, id: PanelId, vp: Viewport): LayoutState {
	const next = patchPanel(state, id, {
		placement: 'floating',
		rect: clampRect(state.panels[id].rect, vp)
	});
	return { ...next, order: bringToEnd(state.order, id) };
}

export function setPlacement(
	state: LayoutState,
	id: PanelId,
	placement: Placement,
	vp: Viewport
): LayoutState {
	return placement === 'floating' ? floatPanel(state, id, vp) : dockPanel(state, id, placement);
}

export function setFloatPosition(
	state: LayoutState,
	id: PanelId,
	x: number,
	y: number,
	vp: Viewport
): LayoutState {
	const panel = state.panels[id];
	if (panel.placement !== 'floating') return state;
	const rect = clampRect({ ...panel.rect, x, y }, vp);
	return sameRect(rect, panel.rect) ? state : patchPanel(state, id, { rect });
}

export function moveFloat(
	state: LayoutState,
	id: PanelId,
	dx: number,
	dy: number,
	vp: Viewport
): LayoutState {
	const { rect } = state.panels[id];
	return setFloatPosition(state, id, rect.x + dx, rect.y + dy, vp);
}

export function toggleCollapsed(state: LayoutState, id: PanelId): LayoutState {
	return patchPanel(state, id, { collapsed: !state.panels[id].collapsed });
}

/**
 * Re-clamp what the window can change: every floating panel. Dock sizes are deliberately left
 * alone. A squeezed window (page zoom, a small screen) must not shrink the saved docks, because
 * zooming back out would never restore them. Docks are clamped at draw time by `dockSize`.
 * Returns the same object if nothing moved.
 */
export function clampAll(state: LayoutState, vp: Viewport): LayoutState {
	let changed = false;
	const panels = { ...state.panels };
	for (const id of PANEL_IDS) {
		const panel = panels[id];
		if (panel.placement !== 'floating') continue;
		const rect = clampRect(panel.rect, vp);
		if (!sameRect(rect, panel.rect)) {
			panels[id] = { ...panel, rect };
			changed = true;
		}
	}
	return changed ? { ...state, panels } : state;
}

const OPPOSITE: Record<Edge, Edge> = { left: 'right', right: 'left', top: 'bottom', bottom: 'top' };

/** The least a dock can be: bigger for a top or bottom dock that holds more than initiative. */
export function dockMin(state: LayoutState, edge: Edge): number {
	if (edge === 'left' || edge === 'right') return MIN_DOCK[edge];
	const holdsMore = panelsAt(state, edge).some(
		(id) => id !== 'initiative' && !state.panels[id].collapsed
	);
	return holdsMore ? Math.max(MIN_DOCK[edge], MIN_DOCK_WITH_CONTENT) : MIN_DOCK[edge];
}

const isDrawn = (state: LayoutState, edge: Edge): boolean =>
	panelsAt(state, edge).some((id) => !state.panels[id].collapsed);

/**
 * The sizes an edge and its opposite are drawn at, as a pair, from the saved sizes alone. Each is
 * its saved size raised to its minimum. If both fit inside the map share they are drawn as saved.
 * If they overflow, the room above the two minimums is split in proportion to what each saved
 * above its minimum, so the result is fixed and symmetric (to the px) and the drawn sum never passes
 * max(cap, sum of minimums). A dock of only collapsed tabs takes no room and does not squeeze the other.
 */
function dockPair(state: LayoutState, edge: Edge, vp: Viewport): { self: number; other: number } {
	const across = edge === 'left' || edge === 'right' ? vp.width : vp.height;
	const cap = Math.floor(across * MAX_DOCK_SHARE);
	const other = OPPOSITE[edge];
	const minS = dockMin(state, edge);
	const minO = dockMin(state, other);
	const solo = (saved: number, min: number) => Math.round(clamp(saved, min, Math.max(min, cap)));
	if (!isDrawn(state, edge) || !isDrawn(state, other)) {
		return { self: solo(state.docks[edge], minS), other: solo(state.docks[other], minO) };
	}
	const savedS = Math.max(state.docks[edge], minS);
	const savedO = Math.max(state.docks[other], minO);
	if (savedS + savedO <= cap) return { self: Math.round(savedS), other: Math.round(savedO) };
	const exS = savedS - minS;
	const exO = savedO - minO;
	const room = Math.max(0, cap - minS - minO);
	const scale = exS + exO > 0 ? Math.min(1, room / (exS + exO)) : 0;
	let extraS = Math.floor(exS * scale);
	let extraO = Math.floor(exO * scale);
	// The px lost to rounding go to the left or top dock, the same whichever edge is asked about.
	const lost = Math.floor(Math.min(room, exS + exO)) - extraS - extraO;
	if (edge === 'left' || edge === 'top') extraS += lost;
	else extraO += lost;
	return { self: minS + extraS, other: minO + extraO };
}

/**
 * How far an edge's dock can be dragged: from its minimum to what leaves the map its share, given
 * the room the opposite dock is actually drawn at. It can grow into room the opposite dock leaves free.
 */
export function dockLimits(state: LayoutState, edge: Edge, vp: Viewport): { min: number; max: number } {
	const across = edge === 'left' || edge === 'right' ? vp.width : vp.height;
	const cap = Math.floor(across * MAX_DOCK_SHARE);
	const other = OPPOSITE[edge];
	// A dock of only collapsed tabs is not drawn at its size, so it takes none of the room.
	const otherSize = isDrawn(state, other) ? dockPair(state, edge, vp).other : 0;
	const min = dockMin(state, edge);
	return { min, max: Math.max(min, cap - otherSize) };
}

/** The size a dock is drawn at: the saved size, kept inside its limits and the room it shares. */
export function dockSize(state: LayoutState, edge: Edge, vp: Viewport): number {
	return dockPair(state, edge, vp).self;
}

/**
 * Set one dock's size, kept inside its limits. If the opposite dock is drawn smaller than it is
 * saved (the two overflowed), it is saved at its drawn size, so dragging this dock never moves it.
 * Returns the same object if nothing changed.
 */
export function setDockSize(state: LayoutState, edge: Edge, px: number, vp: Viewport): LayoutState {
	if (!Number.isFinite(px)) return state;
	const { min, max } = dockLimits(state, edge, vp);
	const size = Math.round(clamp(px, min, max));
	if (size === state.docks[edge]) return state;
	const other = OPPOSITE[edge];
	const docks = { ...state.docks, [edge]: size };
	if (isDrawn(state, other)) docks[other] = dockPair(state, edge, vp).other;
	return { ...state, docks };
}

/** Make a dock bigger (positive) or smaller (negative) by some px, for the keyboard and for dragging. */
export function nudgeDock(state: LayoutState, edge: Edge, delta: number, vp: Viewport): LayoutState {
	return setDockSize(state, edge, dockSize(state, edge, vp) + delta, vp);
}

/**
 * Move the divider between a docked panel and the one after it in the same dock. A positive
 * `delta` (px) makes `id` bigger and the next panel smaller; the pair keeps its combined room,
 * and neither goes below its minimum. `totalPx` is the length of the dock the panels share.
 * The next panel is the next open one: a collapsed panel between them is skipped and keeps its share.
 * Does nothing unless there is an open panel on each side of the divider.
 */
export function resizePanels(
	state: LayoutState,
	edge: Edge,
	id: PanelId,
	delta: number,
	totalPx: number
): LayoutState {
	const ids = panelsAt(state, edge);
	const next = nextOpenPanel(state, edge, id);
	if (!next || state.panels[id].collapsed) return state;
	if (!Number.isFinite(delta) || !(totalPx > 0)) return state;
	const open = ids.filter((p) => !state.panels[p].collapsed);
	const totalShare = open.reduce((sum, p) => sum + state.panels[p].share, 0);
	const pxPerShare = totalPx / totalShare;
	const pairShare = state.panels[id].share + state.panels[next].share;
	const pairPx = pairShare * pxPerShare;
	const min = MIN_PANEL_PX[edge === 'left' || edge === 'right' ? 'column' : 'row'];
	if (pairPx < 2 * min) return state;
	const a = clamp(state.panels[id].share * pxPerShare + delta, min, pairPx - min);
	const shareA = Math.round((a / pxPerShare) * 1000) / 1000;
	const shareB = Math.round((pairShare - shareA) * 1000) / 1000;
	if (shareA === state.panels[id].share && shareB === state.panels[next].share) return state;
	return {
		...state,
		panels: {
			...state.panels,
			[id]: { ...state.panels[id], share: shareA },
			[next]: { ...state.panels[next], share: shareB }
		}
	};
}

/** The next open panel after `id` in its dock: the one the divider after `id` resizes. */
export function nextOpenPanel(state: LayoutState, edge: Edge, id: PanelId): PanelId | undefined {
	const ids = panelsAt(state, edge);
	return ids.slice(ids.indexOf(id) + 1).find((p) => !state.panels[p].collapsed);
}

export function panelsAt(state: LayoutState, edge: Edge): PanelId[] {
	return state.order.filter((id) => state.panels[id].placement === edge);
}

export function floatingPanels(state: LayoutState): PanelId[] {
	return state.order.filter((id) => state.panels[id].placement === 'floating');
}

// ---------------------------------------------------------------- persistence

function isRecord(v: unknown): v is Record<string, unknown> {
	return typeof v === 'object' && v !== null && !Array.isArray(v);
}

function isRect(v: unknown): v is Rect {
	return (
		isRecord(v) &&
		['x', 'y', 'w', 'h'].every((k) => typeof v[k] === 'number' && Number.isFinite(v[k] as number))
	);
}

function isShare(v: unknown): v is number {
	return typeof v === 'number' && Number.isFinite(v) && v > 0 && v <= 100;
}

/** Turn untrusted saved JSON back into a valid layout, falling back to defaults field by field. */
export function parseLayout(value: unknown): LayoutState {
	const base = defaultLayout();
	if (!isRecord(value) || !isRecord(value.panels)) return base;
	for (const id of PANEL_IDS) {
		const saved = value.panels[id];
		if (!isRecord(saved)) continue;
		const placement = PLACEMENTS.find((p) => p === saved.placement);
		base.panels[id] = {
			placement: placement ?? base.panels[id].placement,
			collapsed: typeof saved.collapsed === 'boolean' ? saved.collapsed : base.panels[id].collapsed,
			share: isShare(saved.share) ? saved.share : base.panels[id].share,
			rect: isRect(saved.rect) ? { ...saved.rect } : base.panels[id].rect
		};
	}
	if (isRecord(value.docks)) {
		for (const edge of EDGES) {
			const size = value.docks[edge];
			if (typeof size === 'number' && Number.isFinite(size) && size >= MIN_DOCK[edge] && size <= 4000) {
				base.docks[edge] = Math.round(size);
			}
		}
	}
	if (Array.isArray(value.order)) {
		const seen = new Set<PanelId>();
		for (const id of value.order) {
			const known = PANEL_IDS.find((p) => p === id);
			if (known) seen.add(known);
		}
		base.order = [...seen, ...PANEL_IDS.filter((id) => !seen.has(id))];
	}
	return base;
}
