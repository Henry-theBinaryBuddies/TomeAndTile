<script lang="ts">
	import { onMount, tick } from 'svelte';
	import { get } from 'svelte/store';
	import { getGameClient } from '../net';
	import { howToPlay, howToRequests, howToSession } from '../guide';
	import { isPhone } from '../layout/viewport';

	// A short card for a first visit, and a button to bring it back. It is closed with the button or
	// Escape. It is not a modal: the table behind it keeps working. Once it has been closed it is
	// not opened again by itself, only by the button. What opens and closes it is in
	// `howToSession`, which has its own tests.
	const { state: gameState } = getGameClient();
	const session = howToSession;
	const open = session.open;

	const card = $derived(howToPlay($gameState.role));
	let closeButton = $state<HTMLButtonElement>();
	let openButton = $state<HTMLButtonElement>();

	// When the role is first known, the session opens the card if that role's card was never closed.
	$effect(() => {
		if (!card) return;
		const wasOpen = get(open);
		session.roleKnown($gameState.role);
		if (!wasOpen && get(open)) tick().then(() => closeButton?.focus());
	});

	// The How to play button in the layout menu asks for the card again.
	let seenRequests = $howToRequests;
	$effect(() => {
		const n = $howToRequests;
		if (n === seenRequests) return;
		seenRequests = n;
		if (card) void reopen();
	});

	async function afterClose() {
		await tick();
		// On a desktop the button is in the layout menu: put focus back there.
		(openButton ?? document.querySelector<HTMLButtonElement>('.howto-menu-button'))?.focus();
	}
	function close() {
		session.close();
		void afterClose();
	}
	async function reopen() {
		session.reopen();
		await tick();
		closeButton?.focus();
	}
	function onKey(e: KeyboardEvent) {
		if (session.escape(e)) void afterClose();
	}
	onMount(() => {
		// Capture, so Escape reaches the card before a phone sheet sees it. The map listens in the
		// same phase, so it also checks `howToOpen` and leaves the key to the card.
		window.addEventListener('keydown', onKey, true);
		return () => window.removeEventListener('keydown', onKey, true);
	});
</script>

{#if card}
	{#if $open}
		<div class="howto" role="dialog" aria-modal="false" aria-labelledby="howto-title">
			<h2 id="howto-title">{card.title}</h2>
			<ul>
				{#each card.steps as step (step.lead)}
					<li><strong>{step.lead}.</strong> {step.text}</li>
				{/each}
			</ul>
			<button type="button" class="primary" bind:this={closeButton} onclick={close}>Got it</button>
			<p class="hint">Press Escape to close. You can open this again with the How to play button.</p>
		</div>
	{/if}
	<!-- On a desktop the button is in the layout menu. On a phone the shell has no layout menu, so
	     there it sits just above the tabs. -->
	{#if !$open && $isPhone}
		<button type="button" class="howto-open" bind:this={openButton} onclick={reopen}
			>How to play</button
		>
	{/if}
{/if}

<style>
	.howto {
		position: fixed;
		z-index: 60;
		top: 3.5rem;
		left: 50%;
		transform: translateX(-50%);
		width: min(32rem, calc(100vw - 1rem));
		max-height: calc(100vh - 5rem);
		/* dvh follows the browser bars on a phone, so the bottom is not hidden. */
		max-height: calc(100dvh - 5rem);
		overflow-y: auto;
		box-sizing: border-box;
		padding: 0.8rem 1rem;
		background: var(--panel);
		color: var(--text);
		border: 2px solid var(--accent);
		border-radius: 0.6rem;
	}
	h2 {
		margin: 0 0 0.4rem;
		font-size: 1.1rem;
	}
	ul {
		margin: 0 0 0.6rem;
		padding-left: 1.1rem;
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
	}
	.hint {
		margin: 0.4rem 0 0;
		font-size: 0.8rem;
		color: var(--muted);
	}
	.howto-open {
		position: fixed;
		z-index: 6;
		/* Above the phone tabs, at the right. */
		bottom: calc(var(--tabs-h) + 0.5rem + env(safe-area-inset-bottom, 0px));
		right: max(0.5rem, var(--safe-right));
		font-size: 0.8rem;
		padding: 0.25rem 0.6rem;
		opacity: 0.85;
	}
	.howto-open:hover,
	.howto-open:focus-visible {
		opacity: 1;
	}
</style>
