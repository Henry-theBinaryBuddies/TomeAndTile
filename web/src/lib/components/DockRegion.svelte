<script lang="ts">
	import { layout } from '../layout/store';
	import { dockLimits, panelsAt, PANEL_TITLES, type Edge } from '../layout/model';
	import { viewportSize } from '../layout/viewport';
	import Panel from './Panel.svelte';
	import Splitter from './Splitter.svelte';

	let { edge }: { edge: Edge } = $props();

	const ids = $derived(panelsAt($layout, edge));
	const side = $derived(edge === 'left' || edge === 'right');
	const collapsed = (id: (typeof ids)[number]) => $layout.panels[id].collapsed;
	// A dock whose panels are all collapsed is only a row or column of small tabs, so it takes the
	// room the tabs need and no more, and has nothing to resize.
	const onlyTabs = $derived(ids.every((id) => collapsed(id)));
	const limits = $derived(dockLimits($layout, edge, $viewportSize));
	const size = $derived($layout.docks[edge]);

	let dock: HTMLElement | undefined = $state();

	// The dock's own edge, facing the map. Dragging it toward the map makes the dock smaller.
	const grows = $derived(edge === 'left' || edge === 'top' ? 1 : -1);
	const dockLabel = $derived(
		`Resize the ${edge} dock` + (side ? ' (width)' : ' (height)')
	);

	// The divider after a panel: the dock's length is what the panels share.
	function between(id: (typeof ids)[number], delta: number) {
		const total = side ? (dock?.clientHeight ?? 0) : (dock?.clientWidth ?? 0);
		layout.resizePanels(edge, id, delta, total);
	}
	function percent(id: (typeof ids)[number]) {
		const open = ids.filter((p) => !collapsed(p));
		const all = open.reduce((sum, p) => sum + $layout.panels[p].share, 0);
		return (100 * $layout.panels[id].share) / all;
	}
</script>

{#if ids.length > 0}
	<div
		class="dock-wrap dock-wrap-{edge}"
		class:only-tabs={onlyTabs}
		style:width={side && !onlyTabs ? `${size}px` : undefined}
		style:height={!side && !onlyTabs ? `${size}px` : undefined}
	>
		<div class="dock dock-{edge}" bind:this={dock}>
			{#each ids as id, i (id)}
				<Panel {id} mode="docked" />
				{#if i < ids.length - 1 && !collapsed(id) && !collapsed(ids[i + 1])}
					<Splitter
						orientation={side ? 'horizontal' : 'vertical'}
						label="Resize {PANEL_TITLES[id]} and {PANEL_TITLES[ids[i + 1]]}"
						value={percent(id)}
						valueText="{PANEL_TITLES[id]} takes {Math.round(percent(id))}% of the dock"
						onmove={(delta) => between(id, delta)}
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
					onmove={(delta) => layout.nudgeDock(edge, grows * delta, $viewportSize)}
				/>
			</div>
		{/if}
	</div>
{/if}
