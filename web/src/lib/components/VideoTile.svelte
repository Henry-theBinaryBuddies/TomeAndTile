<script lang="ts">
	import type { MediaClient, MediaClientState, ParticipantInfo } from '../../../media/index';
	import { mirrorSelfView, shownParticipant, tileView, track, videoTrackParams } from '../video';

	let {
		participant,
		media,
		call
	}: {
		participant: ParticipantInfo;
		media: MediaClient;
		/** The call's own mic and camera state (what the buttons show). */
		call: Pick<MediaClientState, 'micEnabled' | 'cameraEnabled'>;
	} = $props();

	// Yourself: the call's own mic and camera state, so the tile matches the buttons.
	const shown = $derived(shownParticipant(participant, call));
	const view = $derived(tileView(shown));
	// Only your own picture is turned to look like a mirror (display only; what others get is
	// unchanged). A phone's back camera is not mirrored. Looked at after each attach.
	let mirror = $state(false);
	function looked(element: HTMLMediaElement) {
		mirror = mirrorSelfView(participant.isLocal, element);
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
			class:mirror
			use:track={videoTrackParams(media, participant, call, looked)}
		></video>
		{#if view.camera !== 'on'}<span class="off" aria-hidden="true">{view.cameraText}</span>{/if}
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
	video.mirror {
		transform: scaleX(-1);
	}
	video.hidden {
		display: none;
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
