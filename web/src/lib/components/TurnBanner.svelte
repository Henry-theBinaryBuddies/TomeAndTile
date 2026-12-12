<script lang="ts">
	import { onMount } from 'svelte';
	import { getGameClient } from '../net';
	import { currentEncounter } from '../initiative';
	import { turnNotice } from '../guide';

	// A strip at the top of the map that says whose turn it is and what to do next. Its text comes
	// from `turnNotice`, which only reads what the server sent. The live region is always in the
	// page and holds the only spoken announcement of a turn (round and name, in an sr-only span);
	// the visible words are hidden from screen readers so nothing is said twice.
	// `grid`: in the shell grid, at the top of the map area, below the docks. `screen`: fixed across the
	// top of a phone screen, where there is no grid, just below the phone's layout menu.
	let { placement }: { placement: 'grid' | 'screen' } = $props();
	const { state: gameState } = getGameClient();

	const encounter = $derived(currentEncounter($gameState.encounters, $gameState.activeSceneId));
	const notice = $derived(
		turnNotice(encounter, $gameState.tokens, $gameState.role, $gameState.userId)
	);

	// On a phone the strip is fixed over the top of the screen, where a refused move or "Picking
	// targets" would also sit. Publish where the strip ends, so that notice can sit below it.
	let region = $state<HTMLDivElement>();
	onMount(() => {
		if (placement !== 'screen' || !region || typeof ResizeObserver === 'undefined') return;
		const root = document.documentElement.style;
		const publish = () => {
			const bottom = region ? region.getBoundingClientRect().bottom : 0;
			root.setProperty('--turn-banner-bottom', `${Math.max(0, Math.ceil(bottom))}px`);
		};
		const observer = new ResizeObserver(publish);
		observer.observe(region);
		publish();
		return () => {
			observer.disconnect();
			root.removeProperty('--turn-banner-bottom');
		};
	});
</script>

<div
	class="turn-region {placement}"
	role="status"
	aria-live="polite"
	aria-atomic="true"
	bind:this={region}
>
	{#if notice}
		<p class="turn {notice.kind}">
			<span class="sr-only">{notice.announcement}</span>
			<span class="words" aria-hidden="true">
				<strong class="heading">{notice.heading}</strong>
				<span class="text">{notice.text}</span>
			</span>
		</p>
	{/if}
</div>

<style>
	.turn-region {
		pointer-events: none;
		z-index: 6;
	}
	.turn-region.grid {
		grid-area: 2 / 2;
		align-self: start;
		justify-self: center;
		margin: 0.5rem;
		max-width: 40rem;
	}
	/* Below the phone's layout menu (LayoutMenu `phone`: same top, one control tall), so the strip
	   never covers Reset layout or How to play. */
	.turn-region.screen {
		position: fixed;
		top: calc(max(0.5rem, var(--safe-top)) + var(--control) + 0.4rem);
		left: max(0.5rem, var(--safe-left));
		right: max(0.5rem, var(--safe-right));
		z-index: 40;
	}
	.words {
		display: flex;
		flex-wrap: wrap;
		gap: 0.15rem 0.6rem;
		align-items: baseline;
		justify-content: center;
	}
	.turn {
		margin: 0;
		padding: 0.35rem 0.8rem;
		font-size: 0.9rem;
		color: var(--text);
		background: var(--panel-head);
		border: 1px solid var(--border);
		border-radius: 0.5rem;
	}
	/* Not colour alone: "Your turn" is in the words, and the border is heavier too. */
	.turn.yours {
		border: 3px solid var(--accent);
		font-size: 1rem;
	}
	.heading {
		font-weight: 700;
	}
	.text {
		color: var(--muted);
	}
	.yours .text {
		color: var(--text);
	}
</style>
