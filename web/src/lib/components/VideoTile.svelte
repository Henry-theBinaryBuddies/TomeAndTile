<script lang="ts">
	import type { MediaClient, MediaClientState, ParticipantInfo } from '../../../media/index';
	import { shownParticipant, tileView, track, videoTrackParams } from '../video';
	import {
		browserStorage,
		flipButtonLabel,
		loadFlip,
		saveFlip,
		showMirrored,
		watchFacing
	} from '../video/mirror';

	let {
		participant,
		media,
		call
	}: {
		participant: ParticipantInfo;
		media: MediaClient;
		/** The call's own mic and camera state (what the buttons show). */
		call: Pick<MediaClientState, 'micEnabled' | 'cameraEnabled' | 'selectedDeviceId'>;
	} = $props();

	// Yourself: the call's own mic and camera state, so the tile matches the buttons.
	const shown = $derived(shownParticipant(participant, call));
	const view = $derived(tileView(shown));

	// Display only: your own preview is mirrored (not from a back camera), and "Flip video" reverses
	// it for this tile. What is sent to others never changes.
	const storage = browserStorage();
	let backCamera = $state(false);
	// Tiles are keyed by participant id, so the saved choice is read once, before the first paint.
	// svelte-ignore state_referenced_locally
	let flipped = $state(loadFlip(storage, participant.id));
	const mirrored = $derived(showMirrored(participant.isLocal, backCamera, flipped));
	const trackParams = $derived(videoTrackParams(media, participant, call));
	// A camera switch keeps the same stream, so the selected camera is part of what to re-check.
	const facingVersion = $derived(`${trackParams.version}|${call.selectedDeviceId?.videoinput ?? ''}`);
	function toggleFlip() {
		flipped = !flipped;
		saveFlip(storage, participant.id, flipped);
	}
</script>

<article class="tile" class:speaking={view.speaking} aria-label={view.summary}>
	<div class="picture">
		<!-- Video only: sound is played by the always-present audio elements, never here. -->
		<!-- svelte-ignore a11y_media_has_caption -->
		<video
			muted
			playsinline
			aria-hidden="true"
			class:hidden={view.camera !== 'on'}
			class:mirror={mirrored}
			use:track={trackParams}
			use:watchFacing={{ version: facingVersion, onChange: (back) => (backCamera = back) }}
		></video>
		{#if view.camera !== 'on'}<span class="off" aria-hidden="true">{view.cameraText}</span>{/if}
		{#if view.camera === 'on'}
			<button
				type="button"
				class="flip"
				aria-pressed={flipped}
				aria-label={flipButtonLabel(view.name)}
				title="Flip video"
				onclick={toggleFlip}>⇋</button
			>
		{/if}
	</div>
	<p class="name" aria-hidden="true">{view.name}</p>
	<p class="state" aria-hidden="true">{view.micText}{view.speaking ? ' · Speaking' : ''}</p>
</article>

<style>
	.tile {
		background: var(--panel-head);
		border: 1px solid var(--border);
		border-radius: 8px;
		overflow: hidden;
	}
	.tile.speaking {
		border-color: var(--accent);
		box-shadow: 0 0 0 1px var(--accent);
	}
	.picture {
		position: relative;
		aspect-ratio: 4 / 3;
		background: #0e1016;
		display: grid;
		place-items: center;
	}
	video {
		width: 100%;
		height: 100%;
		object-fit: cover;
	}
	video.hidden {
		display: none;
	}
	/* Display only: your own picture like a mirror, or any tile the person flipped. */
	video.mirror {
		transform: scaleX(-1);
	}
	.flip {
		position: absolute;
		top: 0.25rem;
		right: 0.25rem;
		min-width: var(--control);
		min-height: var(--control);
		border: 1px solid var(--border);
		border-radius: 6px;
		background: rgba(14, 16, 22, 0.7);
		color: inherit;
		font-size: 1.1rem;
		cursor: pointer;
	}
	.flip[aria-pressed='true'] {
		border-color: var(--accent);
	}
	.flip:focus-visible {
		outline: 2px solid var(--accent);
		outline-offset: 2px;
	}
	.off {
		color: var(--muted);
		font-size: 0.8rem;
	}
	.name,
	.state {
		margin: 0;
		padding: 0.15rem 0.5rem;
		font-size: 0.8rem;
		overflow-wrap: anywhere;
	}
	.name {
		font-weight: 600;
		padding-top: 0.35rem;
	}
	.state {
		color: var(--muted);
		padding-bottom: 0.35rem;
	}
</style>
