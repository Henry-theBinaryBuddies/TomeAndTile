import { describe, expect, it } from 'vitest';
import {
	DEFAULT_DOCKS,
	MAX_DOCK_SHARE,
	MIN_DOCK,
	MIN_DOCK_WITH_CONTENT,
	PANEL_IDS,
	clampAll,
	clampRect,
	defaultLayout,
	dockPanel,
	floatPanel,
	floatingPanels,
	dockLimits,
	dockMin,
	dockSize,
	moveFloat,
	nextOpenPanel,
	nudgeDock,
	panelsAt,
	parseLayout,
	resizePanels,
	setDockSize,
	setFloatPosition,
	setPlacement,
	toggleCollapsed,
	type LayoutState
} from './model';

const vp = { width: 1000, height: 700 };

describe('defaults', () => {
	it('has the five panels placed for the map', () => {
		const s = defaultLayout();
		expect(Object.keys(s.panels).sort()).toEqual([...PANEL_IDS].sort());
		expect(panelsAt(s, 'top')).toEqual(['initiative']);
		expect(panelsAt(s, 'left')).toEqual(['sheet', 'tools']);
		// Video tiles sit above chat.
		expect(panelsAt(s, 'right')).toEqual(['video', 'chat']);
		expect(panelsAt(s, 'bottom')).toEqual([]);
		expect(floatingPanels(s)).toEqual([]);
	});

	it('starts with the GM tools as a small tab and everything else open', () => {
		const s = defaultLayout();
		expect(s.panels.tools.collapsed).toBe(true);
		expect(PANEL_IDS.filter((id) => id !== 'tools').every((id) => !s.panels[id].collapsed)).toBe(true);
	});

	it.each([
		[1280, 720],
		[1920, 1080]
	])('leaves the map the biggest area at %i x %i', (width, height) => {
		const s = defaultLayout();
		const mapW = width - s.docks.left - s.docks.right;
		const mapH = height - s.docks.top;
		expect(mapW / width).toBeGreaterThan(0.5);
		expect(mapH / height).toBeGreaterThan(0.8);
		// Bigger than the left dock, the right dock and the top bar.
		const area = mapW * mapH;
		expect(area).toBeGreaterThan(s.docks.left * mapH);
		expect(area).toBeGreaterThan(s.docks.right * mapH);
		expect(area).toBeGreaterThan(s.docks.top * width);
	});

	it('gives chat more room than the video tiles', () => {
		const s = defaultLayout();
		expect(s.panels.chat.share).toBeGreaterThan(s.panels.video.share);
	});
});

describe('docking', () => {
	it('moves a panel to another edge and puts it last there', () => {
		const s = dockPanel(defaultLayout(), 'chat', 'left');
		expect(s.panels.chat.placement).toBe('left');
		expect(panelsAt(s, 'left')).toEqual(['sheet', 'tools', 'chat']);
		expect(panelsAt(s, 'right')).toEqual(['video']);
		const t = dockPanel(s, 'sheet', 'left');
		expect(panelsAt(t, 'left')).toEqual(['tools', 'chat', 'sheet']);
	});

	it('never mutates its input', () => {
		const before = defaultLayout();
		const snapshot = JSON.stringify(before);
		dockPanel(before, 'chat', 'left');
		toggleCollapsed(before, 'chat');
		floatPanel(before, 'chat', vp);
		expect(JSON.stringify(before)).toBe(snapshot);
	});
});

describe('collapsing', () => {
	it('toggles one panel and leaves the rest alone', () => {
		const s = toggleCollapsed(defaultLayout(), 'video');
		expect(s.panels.video.collapsed).toBe(true);
		expect(s.panels.chat.collapsed).toBe(false);
		expect(toggleCollapsed(s, 'video').panels.video.collapsed).toBe(false);
	});

	it('keeps a collapsed panel collapsed when it moves', () => {
		const s = dockPanel(toggleCollapsed(defaultLayout(), 'chat'), 'chat', 'left');
		expect(s.panels.chat.collapsed).toBe(true);
	});
});

