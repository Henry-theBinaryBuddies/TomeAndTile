<script lang="ts">
	import { onMount } from 'svelte';
	import { get } from 'svelte/store';
	import { getGameClient } from '../net';
	import { createSoundPlayer, createSoundWatcher, getSoundEffectsSetting } from '../sound';

	// Sound effects for what the viewer receives. Decoration only: nothing waits on it and it has
	// no markup. Browsers keep audio locked until the person touches the page, so the audio engine
	// starts on the first tap, click or key press. Without Web Audio it does nothing.
	const { state: panelState } = getGameClient();
	const enabled = getSoundEffectsSetting();
	const player = createSoundPlayer();
	const watcher = createSoundWatcher();
	const timers = new Set<ReturnType<typeof setTimeout>>();

	onMount(() => {
		const unlock = () => player.unlock();
		const events = ['pointerdown', 'pointerup', 'touchend', 'click', 'keydown'] as const;
		for (const e of events) window.addEventListener(e, unlock, { passive: true });
		return () => {
			for (const e of events) window.removeEventListener(e, unlock);
			for (const t of timers) clearTimeout(t);
			timers.clear();
		};
	});

	// Every state is watched, so what arrives is marked as seen even while the switch is off.
	$effect(() => {
		const cues = watcher.observe($panelState);
		if (!get(enabled)) return;
		for (const cue of cues) {
			if (cue.delayMs <= 0) {
				player.play(cue.sound);
				continue;
			}
			const timer = setTimeout(() => {
				timers.delete(timer);
				if (get(enabled)) player.play(cue.sound);
			}, cue.delayMs);
			timers.add(timer);
		}
	});
</script>
