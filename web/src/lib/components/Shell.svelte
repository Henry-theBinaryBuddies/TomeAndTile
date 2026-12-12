<script lang="ts">
	import { onMount } from 'svelte';
	import { getGameClient } from '../net';
	import { layout } from '../layout/store';
	import { installPinchGuard } from '../layout/pinch';
	import { floatingPanels } from '../layout/model';
	import { isPhone, viewportSize } from '../layout/viewport';
	import ConditionAnnouncer from './ConditionAnnouncer.svelte';
	import ConnectionBanner from './ConnectionBanner.svelte';
	import DiceOverlay from './DiceOverlay.svelte';
	import SoundEffects from './SoundEffects.svelte';
	import DockRegion from './DockRegion.svelte';
	import HowToPlay from './HowToPlay.svelte';
	import LayoutMenu from './LayoutMenu.svelte';
	import MapPlaceholder from './MapPlaceholder.svelte';
	import Panel from './Panel.svelte';
	import PhoneTabs from './PhoneTabs.svelte';
	import TurnBanner from './TurnBanner.svelte';
	import VideoAudio from './VideoAudio.svelte';

	const floating = $derived(floatingPanels($layout));

	// One connection for the whole page, opened here so panels see messages from the start.
	onMount(() => {
		getGameClient().connect();
	});

	// A touchpad pinch zooms the map and never the page, so the panels cannot be squeezed by it.
	onMount(() => installPinchGuard(window));

	// Keep floating panels on screen when the window shrinks. Dock sizes are not saved squeezed:
	// DockRegion clamps them when it draws.
	$effect(() => {
		layout.clamp($viewportSize);
	});
</script>

<h1 class="sr-only">Tome &amp; Tile</h1>

<MapPlaceholder />
<VideoAudio />
<ConditionAnnouncer />
<ConnectionBanner />
<DiceOverlay />
<SoundEffects />
<HowToPlay />

{#if $isPhone}
	<TurnBanner placement="screen" />
	<PhoneTabs />
{:else}
	<div class="shell">
		<DockRegion edge="top" />
		<DockRegion edge="left" />
		<DockRegion edge="right" />
		<DockRegion edge="bottom" />
		<TurnBanner placement="grid" />
		<LayoutMenu />
	</div>
	{#each floating as id (id)}
		<Panel {id} mode="floating" />
	{/each}
{/if}