describe('floating', () => {
	it('floats a panel inside the viewport and brings it to the front', () => {
		const s = floatPanel(defaultLayout(), 'sheet', vp);
		expect(s.panels.sheet.placement).toBe('floating');
		expect(floatingPanels(s)).toEqual(['sheet']);
		const t = floatPanel(s, 'tools', vp);
		expect(floatingPanels(t)).toEqual(['sheet', 'tools']);
		const u = floatPanel(t, 'sheet', vp);
		expect(floatingPanels(u)).toEqual(['tools', 'sheet']);
	});

	it('clamps a rectangle that sticks out of the window', () => {
		expect(clampRect({ x: -50, y: 900, w: 320, h: 360 }, vp)).toEqual({ x: 0, y: 340, w: 320, h: 360 });
		expect(clampRect({ x: 900, y: 0, w: 320, h: 360 }, vp).x).toBe(680);
	});

	it('shrinks a panel that is bigger than a small window', () => {
		const r = clampRect({ x: 0, y: 0, w: 320, h: 360 }, { width: 250, height: 200 });
		expect(r).toMatchObject({ w: 250, h: 200, x: 0, y: 0 });
	});

	it('moves with the keyboard step and stops at the window edge', () => {
		let s = floatPanel(defaultLayout(), 'chat', vp);
		const start = s.panels.chat.rect;
		s = moveFloat(s, 'chat', 16, -16, vp);
		expect(s.panels.chat.rect).toMatchObject({ x: start.x + 16, y: start.y - 16 });
		s = moveFloat(s, 'chat', 5000, 5000, vp);
		expect(s.panels.chat.rect).toMatchObject({ x: 680, y: 340 });
	});

	it('ignores a move for a panel that is docked', () => {
		const s = defaultLayout();
		expect(setFloatPosition(s, 'chat', 10, 10, vp)).toBe(s);
	});

	it('remembers the floating spot while docked', () => {
		const floated = setFloatPosition(floatPanel(defaultLayout(), 'chat', vp), 'chat', 200, 150, vp);
		const docked = dockPanel(floated, 'chat', 'left');
		const again = setPlacement(docked, 'chat', 'floating', vp);
		expect(again.panels.chat.rect).toMatchObject({ x: 200, y: 150 });
	});

	it('re-clamps every floating panel when the window shrinks, and is stable otherwise', () => {
		let s = setFloatPosition(floatPanel(defaultLayout(), 'chat', vp), 'chat', 650, 300, vp);
		expect(clampAll(s, vp)).toBe(s);
		s = clampAll(s, { width: 500, height: 400 });
		expect(s.panels.chat.rect.x).toBe(180);
		expect(s.panels.chat.rect.y).toBe(40);
	});
});

describe('saved layouts', () => {
	it('round-trips through JSON', () => {
		let s = dockPanel(defaultLayout(), 'chat', 'left');
		s = toggleCollapsed(s, 'tools');
		s = floatPanel(s, 'video', vp);
		expect(parseLayout(JSON.parse(JSON.stringify(s)))).toEqual(s);
	});

	it('falls back to defaults for garbage', () => {
		for (const bad of [null, 5, 'x', [], {}, { panels: 3 }]) {
			expect(parseLayout(bad)).toEqual(defaultLayout());
		}
	});

	it('repairs bad fields one by one and drops unknown panels', () => {
		const saved = {
			panels: {
				chat: { placement: 'nowhere', collapsed: 'yes', rect: { x: 'a' } },
				video: { placement: 'left', collapsed: true, rect: { x: 1, y: 2, w: 300, h: 300 } },
				ghost: { placement: 'left' }
			},
			order: ['video', 'ghost', 'video', 'chat']
		};
		const s: LayoutState = parseLayout(saved);
		expect(s.panels.chat).toEqual(defaultLayout().panels.chat);
		expect(s.panels.video).toMatchObject({ placement: 'left', collapsed: true });
		expect('ghost' in s.panels).toBe(false);
		expect(s.order.slice(0, 2)).toEqual(['video', 'chat']);
		expect([...s.order].sort()).toEqual([...PANEL_IDS].sort());
	});
});

