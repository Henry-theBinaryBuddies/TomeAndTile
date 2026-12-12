<!--
	Full-window map. The canvas in the slot belongs to the renderer (crates/renderer): it is
	handed the canvas, receives every server frame, and sends token moves back through the
	socket client. Nothing in web/ draws on the canvas or reads its pixels (ADR 0011).
	The file keeps its old name so the shell's import stays the same.
-->
<script lang="ts">
	import { onMount } from 'svelte';
	import { get } from 'svelte/store';
	import { rejectionText } from '../chat';
	import {
		createHoldNotice,
		createMapController,
		createStepThrottle,
		mapEffectsHeld,
		shouldBlurOnMapPress,
		startRenderer,
		stepForKeyEvent,
		turnRefusal,
		type Step,
		type StepResult
	} from '../map';
	import { getGameClient } from '../net';
	import { noMapText } from '../status';
	import {
		endTargetingOnEscape,
		endTargetingWhenGone,
		followTargeting,
		mapPickingFor,
		pickOnMap,
		targetingSession
	} from '../sheet';

	import { howToOpen } from '../guide';
	const { state: gameState } = getGameClient();
	// Said when the table has loaded but no map image is on it.
	const emptyMap = $derived(
		noMapText({ joined: $gameState.joined, hasMap: $gameState.mapTarget !== null, role: $gameState.role })
	);

	let canvas: HTMLCanvasElement | undefined = $state();
	let slot: HTMLDivElement | undefined = $state();
	let ready = $state(false);
	// Why the map is not running, or null.
	let unavailable = $state<string | null>(null);
	// The last refusal of a token move, shown for a few seconds.
	let refusal = $state<string | null>(null);
	let refusalTimer: ReturnType<typeof setTimeout> | null = null;
	// Passes the arrow keys and WASD on to the renderer, about 6 steps a second. Null while
	// the map is not mounted.
	let stepToken: ((step: Step, repeat?: boolean) => StepResult) | null = null;
	// A step the server would refuse with not_your_turn is not sent (#208): the code it was held
	// back with during the current key press, and when to show that, once per key hold.
	let stepHeldBack: string | null = null;
	const heldBackNotice = createHoldNotice();
	// Picking targets for an ability from the Sheet: tokens can be clicked on the map too.
	const picking = $derived(mapPickingFor($targetingSession).enabled);

	function showRefusal(code: string): void {
		showNotice(rejectionText(code));
	}

	// One short notice at a time, in the page's existing status region.
	function showNotice(text: string): void {
		refusal = text;
		if (refusalTimer) clearTimeout(refusalTimer);
		refusalTimer = setTimeout(() => {
			refusal = null;
		}, 6000);
	}

	// The code the server would refuse a move of this token with on turn grounds, judged on the
	// encounters this viewer holds (for a player, their own copy). Remembered for onMapKey.
	function refuseStep(tokenId: string): string | null {
		const { role, encounters } = get(gameState);
		stepHeldBack = turnRefusal(role, encounters, tokenId);
		return stepHeldBack;
	}

	// Arrow keys and WASD step the selected token. The renderer checks the selection and the
	// viewer's permission; keys are ignored while typing or while focus is on a panel control.
	function onMapKey(e: KeyboardEvent): void {
		const step = stepForKeyEvent(e);
		if (!step || !stepToken) return;
		stepHeldBack = null;
		const result = stepToken(step, e.repeat);
		const heldBack = stepHeldBack;
		stepHeldBack = null;
		// A step held back as not your turn shows the same text as the server's refusal, once
		// per key hold, and keeps the page from scrolling.
		if (heldBackNotice(e.code, e.repeat, heldBack !== null) && heldBack) showRefusal(heldBack);
		// Every fresh press is a step; only a held key's repeats are throttled. Stop the page
		// scrolling only when a step went out or was held back, or when a held key's repeat was
		// dropped by the throttle. With nothing selected the arrow keys keep scrolling.
		if (heldBack || result !== 'refused') e.preventDefault();
	}

	// The renderer stops the default on pointerdown, so the browser would leave focus where it was
	// after a click on the map (a chat box, a button, a link, a panel grip, the Splitter) and the
	// next W would go there. Move focus off anything outside the map so the keys reach the token.
	function leaveOtherFocus(): void {
		const active = document.activeElement;
		if (active instanceof HTMLElement && shouldBlurOnMapPress(active)) active.blur();
	}

	onMount(() => {
		const target = canvas;
		const box = slot;
		if (!target || !box) return;
		// Subscribes to the socket's frames now. The Shell opens the connection after
		// its children mount, so the first Snapshot is never missed.
		const controller = createMapController({
			socket: getGameClient(),
			createRenderer: () => startRenderer(target),
			scheduler: {
				request: (callback) => requestAnimationFrame(callback),
				cancel: (handle) => cancelAnimationFrame(handle)
			},
			size: () => {
				const rect = box.getBoundingClientRect();
				return { width: rect.width, height: rect.height, devicePixelRatio: window.devicePixelRatio || 1 };
			},
			onReady: () => {
				ready = true;
			},
			onUnavailable: (message) => {
				ready = false;
				unavailable = message;
			},
			onRejection: showRefusal,
			refuseStep,
			onFrameProblem: showNotice,
			onPick: pickOnMap
		});
		// Follows the Sheet's picks: picking on or off, and which tokens are ringed. Also ends
		// picking if its character goes away while the Sheet is closed.
		stepToken = createStepThrottle(
			(dx, dy) => controller.nudgeSelected(dx, dy),
			() => performance.now()
		);
		target.addEventListener('pointerdown', leaveOtherFocus);
		const stopPicking = followTargeting(controller);
		// Reduced motion turns the renderer's spell and attack effects off, and follows changes.
		const motion = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null;
		const onMotionChange = () => controller.setReducedMotion(motion?.matches ?? false);
		onMotionChange();
		motion?.addEventListener?.('change', onMotionChange);
		// The 3D dice hold the map's effects back while they are over it, so the two never overlap.
		const stopHold = mapEffectsHeld.subscribe((held) => controller.setEffectsHeld(held));
		const stopWatching = endTargetingWhenGone(getGameClient().state);
		const observer = new ResizeObserver(() => controller.resize());
		observer.observe(box);
		// Browser zoom changes the pixel ratio without always changing the box size.
		const onWindowResize = () => controller.resize();
		window.addEventListener('resize', onWindowResize);
		return () => {
			stepToken = null;
			target.removeEventListener('pointerdown', leaveOtherFocus);
			stopPicking();
			stopWatching();
			stopHold();
			motion?.removeEventListener?.('change', onMotionChange);
			window.removeEventListener('resize', onWindowResize);
			observer.disconnect();
			if (refusalTimer) clearTimeout(refusalTimer);
			controller.destroy();
		};
	});
