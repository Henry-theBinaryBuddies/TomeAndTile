<script lang="ts">
	import { onDestroy, tick } from 'svelte';
	import { getGameClient, type IntentKind } from '../net';
	import { Role } from '@tomeandtile/contracts';
	import { rejectionText } from '../chat';
	import { isMyToken } from '../guide';
	import { canEditConditions, conditionLabel, conditionList, roundOf, shortList } from '../conditions';
	import ConditionEditor from './ConditionEditor.svelte';
	import HealthBadge from './HealthBadge.svelte';
	import StartEncounter from './StartEncounter.svelte';
	import {
		buildEndEncounterKind,
		buildEndTurnKind,
		buildSetInitiativeKind,
		canControlEncounter,
		canEndTurn,
		canMove,
		currentEncounter,
		endTurnLocked,
		initiativeView,
		moveChanges,
		parseInitiative,
		rowKeys,
		rowLabel,
		turnAnnouncement,
		turnKey,
		type MoveDirection,
		type PendingEndTurn
	} from '../initiative';

	const client = getGameClient();
	const { state: panelState, lastRejection } = client;

	const encounter = $derived(currentEncounter($panelState.encounters, $panelState.activeSceneId));
	const view = $derived(encounter ? initiativeView(encounter, $panelState.tokens) : null);
	// One key per row that stays with its combatant when the order changes.
	const keys = $derived(view ? rowKeys(view.rows) : []);
	const isGm = $derived(canEditConditions($panelState.role));
	const gmEncounter = $derived(canControlEncounter($panelState.role));
	const currentToken = $derived(
		encounter ? $panelState.tokens[encounter.combatants[encounter.turnIndex]?.tokenId ?? ''] : undefined
	);
	// The viewer's own turn is said in words on the row, not only by the marker.
	const myTurnName = $derived(
		$panelState.role === Role.PLAYER && currentToken && isMyToken($panelState.userId, currentToken)
			? view?.currentName
			: null
	);
	const showEndTurn = $derived(
		encounter !== null &&
			encounter.combatants[encounter.turnIndex] !== undefined &&
			canEndTurn($panelState.role, $panelState.userId, currentToken)
	);

	// What was last sent from this bar, so a rejection of it can be shown here.
	let sentIds = $state<string[]>([]);
	let note = $state('');
	const rejection = $derived(
		$lastRejection && sentIds.includes($lastRejection.clientIntentId)
			? rejectionText($lastRejection.code)
			: ''
	);
	function send(kind: IntentKind): string | null {
		note = '';
		// An old refusal must not stay on screen once the GM tries something else.
		client.clearRejection();
		const id = client.send(kind);
		if (id) sentIds = [...sentIds, id];
		else note = 'Not connected. Nothing was sent.';
		return id;
	}

	// End turn is off between the click and the server's answer (a new turn, or a refusal).
	let pendingEndTurn = $state<PendingEndTurn | null>(null);
	const endTurnOff = $derived(
		encounter
			? endTurnLocked(
					pendingEndTurn,
					turnKey(encounter),
					$lastRejection && pendingEndTurn?.intentId === $lastRejection.clientIntentId
						? $lastRejection.clientIntentId
						: null
				)
			: false
	);
	function endTurn() {
		if (!encounter || endTurnOff) return;
		const id = send(buildEndTurnKind(encounter.encounterId));
		pendingEndTurn = id ? { intentId: id, turn: turnKey(encounter) } : null;
	}

	let confirmingEnd = $state(false);
	let keepButton = $state<HTMLButtonElement>();
	let endButton = $state<HTMLButtonElement>();
	async function askEnd() {
		confirmingEnd = true;
		await tick();
		keepButton?.focus();
	}
	async function cancelEnd() {
		confirmingEnd = false;
		await tick();
		endButton?.focus();
	}

	let editingOrder = $state(false);
	// Draft initiative text per row (by row key, so it stays with its combatant), shown only while
	// the order is being edited. Closing the editing mode drops every unsent draft.
	let drafts = $state<Record<string, string>>({});
	function draftFor(key: string, initiative: number): string {
		return drafts[key] ?? String(initiative);
	}
	function toggleEditOrder() {
		editingOrder = !editingOrder;
		if (!editingOrder) drafts = {};
	}
	function setInitiative(key: string, tokenId: string, initiative: number, order: number) {
		if (!encounter) return;
		// What the box shows is what is sent: an untouched box sends the number it already holds.
		const parsed = parseInitiative(draftFor(key, initiative));
		if (!parsed.ok) {
			note = parsed.reason;
			return;
		}
		send(buildSetInitiativeKind(encounter.encounterId, tokenId, parsed.value, order));
		delete drafts[key];
	}

	// After a move the server re-sends the order and the row jumps. The row follows its combatant
	// (it is keyed by it), but a browser drops the focus of an element that is moved, so the
	// focus is put back on the same combatant's button for a moment after the move.
	let follow: { key: string; dir: MoveDirection } | null = null;
	let followTimer: ReturnType<typeof setTimeout> | undefined;
	function move(index: number, dir: MoveDirection) {
		if (!encounter || !keys[index]) return;
		follow = { key: keys[index], dir };
		clearTimeout(followTimer);
		followTimer = setTimeout(() => (follow = null), 1000);
		for (const c of moveChanges(encounter.combatants, index, dir))
			send(buildSetInitiativeKind(encounter.encounterId, c.tokenId, c.initiative, c.order));
	}
	onDestroy(() => clearTimeout(followTimer));
	$effect(() => {
		void view;
		const want = follow;
		if (!want) return;
		tick().then(() => {
			const button = (d: MoveDirection) =>
				document.querySelector<HTMLButtonElement>(
					`[data-move-key="${CSS.escape(want.key)}"][data-move-dir="${d}"]`
				);
			const same = button(want.dir);
			const other = button(want.dir === 'up' ? 'down' : 'up');
			// At the end of a tied group the button is off: stay on the one that still works.
			const target = same && !same.disabled ? same : other && !other.disabled ? other : null;
			(target ?? document.getElementById(`init-${want.key}`))?.focus();
		});
	});
	function onMoveKey(e: KeyboardEvent, index: number) {
		if (e.isComposing || (e.key !== 'ArrowUp' && e.key !== 'ArrowDown')) return;
		e.preventDefault();
		move(index, e.key === 'ArrowUp' ? 'up' : 'down');
	}

	// Which row's full condition list is open, and which row's editor.
	// Both are kept by row key, so a move does not hand them to another combatant.
	let expanded = $state<string | null>(null);
	let editing = $state<{ tokenId: string; key: string } | null>(null);
	async function closeEditor() {
		const key = editing?.key ?? '';
		editing = null;
		await tick();
		document
			.querySelector<HTMLButtonElement>(`[data-edit-conditions="${CSS.escape(key)}"]`)
			?.focus();
	}