describe('dock sizes', () => {
	const big = { width: 1280, height: 720 };

	it('sets a size and keeps it', () => {
		const s = setDockSize(defaultLayout(), 'left', 340, big);
		expect(s.docks.left).toBe(340);
		expect(s.docks.right).toBe(DEFAULT_DOCKS.right);
	});

	it('never goes below the minimum or above what leaves the map its share', () => {
		const base = defaultLayout();
		expect(setDockSize(base, 'left', 10, big).docks.left).toBe(MIN_DOCK.left);
		const { max } = dockLimits(base, 'left', big);
		expect(setDockSize(base, 'left', 5000, big).docks.left).toBe(max);
		// Both side docks together stay inside the limit.
		expect(max + base.docks.right).toBeLessThanOrEqual(Math.floor(big.width * MAX_DOCK_SHARE));
		const top = dockLimits(base, 'top', big).max;
		expect(top).toBe(Math.floor(big.height * MAX_DOCK_SHARE));
	});

	it('does not count an empty dock against the other side', () => {
		const base = defaultLayout();
		const empty = floatPanel(floatPanel(base, 'sheet', big), 'tools', big);
		expect(dockLimits(empty, 'right', big).max).toBe(Math.floor(big.width * MAX_DOCK_SHARE));
	});

	it('returns the same object when nothing changes, and ignores bad numbers', () => {
		const s = defaultLayout();
		expect(setDockSize(s, 'left', s.docks.left, big)).toBe(s);
		expect(setDockSize(s, 'left', Number.NaN, big)).toBe(s);
		expect(setDockSize(s, 'left', Infinity, big)).toBe(s);
	});

	it('nudges by a step, rounded to whole pixels', () => {
		const s = nudgeDock(defaultLayout(), 'right', 16, big);
		expect(s.docks.right).toBe(DEFAULT_DOCKS.right + 16);
		expect(nudgeDock(s, 'right', -16.4, big).docks.right).toBe(DEFAULT_DOCKS.right);
	});

	it('never mutates its input', () => {
		const before = defaultLayout();
		const snapshot = JSON.stringify(before);
		setDockSize(before, 'left', 400, big);
		nudgeDock(before, 'top', 20, big);
		resizePanels(before, 'right', 'video', 30, 600);
		expect(JSON.stringify(before)).toBe(snapshot);
	});
});

