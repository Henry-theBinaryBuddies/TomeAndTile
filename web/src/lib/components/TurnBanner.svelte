<script lang="ts">
	import { getGameClient } from '../net';
	import { currentEncounter } from '../initiative';
	import { turnNotice } from '../guide';

	// A strip at the top of the map that says whose turn it is and what to do next. Its text comes
	// from `turnNotice`, which only reads what the server sent. The live region is always in the
	// page, so a screen reader announces the text when the turn changes.
	// `grid`: in the shell grid, at the top of the map area, below the docks. `screen`: fixed across the
	// top of a phone screen, where there is no grid.
	let { placement }: { placement: 'grid' | 'screen' } = $props();
	const { state: gameState } = getGameClient();

	const encounter = $derived(currentEncounter($gameState.encounters, $gameState.activeSceneId));
	const notice = $derived(
		turnNotice(encounter, $gameState.tokens, $gameState.role, $gameState.userId)
	);
</script>

<div class="turn-region {placement}" role="status" aria-live="polite" aria-atomic="true">
	{#if notice}
		<p class="turn {notice.kind}" aria-label={notice.announcement}>
			<strong class="heading">{notice.heading}</strong>
			<span class="text">{notice.text}</span>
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
	.turn-region.screen {
		position: fixed;
		top: max(0.5rem, env(safe-area-inset-top, 0px));
		left: max(0.5rem, var(--safe-left));
		right: max(0.5rem, var(--safe-right));
		z-index: 40;
	}
	.turn {
		margin: 0;
		padding: 0.35rem 0.8rem;
		display: flex;
		flex-wrap: wrap;
		gap: 0.15rem 0.6rem;
		align-items: baseline;
		justify-content: center;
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
