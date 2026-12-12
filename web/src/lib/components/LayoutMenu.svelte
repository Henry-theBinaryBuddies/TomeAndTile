<script lang="ts">
	import { layout } from '../layout/store';
	import { requestHowTo } from '../guide';

	// One button that puts the panels back where they started. It sits in the corner of the map
	// area, where it is easy to find and never covers a panel.
	// On the phone-tab layout the same button sits in the top corner instead (`phone`).
	let { phone = false }: { phone?: boolean } = $props();
	let said = $state('');

	function reset() {
		layout.reset();
		// Said again even if pressed twice in a row, so a screen reader announces each press.
		said = said === 'Layout reset to the default.' ? 'Layout reset to the default. ' : 'Layout reset to the default.';
	}
</script>

<div class="layout-menu" class:phone>
	<button type="button" class="reset-layout" onclick={reset}>Reset layout</button>
	<!-- HowToPlay puts focus back here by the howto-menu-button class when the card closes. -->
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
	/* Phone tabs: there is no map grid, so the button is pinned to the top corner with a touch-sized target. */
	.layout-menu.phone {
		grid-area: auto;
		position: fixed;
		top: max(0.5rem, var(--safe-top, 0px));
		left: max(0.5rem, var(--safe-left, 0px));
		margin: 0;
		z-index: 26;
	}
	.layout-menu.phone .reset-layout {
		min-height: var(--control);
		min-width: var(--control);
		padding: 0.25rem 0.8rem;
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