describe('resizing panels inside a dock', () => {
	const total = (s: LayoutState, ids: ('video' | 'chat' | 'sheet' | 'tools')[]) =>
		ids.reduce((sum, id) => sum + s.panels[id].share, 0);

	it('moves the divider: one panel grows, the next shrinks, the pair keeps its room', () => {
		const s = defaultLayout();
		const t = resizePanels(s, 'right', 'video', 60, 600);
		expect(t.panels.video.share).toBeGreaterThan(s.panels.video.share);
		expect(t.panels.chat.share).toBeLessThan(s.panels.chat.share);
		expect(total(t, ['video', 'chat'])).toBeCloseTo(total(s, ['video', 'chat']), 2);
	});

	it('moves by the amount asked, measured in px of the dock', () => {
		const s = defaultLayout(); // video 1, chat 2 in 600 px: video is 200 px
		const t = resizePanels(s, 'right', 'video', 60, 600);
		const videoPx = (t.panels.video.share / total(t, ['video', 'chat'])) * 600;
		expect(Math.round(videoPx)).toBe(260);
	});

	it('goes the other way for a negative amount', () => {
		const s = resizePanels(defaultLayout(), 'right', 'video', 100, 600);
		const t = resizePanels(s, 'right', 'video', -100, 600);
		expect(t.panels.video.share).toBeCloseTo(defaultLayout().panels.video.share, 2);
	});

	it('stops at the minimum height of either panel', () => {
		const s = defaultLayout();
		const small = resizePanels(s, 'right', 'video', -10_000, 600);
		const smallPx = (small.panels.video.share / total(small, ['video', 'chat'])) * 600;
		expect(Math.round(smallPx)).toBe(160);
		const large = resizePanels(s, 'right', 'video', 10_000, 600);
		const chatPx = (large.panels.chat.share / total(large, ['video', 'chat'])) * 600;
		expect(Math.round(chatPx)).toBe(160);
	});

	it('does nothing for the last panel, a collapsed panel or a dock with no room', () => {
		const s = defaultLayout();
		expect(resizePanels(s, 'right', 'chat', 30, 600)).toBe(s);
		const collapsed = toggleCollapsed(s, 'video');
		expect(resizePanels(collapsed, 'right', 'video', 30, 600)).toBe(collapsed);
		expect(resizePanels(s, 'right', 'video', 30, 0)).toBe(s);
		expect(resizePanels(s, 'right', 'video', Number.NaN, 600)).toBe(s);
		// 300 px cannot hold two panels of at least 160 px.
		expect(resizePanels(s, 'right', 'video', 30, 300)).toBe(s);
	});

	it('keeps a collapsed neighbour out of the sums', () => {
		// Sheet, tools (collapsed by default): only the sheet is open, so it has no neighbour to trade with.
		const s = defaultLayout();
		expect(resizePanels(s, 'left', 'sheet', 20, 500)).toBe(s);
	});

	it('uses the wider minimum for panels in a row', () => {
		let s = dockPanel(defaultLayout(), 'chat', 'top');
		s = toggleCollapsed(s, 'initiative'); // collapsed: nothing to move
		expect(resizePanels(s, 'top', 'initiative', 20, 1000)).toBe(s);
		s = toggleCollapsed(s, 'initiative');
		const t = resizePanels(s, 'top', 'initiative', -10_000, 1000);
		const pair = t.panels.initiative.share + t.panels.chat.share;
		// 1000 px split in two shares of the same combined room: initiative stops at 240 px.
		const open = pair; // only these two panels are in the top dock
		expect(Math.round((t.panels.initiative.share / open) * 1000)).toBe(240);
	});
});

describe('saved sizes', () => {
	it('round-trips sizes and shares through JSON', () => {
		let s = setDockSize(defaultLayout(), 'left', 350, { width: 1280, height: 720 });
		s = resizePanels(s, 'right', 'video', 50, 600);
		expect(parseLayout(JSON.parse(JSON.stringify(s)))).toEqual(s);
	});

	it('gives a layout saved without sizes the default sizes', () => {
		const old = {
			panels: { chat: { placement: 'left', collapsed: false, rect: { x: 1, y: 2, w: 300, h: 300 } } }
		};
		const s = parseLayout(old);
		expect(s.panels.chat.placement).toBe('left');
		expect(s.panels.chat.share).toBe(defaultLayout().panels.chat.share);
		expect(s.docks).toEqual(DEFAULT_DOCKS);
	});

	it('repairs bad sizes one by one', () => {
		const s = parseLayout({
			panels: { chat: { placement: 'right', share: -3 }, video: { placement: 'right', share: 'big' } },
			docks: { left: 'wide', right: 5, top: 130.4, bottom: 99999 }
		});
		expect(s.panels.chat.share).toBe(defaultLayout().panels.chat.share);
		expect(s.panels.video.share).toBe(defaultLayout().panels.video.share);
		expect(s.docks.left).toBe(DEFAULT_DOCKS.left);
		expect(s.docks.right).toBe(DEFAULT_DOCKS.right); // below the minimum
		expect(s.docks.top).toBe(130);
		expect(s.docks.bottom).toBe(DEFAULT_DOCKS.bottom); // absurdly large
	});
});