</script>

{#if view}
	<div class="initiative">
		<p class="round">Round <strong>{view.round}</strong></p>
		<!-- The turn and the round are spoken by the strip over the map (TurnBanner), which is always in
		     the page. This text is only for reading the panel, so it is not a live region (one voice). -->
		<p class="sr-only">{turnAnnouncement(view)}</p>
		<ol class="order" aria-label="Turn order">
			{#each view.rows as row, i (keys[i])}
				{@const key = keys[i]}
				{@const list = conditionList(
					$panelState.tokens[row.tokenId],
					undefined,
					$panelState.tokens,
					roundOf($panelState.encounters, row.tokenId)
				)}
				{@const short = shortList(list.items)}
				<li class:current={row.current} aria-current={row.current ? 'true' : undefined}>
					{#if row.current}<span class="marker" aria-hidden="true">▶</span>{/if}
					<span class="name">{rowLabel(row)}</span>
					{#if row.current && myTurnName}<span class="you">Your turn</span>{/if}
					{#if editingOrder && gmEncounter}
						<form
							class="edit"
							onsubmit={(e) => {
								e.preventDefault();
								setInitiative(key, row.tokenId, row.initiative, encounter?.combatants[row.index]?.order ?? 0);
							}}
						>
							<label class="sr-only" for="init-{key}">Initiative for {row.name}</label>
							<input
								id="init-{key}"
								class="num"
								inputmode="numeric"
								autocomplete="off"
								value={draftFor(key, row.initiative)}
								oninput={(e) => (drafts[key] = e.currentTarget.value)}
								onkeydown={(e) => {
									if (e.key === 'Escape' && !e.isComposing) {
										e.preventDefault();
										e.stopPropagation();
										delete drafts[key];
										e.currentTarget.value = String(row.initiative);
									}
								}}
							/>
							<button type="submit" class="more">Set</button>
							{#if encounter}
								<button
									type="button"
									class="more"
									disabled={!canMove(encounter.combatants, row.index, 'up')}
									aria-label={`Move ${row.name} up among equal initiatives`}
									data-move-key={key}
									data-move-dir="up"
									onkeydown={(e) => onMoveKey(e, row.index)}
									onclick={() => move(row.index, 'up')}>▲</button
								>
								<button
									type="button"
									class="more"
									disabled={!canMove(encounter.combatants, row.index, 'down')}
									aria-label={`Move ${row.name} down among equal initiatives`}
									data-move-key={key}
									data-move-dir="down"
									onkeydown={(e) => onMoveKey(e, row.index)}
									onclick={() => move(row.index, 'down')}>▼</button
								>
							{/if}
						</form>
					{:else}
						<span class="score" title="Initiative">{row.initiative}</span>
					{/if}
					<HealthBadge view={row.health} />
					{#if row.current}<span class="sr-only">(current turn)</span>{/if}
					{#if list.items.length > 0}
						<!-- Everything for screen readers; the visible short list is hidden from them. -->
						<span class="sr-only">Conditions: {short.full}</span>
						<span class="conds" aria-hidden="true" title={short.full}>
							{(expanded === key ? list.items.map(conditionLabel) : short.shown.map((i) => i.name)).join(', ')}
						</span>
						{#if short.hidden > 0}
							<button
								type="button"
								class="more"
								aria-expanded={expanded === key}
								aria-label={`Show all ${list.items.length} conditions for ${row.name}`}
								onclick={() => (expanded = expanded === key ? null : key)}
							>
								{expanded === key ? 'less' : `+${short.hidden}`}
							</button>
						{/if}
					{/if}
					{#if isGm}
						<button
							type="button"
							class="more"
							data-edit-conditions={key}
							aria-label={`Edit conditions for ${row.name}`}
							onclick={() => (editing = { tokenId: row.tokenId, key })}
						>
							Conditions
						</button>
					{/if}
				</li>
			{/each}
		</ol>
		{#if encounter && (showEndTurn || gmEncounter)}
			<div class="controls">
				{#if showEndTurn}
					<button type="button" disabled={endTurnOff} onclick={endTurn}>End turn</button>
				{/if}
				{#if gmEncounter}
					<button type="button" aria-pressed={editingOrder} onclick={toggleEditOrder}>
						{editingOrder ? 'Done editing order' : 'Edit order'}
					</button>
					{#if confirmingEnd}
						<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
						<span
							role="group"
							aria-label="Confirm ending the encounter"
							onkeydown={(e) => {
								if (e.key === 'Escape' && !e.isComposing) {
									e.preventDefault();
									e.stopPropagation();
									cancelEnd();
								}
							}}
						>
							End the encounter?
							<button
								type="button"
								onclick={() => {
									send(buildEndEncounterKind(encounter.encounterId));
									confirmingEnd = false;
								}}>Yes, end it</button
							>
							<button type="button" bind:this={keepButton} onclick={cancelEnd}>Keep going</button>
						</span>
					{:else}
						<button type="button" bind:this={endButton} onclick={askEnd}>End encounter</button>
					{/if}
				{/if}
			</div>
		{/if}
		<p class="note" role="status" aria-live="polite">{note}</p>
		{#if rejection}<p class="error" role="alert">{rejection}</p>{/if}
		{#if editing}
			<!-- Keyed: another row starts a new editor, never the old boxes on a new token. -->
			{#key editing.tokenId}
				<ConditionEditor tokenId={editing.tokenId} onclose={closeEditor} />
			{/key}
		{/if}
	</div>
{:else if gmEncounter}
	<!-- Closed until the GM wants it, so the top bar stays slim and the map keeps its room. -->
	<details class="start-drawer">
		<summary>Start an encounter</summary>
		<StartEncounter />
	</details>
{:else}
	<p class="empty">No combat in progress.</p>
{/if}

<style>
	/* The viewer's own turn, in words. */
	.you {
		font-size: 0.75rem;
		font-weight: 700;
		padding: 0 0.4rem;
		border: 1px solid var(--accent);
		border-radius: 0.6rem;
	}
	.start-drawer summary {
		cursor: pointer;
		font-weight: 600;
		padding: 0.2rem 0;
	}
	.initiative {
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem 0.9rem;
		align-items: center;
	}
	.round {
		margin: 0;
		color: var(--muted);
	}
	.round strong {
		color: var(--text);
	}
	.order {
		display: flex;
		flex-wrap: wrap;
		gap: 0.4rem;
		margin: 0;
		padding: 0;
		list-style: none;
		min-width: 0;
	}
	li {
		display: flex;
		/* A row with health, conditions and GM controls wraps onto more lines instead of
		   squeezing the name into a column of single letters on a phone (#113). */
		flex-wrap: wrap;
		gap: 0.6rem;
		align-items: center;
		max-width: 100%;
		min-width: 0;
		padding: 0.3rem 0.8rem;
		background: var(--panel-head);
		border: 1px solid var(--border);
		border-radius: 1.2rem;
	}
	li.current {
		border-color: var(--accent);
		box-shadow: inset 0 0 0 1px var(--accent);
		font-weight: 600;
	}
	.marker {
		color: var(--accent);
	}
	.name {
		flex: 0 1 auto;
		min-width: min(100%, 5rem);
		overflow-wrap: break-word;
	}
	.conds {
		color: var(--muted);
		font-size: 0.85rem;
		font-weight: 400;
		overflow-wrap: anywhere;
	}
	.more {
		min-height: 1.6rem;
		padding: 0 0.4rem;
		font-size: 0.8rem;
	}
	.score {
		color: var(--muted);
		font-size: 0.85rem;
		font-weight: 400;
	}
	.controls {
		display: flex;
		flex-wrap: wrap;
		gap: 0.4rem;
		align-items: center;
		flex-basis: 100%;
	}
	.edit {
		display: flex;
		gap: 0.25rem;
		align-items: center;
	}
	.num {
		width: 3.5rem;
		min-height: 1.8rem;
	}
	.note {
		margin: 0;
		color: var(--muted);
	}
	.error {
		margin: 0;
		color: #ff9e9e;
	}
	/* On a phone each combatant is a full-width row, so the list reads as a list. */
	@media (max-width: 640px) {
		.order {
			flex-direction: column;
			flex-wrap: nowrap;
		}
		li {
			width: 100%;
		}
	}
	.empty {
		margin: 0;
		color: var(--muted);
	}
</style>