</script>

<!-- Escape ends target picking even while the Sheet is closed (it is, on a phone). -->
<!-- While the how-to card is open, the first Escape belongs to the card. -->
<svelte:window
	onkeydowncapture={(e) => {
		if (!$howToOpen) endTargetingOnEscape(e);
	}}
	onkeydown={onMapKey}
/>

<main id="map" class="map" aria-label="Map">
	<div id="map-canvas-slot" class="map-slot" data-map-canvas-slot bind:this={slot}>
		<canvas bind:this={canvas} aria-hidden="true"></canvas>
	</div>
	{#if unavailable}
		<p class="map-hint map-unavailable" role="status">{unavailable}</p>
	{:else if !ready}
		<p class="map-hint" role="status">Loading the map…</p>
	{:else if emptyMap}
		<p class="map-hint" role="status">{emptyMap}</p>
	{/if}
</main>

<!--
	Outside <main>: a fixed element is its own stacking layer, so inside it the notice could
	never rise above the docked panels. The region stays in the page so screen readers
	announce the text when it appears.
-->
<div class="map-refusal-region" role="status">
	{#if picking}
		<p class="map-refusal map-picking">
			{ready
				? 'Picking targets: click or tap a token on the map, or use the list in the Sheet. Confirm or cancel in the Sheet, or press Escape.'
				: 'Picking targets: use the list in the Sheet. Confirm or cancel in the Sheet, or press Escape.'}
		</p>
	{/if}
	{#if refusal}
		<p class="map-refusal">{refusal}</p>
	{/if}
</div>

<style>
	/* The picking notice and a refusal can both show: keep a gap between them. */
	.map-refusal-region .map-refusal + .map-refusal {
		margin-top: 0.4rem;
	}
</style>
