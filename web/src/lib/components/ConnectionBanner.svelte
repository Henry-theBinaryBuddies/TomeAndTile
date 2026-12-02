<script lang="ts">
	import { onDestroy } from 'svelte';
	import { getGameClient } from '../net';
	import { connectionNotice } from '../status';

	// Says so when the connection is lost or comes back. The text comes from `connectionNotice`;
	// this only keeps the two facts it needs: has the page joined before, and did a lost
	// connection just come back (shown for a few seconds, then it goes away on its own).
	const { connection, state: gameState, signInRefused, hadToken } = getGameClient();

	let everJoined = $state(false);
	let wasCut = $state(false);
	let welcomeBack = $state(false);
	let timer: ReturnType<typeof setTimeout> | undefined;

	$effect(() => {
		const joined = $gameState.joined;
		const down = $connection !== 'open' || !joined;
		if (joined && !wasCut) everJoined = true;
		if (everJoined && down) wasCut = true;
		if (joined && wasCut && $connection === 'open') {
			wasCut = false;
			welcomeBack = true;
			clearTimeout(timer);
			timer = setTimeout(() => (welcomeBack = false), 8000);
		}
	});
	onDestroy(() => clearTimeout(timer));

	const notice = $derived(
		connectionNotice({
			connection: $connection,
			joined: $gameState.joined,
			everJoined,
			welcomeBack,
			refused: $signInRefused,
			hadToken
		})
	);
</script>

<!-- Always in the page, so a screen reader announces the text when it appears. -->
<div class="connection" role="status" aria-live="polite">
	{#if notice}
		<p class="notice {notice.kind}">{notice.text}</p>
	{/if}
</div>

<style>
	.connection {
		position: fixed;
		top: 0;
		left: 0;
		right: 0;
		z-index: 50;
		pointer-events: none;
	}
	.notice {
		margin: 0;
		padding: max(0.4rem, env(safe-area-inset-top, 0px)) max(0.75rem, var(--safe-right)) 0.4rem
			max(0.75rem, var(--safe-left));
		text-align: center;
		font-size: 0.85rem;
		color: var(--text);
		background: var(--panel-head);
		border-bottom: 1px solid var(--accent);
	}
	/* Not colour alone: the words and a heavier border also say it is a problem. */
	.notice.lost {
		border-bottom: 3px solid #ff9e9e;
		font-weight: 600;
	}
</style>