describe('a saved dock size meeting a smaller window (review of #173)', () => {
	const small = { width: 1280, height: 720 };
	const saved = (docks: Partial<LayoutState['docks']>): LayoutState => ({
		...defaultLayout(),
		docks: { ...defaultLayout().docks, ...docks }
	});

	it('draws a left dock saved on a 1920 px screen inside the limits at 1280 px, and keeps the saved size', () => {
		const state = saved({ left: 1044 });
		expect(clampAll(state, small).docks.left).toBe(1044);
		const drawn = dockSize(state, 'left', small);
		expect(drawn).toBe(dockLimits(state, 'left', small).max);
		expect(drawn).toBeLessThan(1044);
		// The map keeps at least 30% of the width.
		expect(drawn + dockSize(state, 'right', small)).toBeLessThanOrEqual(
			Math.floor(small.width * MAX_DOCK_SHARE)
		);
	});

	it('does not let a huge top or bottom dock hide the map when drawn', () => {
		const withBottom = dockPanel(saved({ top: 3000, bottom: 3000 }), 'tools', 'bottom');
		const open = toggleCollapsed(withBottom, 'tools');
		expect(dockSize(open, 'top', small) + dockSize(open, 'bottom', small)).toBeLessThanOrEqual(
			Math.floor(small.height * MAX_DOCK_SHARE)
		);
		expect(dockSize(open, 'top', small)).toBeGreaterThanOrEqual(MIN_DOCK.top);
	});

	it('never writes a squeezed dock size back: shrinking and growing again restores the drawn size', () => {
		const state = defaultLayout();
		const tiny = { width: 683, height: 325 };
		const squeezed = clampAll(state, tiny);
		expect(squeezed.docks).toEqual(state.docks);
		expect(dockSize(squeezed, 'left', tiny)).toBeLessThan(DEFAULT_DOCKS.left);
		expect(dockSize(squeezed, 'left', { width: 1280, height: 720 })).toBe(DEFAULT_DOCKS.left);
		expect(dockSize(squeezed, 'top', { width: 1280, height: 720 })).toBe(DEFAULT_DOCKS.top);
	});

	it('keeps a saved size from parseLayout as it is; only drawing clamps it', () => {
		const loaded = parseLayout({ panels: {}, docks: { left: 4000, right: 4000 } });
		expect(loaded.docks.left).toBe(4000);
		expect(clampAll(loaded, small)).toBe(loaded);
		expect(dockSize(loaded, 'left', small) + dockSize(loaded, 'right', small)).toBeLessThanOrEqual(
			Math.floor(small.width * MAX_DOCK_SHARE)
		);
	});

	it('reports the size a dock is drawn at, even before it is re-clamped', () => {
		const state = saved({ left: 1044 });
		expect(dockSize(state, 'left', small)).toBe(dockLimits(state, 'left', small).max);
		expect(dockSize(defaultLayout(), 'left', small)).toBe(DEFAULT_DOCKS.left);
	});

	it('keeps the value inside the limits, so aria-valuenow never passes aria-valuemax', () => {
		for (const left of [0, 50, 1044, 4000]) {
			const state = saved({ left });
			const { min, max } = dockLimits(state, 'left', small);
			const drawn = dockSize(state, 'left', small);
			expect(drawn).toBeGreaterThanOrEqual(min);
			expect(drawn).toBeLessThanOrEqual(max);
		}
	});

	it('nudges from the size drawn, not from an out-of-range saved size', () => {
		const state = saved({ left: 1044 });
		const { max } = dockLimits(state, 'left', small);
		expect(nudgeDock(state, 'left', -16, small).docks.left).toBe(max - 16);
	});

	it('returns the same object when every size already fits', () => {
		const state = defaultLayout();
		expect(clampAll(state, small)).toBe(state);
	});

	it('does not mutate its input', () => {
		const state = saved({ left: 4000 });
		const snapshot = JSON.stringify(state);
		clampAll(state, small);
		expect(JSON.stringify(state)).toBe(snapshot);
	});

	it('does not count a dock of only collapsed tabs against the other side', () => {
		// Left holds the sheet and the tools tab. Collapse the sheet too: the left dock is only tabs.
		const tabs = toggleCollapsed(saved({ left: 600 }), 'sheet');
		expect(dockLimits(tabs, 'right', small).max).toBe(Math.floor(small.width * MAX_DOCK_SHARE));
	});
});

