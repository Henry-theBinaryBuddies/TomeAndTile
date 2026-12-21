<script lang="ts">
	import { getGameClient } from '../net';
	import { rejectionText } from '../chat';
	import {
		NO_ACTIVE_MAP,
		NO_DOORS,
		buildSetDoorKind,
		canUseGmTools,
		doorActionLabel,
		doorEntries,
		doorRefusal,
		type DoorEntry
	} from '../gmtools';

	// Opens and closes the active map's doors (ADR 0021; GM only in Part A). A door shows open or
	// closed only when the server's SceneUpserted arrives; pressing the button changes nothing here.
	const client = getGameClient();
	const { state: gameState, lastRejection } = client;

	const gm = $derived(canUseGmTools($gameState.role));
	const doors = $derived(doorEntries($gameState.doors, $gameState.mapTarget));
	// Only the last thing sent from here: an old refusal goes away with the next try.
	let sentId = $state<string | null>(null);
	let note = $state('');
	const refusal = $derived(doorRefusal($lastRejection, sentId));
	const rejection = $derived(refusal === null ? '' : rejectionText(refusal));

	function toggle(door: DoorEntry) {
		const sceneId = $gameState.activeSceneId;
		if (sceneId === '') return;
		client.clearRejection();
		sentId = client.send(buildSetDoorKind(sceneId, door.wallId, !door.open));
		note = sentId ? 'Sent to the server.' : 'Not connected. Nothing was sent.';
	}
</script>

{#if gm}
	<section class="doors" aria-labelledby="doors-title">
		<h3 id="doors-title">Doors on this map</h3>
		{#if $gameState.activeSceneId === ''}
			<p class="note">{NO_ACTIVE_MAP}</p>
		{:else if doors.length === 0}
			<p class="note">{NO_DOORS}</p>
		{:else}
			<ul aria-label="Doors on this map">
				<!-- Not keyed by wallId: an unvalidated seed can repeat an id, and a duplicate key
				     would throw and take the GM tools down with it. -->
				{#each doors as door}
					<li>
						<span class="name">{door.label}</span>
						<span class="state" class:open={door.open}>{door.open ? 'Open' : 'Closed'}</span>
						<button
							type="button"
							data-door={door.wallId}
							aria-label={doorActionLabel(door)}
							onclick={() => toggle(door)}>{door.open ? 'Close door' : 'Open door'}</button
						>
					</li>
				{/each}
			</ul>
		{/if}
		<p class="note" role="status" aria-live="polite">{rejection ? '' : note}</p>
		{#if rejection}<p class="error" role="alert">{rejection}</p>{/if}
	</section>
{/if}

<style>
	.doors {
		display: flex;
		flex-direction: column;
		gap: 0.3rem;
		min-width: 0;
	}
	h3 {
		margin: 0;
		font-size: 1rem;
	}
	ul {
		display: flex;
		flex-direction: column;
		gap: 0.6rem;
		margin: 0;
		padding: 0;
		list-style: none;
	}
	li {
		display: flex;
		flex-wrap: wrap;
		gap: 0.4rem 0.6rem;
		align-items: center;
	}
	.name {
		overflow-wrap: anywhere;
	}
	.state {
		color: var(--muted);
		font-size: 0.85rem;
	}
	.state.open {
		color: var(--text);
	}
	.note {
		margin: 0;
		color: var(--muted);
		min-height: 1.2em;
	}
	.error {
		margin: 0;
		color: #ff9e9e;
	}
</style>
