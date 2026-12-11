<script lang="ts">
	import { layout } from '../layout/store';
	import {
		dockLimits,
		dockSize,
		nextOpenPanel,
		panelsAt,
		PANEL_TITLES,
		type Edge,
		type LayoutState,
		type PanelId
	} from '../layout/model';
	import { viewportSize } from '../layout/viewport';
	import Panel from './Panel.svelte';
	import Splitter from './Splitter.svelte';

	let { edge }: { edge: Edge } = $props();

	const ids = $derived(panelsAt($layout, edge));
	const side = $derived(edge === 'left' || edge === 'right');
	const collapsed = (id: PanelId) => $layout.panels[id].collapsed;
	// A dock whose panels are all collapsed is only a row or column of small tabs, so it takes the
	// room the tabs need and no more, and has nothing to resize.
	const onlyTabs = $derived(ids.every((id) => collapsed(id)));
	const limits = $derived(dockLimits($layout, edge, $viewportSize));
	// The size the dock is drawn at is always inside its limits; the saved size is never rewritten to match.
	const size = $derived(dockSize($layout, edge, $viewportSize));

	let dock: HTMLElement | undefined = $state();

	// The dock's own edge, facing the map. Dragging it toward the map makes the dock smaller.
	const grows = $derived(edge === 'left' || edge === 'top' ? 1 : -1);
	const dockLabel = $derived(`Resize the ${edge} dock` + (side ? ' (width)' : ' (height)'));

	// The dock itself: a drag counts from the size the dock had when it began.
	let dockBase = 0;
	function dockStart() {
		dockBase = size;
	}
	function dockDrag(total: number) {
		layout.setDockSize(edge, dockBase + grows * total, $viewportSize);
	}

	// A divider between panels. The panels share what the open ones take up, so that is measured from
	// the page: the dock is longer than that, because it also holds dividers and collapsed tabs.
	function openLength(): number {
		if (!dock) return 0;
		let total = 0;
		for (const el of dock.querySelectorAll<HTMLElement>(':scope > .panel:not(.collapsed)')) {
			const box = el.getBoundingClientRect();
			total += side ? box.height : box.width;
		}
		return total;
	}
	let pairBase: { state: LayoutState; total: number } | null = null;
	function pairStart() {
		pairBase = { state: $layout, total: openLength() };
	}
	function pairDrag(id: PanelId, total: number) {
		if (pairBase) layout.resizePanelsFrom(pairBase.state, edge, id, total, pairBase.total);
	}
	function pairNudge(id: PanelId, delta: number) {
		layout.resizePanels(edge, id, delta, openLength());
	}
	function percent(id: PanelId) {
		const open = ids.filter((p) => !collapsed(p));
		const all = open.reduce((sum, p) => sum + $layout.panels[p].share, 0);
		return (100 * $layout.panels[id].share) / all;
	}
</script>

{#if ids.length > 0}
	<div
		class="dock-wrap dock-wrap-{edge}"
		id="dock-{edge}"
		class:only-tabs={onlyTabs}
		style:width={side && !onlyTabs ? `${size}px` : undefined}
		style:height={!side && !onlyTabs ? `${size}px` : undefined}
	>
		<div class="dock dock-{edge}" bind:this={dock}>
			{#each ids as id (id)}
				<Panel {id} mode="docked" />
				<!-- The divider after an open panel resizes it and the next open one, so a collapsed
				     tab between two open panels does not take the divider away. -->
				{@const next = collapsed(id) ? undefined : nextOpenPanel($layout, edge, id)}
				{#if next}
					<Splitter
						orientation={side ? 'horizontal' : 'vertical'}
						label="Resize {PANEL_TITLES[id]} and {PANEL_TITLES[next]}"
						value={percent(id)}
						valueText="{PANEL_TITLES[id]} takes {Math.round(percent(id))}% of the dock"
						controls="panel-{id} panel-{next}"
						onstart={pairStart}
						ondrag={(total) => pairDrag(id, total)}
						onnudge={(delta) => pairNudge(id, delta)}
					/>
				{/if}
			{/each}
		</div>
		{#if !onlyTabs}
			<div class="dock-splitter {edge}">
				<Splitter
					orientation={side ? 'vertical' : 'horizontal'}
					label={dockLabel}
					value={size}
					min={limits.min}
					max={limits.max}
					valueText="{size} pixels"
					controls="dock-{edge}"
					onstart={dockStart}
					ondrag={dockDrag}
					onnudge={(delta) => layout.nudgeDock(edge, grows * delta, $viewportSize)}
				/>
			</div>
		{/if}
	</div>
{/if}