describe('top and bottom docks that hold more than initiative', () => {
	it('stay small for the initiative bar alone', () => {
		expect(dockMin(defaultLayout(), 'top')).toBe(MIN_DOCK.top);
	});

	it('need a readable minimum once a sheet or chat is docked there', () => {
		const withChat = dockPanel(defaultLayout(), 'chat', 'top');
		expect(dockMin(withChat, 'top')).toBe(MIN_DOCK_WITH_CONTENT);
		expect(MIN_DOCK_WITH_CONTENT).toBeGreaterThanOrEqual(160);
		const withSheet = dockPanel(defaultLayout(), 'sheet', 'bottom');
		expect(dockMin(withSheet, 'bottom')).toBe(MIN_DOCK_WITH_CONTENT);
	});

	it('do not need it for a collapsed panel, only a tab', () => {
		// The tools panel starts collapsed.
		const collapsed = dockPanel(defaultLayout(), 'tools', 'bottom');
		expect(collapsed.panels.tools.collapsed).toBe(true);
		expect(dockMin(collapsed, 'bottom')).toBe(MIN_DOCK.bottom);
	});

	it('is not applied to side docks', () => {
		expect(dockMin(defaultLayout(), 'left')).toBe(MIN_DOCK.left);
	});

	it('is the lowest a drag or key press can reach, and a small saved size is raised to it', () => {
		const big = { width: 1280, height: 720 };
		const withChat = dockPanel(defaultLayout(), 'chat', 'top');
		expect(setDockSize(withChat, 'top', 20, big).docks.top).toBe(MIN_DOCK_WITH_CONTENT);
		// The default top size (112) is below it, so it is drawn at the minimum.
		expect(dockSize(withChat, 'top', big)).toBe(MIN_DOCK_WITH_CONTENT);
	});

	it('keeps drawn top plus bottom inside the map share when a saved size is below its minimum', () => {
		const big = { width: 1280, height: 720 };
		const cap = Math.floor(big.height * MAX_DOCK_SHARE);
		let s = dockPanel(dockPanel(defaultLayout(), 'chat', 'top'), 'sheet', 'bottom');
		s = { ...s, docks: { ...s.docks, top: 112, bottom: 400 } };
		expect(dockSize(s, 'top', big)).toBe(MIN_DOCK_WITH_CONTENT);
		expect(dockSize(s, 'top', big) + dockSize(s, 'bottom', big)).toBeLessThanOrEqual(cap);
	});

	describe('with the default saved sizes in a small window', () => {
		const tiny = { width: 683, height: 325 };
		const capW = Math.floor(tiny.width * MAX_DOCK_SHARE); // 478
		const capH = Math.floor(tiny.height * MAX_DOCK_SHARE); // 227
		const both = (s: LayoutState, a: 'left' | 'top', b: 'right' | 'bottom') =>
			dockSize(s, a, tiny) + dockSize(s, b, tiny);

		it('draws left plus right inside the map share', () => {
			const s = defaultLayout();
			expect(s.docks.left + s.docks.right).toBeGreaterThan(capW);
			expect(both(s, 'left', 'right')).toBeLessThanOrEqual(capW);
			expect(dockSize(s, 'left', tiny)).toBeGreaterThanOrEqual(MIN_DOCK.left);
			expect(dockSize(s, 'right', tiny)).toBeGreaterThanOrEqual(MIN_DOCK.right);
		});

		it('lets the right dock grow past 200 into room the left does not use', () => {
			const s = defaultLayout();
			const leftBefore = dockSize(s, 'left', tiny);
			// The two docks share the whole map share, and the right can use all that the left leaves.
			expect(both(s, 'left', 'right')).toBe(capW);
			const grown = setDockSize(s, 'right', 400, tiny);
			expect(dockSize(grown, 'right', tiny)).toBe(capW - leftBefore);
			expect(dockSize(grown, 'right', tiny)).toBeGreaterThan(MIN_DOCK.right);
			expect(both(grown, 'left', 'right')).toBeLessThanOrEqual(capW);
			// With the left shrunk by the user, the right grows into the room it freed, toward its saved size.
			const shrunk = setDockSize(s, 'left', MIN_DOCK.left, tiny);
			expect(shrunk.docks.right).toBe(s.docks.right);
			expect(dockSize(shrunk, 'right', tiny)).toBe(capW - MIN_DOCK.left);
			// The pair now fills the share, so pushing the right further saves nothing.
			expect(nudgeDock(shrunk, 'right', 10, tiny)).toBe(shrunk);
			const back = nudgeDock(shrunk, 'right', -10, tiny);
			expect(dockSize(back, 'right', tiny)).toBe(capW - MIN_DOCK.left - 10);
			expect(both(back, 'left', 'right')).toBeLessThanOrEqual(capW);
			// A pair that saved less than the share leaves free room, and the right can take it.
			const d = defaultLayout();
			const roomy = { ...d, docks: { ...d.docks, left: MIN_DOCK.left, right: 250 } };
			expect(dockSize(roomy, 'right', tiny)).toBe(250);
			const more = nudgeDock(roomy, 'right', 20, tiny);
			expect(dockSize(more, 'right', tiny)).toBe(270);
			expect(dockSize(more, 'left', tiny)).toBe(MIN_DOCK.left);
		});

		it('never saves the opposite dock while one is dragged or nudged', () => {
			const s = defaultLayout();
			const big = { width: 1280, height: 720 };
			const touched = [
				nudgeDock(s, 'right', 1, tiny),
				nudgeDock(s, 'right', -1, tiny),
				setDockSize(s, 'right', dockSize(s, 'right', tiny) + 1, tiny),
				setDockSize(s, 'right', dockSize(s, 'right', tiny) - 1, tiny),
				...[210, 260, 400, 1000].map((px) => setDockSize(s, 'right', px, tiny))
			];
			for (const t of touched) {
				expect(t.docks.left).toBe(DEFAULT_DOCKS.left);
				expect(dockSize(t, 'left', big)).toBe(DEFAULT_DOCKS.left);
				expect(both(t, 'left', 'right')).toBeLessThanOrEqual(capW);
			}
			for (const px of [210, 260, 400, 1000]) {
				expect(setDockSize(s, 'left', px, tiny).docks.right).toBe(DEFAULT_DOCKS.right);
			}
			expect(nudgeDock(s, 'left', -1, tiny).docks.right).toBe(DEFAULT_DOCKS.right);
		});

		it('does not save a squeeze when a dock is pushed against its limit', () => {
			const s = defaultLayout();
			// Both are drawn at their half of the room, below their saved sizes.
			expect(nudgeDock(s, 'right', 1, tiny)).toBe(s);
			expect(nudgeDock(s, 'left', 1, tiny)).toBe(s);
		});

		it('lets a dock saved below its half grow to its half while the other overflows', () => {
			const d = defaultLayout();
			const s = { ...d, docks: { ...d.docks, left: 210, right: 300 } };
			expect(dockSize(s, 'left', tiny)).toBe(210);
			expect(dockSize(s, 'right', tiny)).toBe(capW - 210);
			const half = MIN_DOCK.left + Math.ceil((capW - MIN_DOCK.left - MIN_DOCK.right) / 2);
			expect(dockLimits(s, 'left', tiny).max).toBe(half);
			const grown = setDockSize(s, 'left', 1000, tiny);
			expect(dockSize(grown, 'left', tiny)).toBe(half);
			expect(grown.docks.right).toBe(300);
			expect(both(grown, 'left', 'right')).toBeLessThanOrEqual(capW);
		});

		it('is symmetric when both saved sizes overflow', () => {
			const d = defaultLayout();
			const s = { ...d, docks: { ...d.docks, left: 900, right: 900 } };
			expect(dockSize(s, 'left', tiny)).toBe(dockSize(s, 'right', tiny));
			expect(both(s, 'left', 'right')).toBeLessThanOrEqual(capW);
			const grown = setDockSize(s, 'right', 400, tiny);
			expect(dockSize(grown, 'left', tiny)).toBe(dockSize(s, 'left', tiny));
			expect(both(grown, 'left', 'right')).toBeLessThanOrEqual(capW);
		});

		it('never passes the sum of the minimums when the cap is below it', () => {
			const squeezed = { width: 400, height: 325 };
			const s = defaultLayout();
			expect(dockSize(s, 'left', squeezed)).toBe(MIN_DOCK.left);
			expect(dockSize(s, 'right', squeezed)).toBe(MIN_DOCK.right);
		});

		it('does the same for top and bottom', () => {
			const d = dockPanel(dockPanel(defaultLayout(), 'chat', 'top'), 'sheet', 'bottom');
			const s = { ...d, docks: { ...d.docks, top: 300, bottom: 300 } };
			const min = MIN_DOCK_WITH_CONTENT;
			expect(both(s, 'top', 'bottom')).toBeLessThanOrEqual(Math.max(capH, 2 * min));
			expect(dockSize(s, 'top', tiny)).toBe(dockSize(s, 'bottom', tiny));
			const bottom = dockSize(s, 'bottom', tiny);
			const t = setDockSize(s, 'top', 100, tiny); // down to the minimum
			expect(dockSize(t, 'bottom', tiny)).toBe(bottom);
			const roomy = { width: 683, height: 800 };
			const cap = Math.floor(roomy.height * MAX_DOCK_SHARE);
			const o = { ...d, docks: { ...d.docks, top: 400, bottom: 400 } };
			const before = dockSize(o, 'top', roomy);
			expect(dockSize(o, 'top', roomy) + dockSize(o, 'bottom', roomy)).toBeLessThanOrEqual(cap);
			const g = setDockSize(o, 'bottom', 1000, roomy);
			expect(dockSize(g, 'top', roomy)).toBe(before);
			expect(dockSize(g, 'top', roomy) + dockSize(g, 'bottom', roomy)).toBeLessThanOrEqual(cap);
			const grown = setDockSize(
				{ ...d, docks: { ...d.docks, top: min, bottom: min } },
				'bottom',
				1000,
				roomy
			);
			expect(dockSize(grown, 'bottom', roomy)).toBe(cap - min);
		});
	});
});

