<script lang="ts">
	import { layout } from '../layout/store';
	import { requestHowTo } from '../guide';

	// One button that puts the panels back where they started. It sits in the corner of the map
	// area, where it is easy to find and never covers a panel.
	let said = $state('');

	function reset() {
		layout.reset();
		// Said again even if pressed twice in a row, so a screen reader announces each press.
		said = said === 'Layout reset to the default.' ? 'Layout reset to the default. ' : 'Layout reset to the default.';
	}
</script>

<div class="layout-menu">
	<button type="button" class="reset-layout" onclick={reset}>Reset layout</button>
	<button type="button" class="reset-layout howto-menu-button" onclick={requestHowTo}>How to play</button>
	<p class="sr-only" role="status" aria-live="polite">{said}</p>
</div>

<style>
	.layout-menu {
		grid-area: 2 / 2;
		align-self: end;
		justify-self: start;
		margin: 0.5rem;
		pointer-events: auto;
		z-index: 6;
		display: flex;
		gap: 0.4rem;
	}
	.reset-layout {
		font-size: 0.8rem;
		padding: 0.25rem 0.6rem;
		opacity: 0.85;
	}
	.reset-layout:hover,
	.reset-layout:focus-visible {
		opacity: 1;
	}
</style>
