<script lang="ts">
	import { onMount } from 'svelte';
	import { get } from 'svelte/store';
	import { getGameClient } from '../net';
	import { diceSettled, getAnimateDiceSetting } from '../dice3d';
	import { isPhone } from '../layout/viewport';
	import {
		createCueScheduler,
		createSoundPlayer,
		createSoundWatcher,
		getSoundEffectsSetting
	} from '../sound';

	// Sound effects for what the viewer receives. Decoration only: nothing waits on it and it has
	// no markup. Browsers keep audio locked until the person touches the page, so the audio engine
	// starts on the first tap, click or key press. Without Web Audio it does nothing.
	const { state: panelState } = getGameClient();
	const enabled = getSoundEffectsSetting();
	const player = createSoundPlayer();
	const watcher = createSoundWatcher();
	const animate = getAnimateDiceSetting();
	// The dice cue and what follows it wait for the 3D throw to land when it will animate: the
	// same switch and phone test as the dice overlay, and only while its renderer works.
	const scheduler = createCueScheduler({
		play: (cue) => player.play(cue.sound),
		isEnabled: () => get(enabled),
		willAnimate: () => get(animate) && !get(isPhone) && !diceSettled.failed(),
		onSettled: (listener) => diceSettled.subscribe(listener)
	});

	onMount(() => {
		const unlock = () => player.unlock();
		const events = ['pointerdown', 'pointerup', 'touchend', 'click', 'keydown'] as const;
		for (const e of events) window.addEventListener(e, unlock, { passive: true });
		return () => {
			for (const e of events) window.removeEventListener(e, unlock);
			scheduler.dispose();
		};
	});

	// Every state is watched, so what arrives is marked as seen even while the switch is off.
	$effect(() => {
		const cues = watcher.observe($panelState);
		if (!get(enabled)) return;
		scheduler.schedule(cues);
	});
</script>
