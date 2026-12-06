<script lang="ts">
	import { tick, untrack } from 'svelte';
	import { Role } from '@tomeandtile/contracts';
	import { getGameClient } from '../net';
	import {
		buildUndoKind,
		buildUseAgainKind,
		noteAfterUndone,
		rejectionText,
		rememberedUse,
		rerollBlockedReason,
		rerollNext,
		showOverrides,
		UNDO_WAITING_NOTE,
		undoQuestion,
		type ResultCardView
	} from '../chat';

	// The GM's Undo and Re-roll for one result card. The card says "Undone" only when the server's
	// EventUndone arrives. Re-roll is Undo, then the same use again once the server has undone it:
	// if the undo is refused, nothing else is sent.
	let {
		view,
		seqs,
		clientIntentId,
		undone
	}: { view: ResultCardView; seqs: readonly bigint[]; clientIntentId: string; undone: boolean } = $props();

	const client = getGameClient();
	const { state: gameState, lastRejection } = client;
	// Unique per card: two cards never share an element id.
	const uid = $props.id();

	const show = $derived(showOverrides($gameState.role, undone));
	const targetNames = $derived(view.targets.map((t) => t.name));
	const rerollWhy = $derived(rerollBlockedReason(clientIntentId));

	let asking = $state<'undo' | 'reroll' | null>(null);
	let sentIds = $state<string[]>([]);
	let undoId = $state<string | null>(null);
	let rerolling = $state(false);
	let note = $state('');
	let undoButton = $state<HTMLButtonElement>();
	let rerollButton = $state<HTMLButtonElement>();
	// The safe answer of this card's question ("Keep it"), where focus goes when it opens.
	let keepButton = $state<HTMLButtonElement>();

	const rejection = $derived(
		$lastRejection && sentIds.includes($lastRejection.clientIntentId)
			? rejectionText($lastRejection.code)
			: ''
	);
	// Remembered when it arrives: a later refusal of something else replaces `lastRejection`, and
	// a Re-roll that was waiting on this answer must not be left waiting.
	let undoRefused = $state(false);
	// The server said this was already undone: Undo and Re-roll have nothing left to do.
	let knownUndone = $state(false);
	$effect(() => {
		const r = $lastRejection;
		if (!r) return;
		untrack(() => {
			if (undoId !== null && r.clientIntentId === undoId) undoRefused = true;
			if (r.code === 'already_undone' && sentIds.includes(r.clientIntentId)) knownUndone = true;
		});
	});

	async function ask(what: 'undo' | 'reroll') {
		asking = what;
		await tick();
		keepButton?.focus();
	}

	async function stopAsking() {
		const was = asking;
		asking = null;
		await tick();
		(was === 'reroll' ? rerollButton : undoButton)?.focus();
	}

	function sendUndo(): string | null {
		const kind = buildUndoKind(seqs);
		if (!kind) {
			note = 'This result has no event to undo.';
			return null;
		}
		client.clearRejection();
		undoRefused = false;
		const id = client.send(kind);
		if (!id) {
			note = 'Not connected. Nothing was sent.';
			return null;
		}
		sentIds = [...sentIds, id];
		undoId = id;
		note = UNDO_WAITING_NOTE;
		return id;
	}

	function confirm() {
		const was = asking;
		asking = null;
		if (!sendUndo()) return;
		rerolling = was === 'reroll';
	}

	// A plain Undo: once the server has undone the card, the waiting note goes. Without this it
	// stayed under the "Undone" card for good.
	$effect(() => {
		if (!undone || rerolling) return;
		untrack(() => {
			note = noteAfterUndone(note, undone, rerolling);
		});
	});

	// Re-roll: once the server has undone the card, send the use again, once.
	$effect(() => {
		if (!rerolling) return;
		const next = rerollNext(undoRefused, undone);
		if (next === 'wait') return;
		rerolling = false;
		if (next === 'stop') {
			note = '';
			return;
		}
		const use = rememberedUse(clientIntentId);
		if (!use) return;
		untrack(() => {
			const id = client.send(buildUseAgainKind(use));
			if (id) {
				sentIds = [...sentIds, id];
				note = 'Rolled again. The new result is below.';
			} else note = 'Not connected. The use was not sent again.';
		});
	});
</script>

{#if $gameState.role === Role.GM && (show || rerolling || rejection || note)}
	<div class="gm">
		{#if show}
			{#if asking}
				<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
				<div
					role="group"
					aria-label={undoQuestion(view.abilityName, view.sourceName, targetNames)}
					onkeydown={(e) => {
						if (e.key === 'Escape' && !e.isComposing) {
							e.preventDefault();
							e.stopPropagation();
							stopAsking();
						}
					}}
				>
					<span>
						{asking === 'reroll'
							? `${undoQuestion(view.abilityName, view.sourceName, targetNames).slice(0, -1)} and roll it again?`
							: undoQuestion(view.abilityName, view.sourceName, targetNames)}
					</span>
					<button type="button" onclick={confirm}>Yes</button>
					<button type="button" bind:this={keepButton} onclick={stopAsking}>Keep it</button>
				</div>
			{:else}
				<button type="button" bind:this={undoButton} disabled={knownUndone} onclick={() => ask('undo')}>
					Undo
				</button>
				<button
					type="button"
					bind:this={rerollButton}
					disabled={rerollWhy !== '' || knownUndone}
					aria-describedby={rerollWhy ? `reroll-why-${uid}` : knownUndone ? `undone-why-${uid}` : undefined}
					onclick={() => ask('reroll')}>Re-roll</button
				>
				{#if rerollWhy}<span class="why" id="reroll-why-{uid}">{rerollWhy}</span>{/if}
				{#if knownUndone}
					<span class="why" id="undone-why-{uid}">The server says this was already undone.</span>
				{/if}
			{/if}
		{/if}
		<p class="note" role="status" aria-live="polite">{rejection ? '' : note}</p>
		{#if rejection}<p class="error" role="alert">{rejection}</p>{/if}
	</div>
{/if}

<style>
	.gm {
		display: flex;
		flex-wrap: wrap;
		gap: 0.6rem;
		align-items: center;
		margin-top: 0.6rem;
	}
	.gm button {
		min-height: 1.8rem;
		font-size: 0.85rem;
	}
	.why {
		color: var(--muted);
		font-size: 0.8rem;
	}
	.note {
		flex-basis: 100%;
		margin: 0;
		color: var(--muted);
		font-size: 0.9rem;
	}
	.error {
		flex-basis: 100%;
		margin: 0;
		color: #ff9e9e;
	}
</style>
