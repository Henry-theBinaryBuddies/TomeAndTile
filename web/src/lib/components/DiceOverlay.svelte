<script lang="ts">
	import { onDestroy } from 'svelte';
	import { get } from 'svelte/store';
	import { getGameClient } from '../net';
	import { isPhone } from '../layout/viewport';
	import { holdMapEffects } from '../map';
	import {
		createDicePlayer,
		createRollWatcher,
		diceSettled,
		getAnimateDiceSetting,
		loadRenderer
	} from '../dice3d';

	// The 3D dice for rolls the viewer receives (ADR 0006). Decoration only: the roll card is
	// drawn by the chat log the moment the event arrives and does not wait for this. The stage
	// is a fixed layer over the whole page that takes no clicks, so it never moves anything.
	// It is skipped on a phone, where the panels are sheets over the map and the dice would
	// only get in the way. The library is not loaded until the first roll that is animated.
	const STAGE_ID = 'dice3d-stage';
	const { state: panelState } = getGameClient();
	const animate = getAnimateDiceSetting();

	let active = $state(false);
	const player = createDicePlayer({
		load: () => loadRenderer(`#${STAGE_ID}`),
		isEnabled: () => get(animate) && !get(isPhone),
		onActive: (on) => {
			active = on;
			// The map's attack effects wait while the 3D dice are over it (ADR 0006).
			holdMapEffects(on);
		},
		onSettled: (remaining) => diceSettled.notify(remaining),
		onFailed: () => diceSettled.markFailed()
	});
	const watcher = createRollWatcher();

	// Every state is watched, so rolls are marked as seen even while the switch is off.
	$effect(() => {
		const { fresh, undone } = watcher.observe($panelState);
		player.remove(undone);
		if (fresh.length > 0) player.play(fresh);
	});

	$effect(() => {
		if (!$animate || $isPhone) player.stop();
	});

	onDestroy(() => {
		player.stop();
		holdMapEffects(false);
	});
</script>

<div id={STAGE_ID} class="stage" class:active aria-hidden="true"></div>

<style>
	.stage {
		position: fixed;
		inset: 0;
		z-index: 45;
		pointer-events: none;
		opacity: 0;
	}
	.stage.active {
		opacity: 1;
	}
	@media (prefers-reduced-motion: no-preference) {
		.stage {
			transition: opacity 0.2s ease;
		}
	}
	.stage :global(canvas) {
		display: block;
		width: 100%;
		height: 100%;
		pointer-events: none;
	}
</style>
