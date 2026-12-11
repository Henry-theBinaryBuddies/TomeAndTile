// Attaches one participant's track to an element and detaches it again. A Svelte action:
// `use:track={{ media, participantId, kind, version }}`. The element is attached on mount,
// moved when the participant, the track kind or `version` changes, and detached when the
// element goes away. `attachTrack` says whether a track was there; callers pass a version that
// changes whenever the tile should try again (the track arrived or went away, or, for your own
// video, a change in the call's camera state), never on a speaking change.
import type { MediaClient, MediaClientState, ParticipantInfo, TrackKind } from '../../../media/index';
import { shownParticipant } from './view';

export interface TrackParams {
	media: Pick<MediaClient, 'attachTrack' | 'detachTrack'>;
	participantId: string;
	kind: TrackKind;
	/** Change this to re-attach, e.g. when a camera is switched on after the tile appeared. */
	version?: unknown;
	/** Called after each attach with whether a track was there. Used to look at the attached stream. */
	onAttach?: (element: HTMLMediaElement, attached: boolean) => void;
}

/**
 * Whether the picture on this element comes from a phone's back camera (`facingMode` is
 * "environment"). A stream that does not say (most laptop cameras) counts as a front camera.
 */
export function isBackCamera(element: Pick<HTMLMediaElement, 'srcObject'>): boolean {
	const stream = element.srcObject;
	if (!stream || typeof (stream as MediaStream).getVideoTracks !== 'function') return false;
	for (const t of (stream as MediaStream).getVideoTracks()) {
		if (t.getSettings?.().facingMode === 'environment') return true;
	}
	return false;
}

/** Your own tile is shown like a mirror, except for a back camera. Others' tiles never are. */
export function mirrorSelfView(isLocal: boolean, element: Pick<HTMLMediaElement, 'srcObject'>): boolean {
	return isLocal && !isBackCamera(element);
}

export function track(element: HTMLMediaElement, initial: TrackParams) {
	let current = initial;
	const attach = () => {
		const attached = current.media.attachTrack(current.participantId, current.kind, element);
		current.onAttach?.(element, attached);
	};
	attach();
	return {
		update(next: TrackParams) {
			if (
				next.media === current.media &&
				next.participantId === current.participantId &&
				next.kind === current.kind &&
				next.version === current.version
			) {
				return;
			}
			current.media.detachTrack(current.participantId, current.kind, element);
			current = next;
			attach();
		},
		destroy() {
			current.media.detachTrack(current.participantId, current.kind, element);
		}
	};
}

type CallLook = Pick<MediaClientState, 'micEnabled' | 'cameraEnabled'>;

/**
 * What a tile's video element passes to `track`. The version is a short text that changes only
 * when the video track itself can have changed: the camera published or not, the track arrived
 * or not (`subscribed`), and for yourself the call's camera state (the participant list does not
 * change when your own camera is published, but the video must be attached again then). A new
 * participant object with the same track state, which the media module sends on every speaking
 * change, does not change it, so the stream is not moved while someone talks.
 */
export function videoTrackParams(
	media: TrackParams['media'],
	participant: ParticipantInfo,
	call: CallLook,
	onAttach?: TrackParams['onAttach']
): TrackParams {
	const shown = shownParticipant(participant, call);
	return {
		media,
		participantId: participant.id,
		kind: 'video',
		version: `${shown.cameraEnabled}|${shown.camera.published}|${shown.camera.subscribed}`,
		onAttach
	};
}

/** What a remote participant's audio element passes to `track`. Changes only with the mic track. */
export function audioTrackParams(media: TrackParams['media'], participant: ParticipantInfo): TrackParams {
	return {
		media,
		participantId: participant.id,
		kind: 'audio',
		version: `${participant.micEnabled}|${participant.mic.published}|${participant.mic.subscribed}`
	};
}