describe('dividers across a collapsed panel', () => {
	// The right dock holds video (1) and chat (2). Dock tools there as well, between them.
	const three = (): LayoutState => {
		const s = dockPanel(defaultLayout(), 'tools', 'right');
		return { ...s, order: ['initiative', 'sheet', 'video', 'tools', 'chat'] };
	};

	it('finds the next open panel, skipping collapsed ones', () => {
		const s = three(); // tools is collapsed by default
		expect(nextOpenPanel(s, 'right', 'video')).toBe('chat');
		expect(nextOpenPanel(s, 'right', 'chat')).toBeUndefined();
		const open = toggleCollapsed(s, 'tools');
		expect(nextOpenPanel(open, 'right', 'video')).toBe('tools');
	});

	it('resizes the two open panels on either side and leaves the collapsed one alone', () => {
		const s = three();
		const t = resizePanels(s, 'right', 'video', 40, 600);
		expect(t.panels.video.share).toBeGreaterThan(s.panels.video.share);
		expect(t.panels.chat.share).toBeLessThan(s.panels.chat.share);
		expect(t.panels.tools.share).toBe(s.panels.tools.share);
		expect(t.panels.tools.collapsed).toBe(true);
	});

	it('does nothing when no open panel follows', () => {
		const s = three();
		expect(resizePanels(s, 'right', 'chat', 40, 600)).toBe(s);
	});
});
