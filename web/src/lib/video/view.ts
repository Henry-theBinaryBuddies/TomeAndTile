// Plain-language text and small decisions for the Video panel. No LiveKit here, and no
// game rules: it only describes what the media client reports. Text that came from a
// person or the server (a participant's name) is returned as text, never as HTML.
import type { MediaClientState, MediaFailureKind, MediaStatus, ParticipantInfo } from '../../../media/index';

const FAILURE_TEXT: Record<MediaFailureKind, string> = {
	permission_denied:
		'The browser did not allow the camera or microphone. Allow it in the site settings, then try again.',
	no_device: 'No camera or microphone was found. Plug one in, then try again.',
	// Also covers a server with video turned off (media_not_configured) and no reply at all.
	token_refused:
		'The server did not let you into the call. Video may not be set up on this server, or it did not answer. Try again later.',
	connection_lost: 'The call connection was lost. Try joining again.',
	joined_elsewhere: 'You joined the call from another tab or device.',
	removed: 'You were removed from the call.',
	room_closed: 'The call has ended.'
};

/** What to tell the person about a failure. The plain-language line above is always the main
 * message; the module's own message, when it adds something, is shown beside it by `failureDetail`. */
export function failureText(kind: string): string {
	return (
		(FAILURE_TEXT as Record<string, string>)[kind] ?? 'Something went wrong with the call. Try again.'
	);
}

/** The most of the module's own message that is shown. Browser and device errors are short. */
export const FAILURE_DETAIL_MAX = 200;

/**
 * The module's own message for a failure (for example the browser's or the device's error text),
 * so a failure on a real device can be told apart: permission denied, device in use, a dropped
 * token. Empty when there is nothing to add: no message, or one that only repeats the
 * plain-language line. Always returned as text, never as HTML, and cut at FAILURE_DETAIL_MAX.
 */
export function failureDetail(failure: { kind: string; message: string } | null | undefined): string {
	if (!failure) return '';
	const message = (failure.message ?? '').replace(/\s+/g, ' ').trim();
	if (message === '') return '';
	if (message === failureText(failure.kind)) return '';
	return message.length > FAILURE_DETAIL_MAX ? `${message.slice(0, FAILURE_DETAIL_MAX - 1)}…` : message;
}

/** The label on the Join / Leave button. */
export function joinLabel(status: MediaStatus): string {
	switch (status) {
		case 'idle':
			return 'Join call';
		case 'connecting':
			return 'Joining…';
		case 'joined':
			return 'Leave call';
		case 'leaving':
			return 'Leaving…';
	}
}

/** Join and Leave only work while nothing is changing. */
export function joinDisabled(status: MediaStatus): boolean {
	return status === 'connecting' || status === 'leaving';
}

/** A short line for screen readers and the status area. Empty when idle. */
export function statusText(status: MediaStatus): string {
	switch (status) {
		case 'connecting':
			return 'Joining the call…';
		case 'joined':
			return 'You are in the call.';
		case 'leaving':
			return 'Leaving the call…';
		default:
			return '';
	}
}

/** What the Video panel shows about joining, dropping and getting back in (#107, #186). */
export interface CallView {
	/** The line for the status area. Polite for screen readers, so it names no counter. */
	statusLine: string;
	/** The label on the main button. */
	joinLabel: string;
	joinDisabled: boolean;
	/** True while the module is retrying on its own: show a way to stop it. */
	showStopTrying: boolean;
	/** What Stop trying does to the microphone. Empty unless Stop trying is shown. */
	stopNote: string;
}

type CallStateSlice = Pick<MediaClientState, 'status' | 'reconnecting' | 'reconnectAttempt' | 'wasInCall'>;

/**
 * "Join now" is hidden until this many tries have been scheduled. A press there is a new first
 * join, which does not retry: if the game socket is still down it fails once and the retries
 * stop for good. Early on, the automatic tries are the better bet.
 */
export const JOIN_NOW_AFTER_TRIES = 3;

export const RECONNECTING_TEXT = 'The call dropped. Trying to get back in…';
export const JOIN_NOW_TEXT = ' Join now tries once. If that fails, it stops trying.';
export const STOP_TRYING_NOTE =
	'Stop trying ends the call. When you join again, your microphone starts on.';
// "May", because the flag is shared by every tab and campaign in this browser, so it can be stale.
export const REJOIN_TEXT =
	'You may have been in a call before this page was closed or reloaded. If you rejoin, your camera stays off and your microphone follows your last choice.';

/**
 * How the panel describes the call. While the module retries on its own (`reconnecting`), the
 * status is idle between tries, so the plain status would say nothing; here it says the call
 * dropped and that it is trying. "Join now" comes only after a few tries (a press there is a
 * deliberate new join that does not retry), and "Stop trying" leaves the call. While the call is
 * being left the plain status wins, so it never says "trying" about a call that is ending. After a
 * reload that interrupted a call (`wasInCall`), nothing joins by itself: the panel says the call
 * may have been open and offers "Rejoin call".
 */
export function callView(state: CallStateSlice): CallView {
	if (state.reconnecting && state.status !== 'leaving') {
		const joining = state.status === 'connecting';
		const canJoinNow = !joining && state.reconnectAttempt >= JOIN_NOW_AFTER_TRIES;
		return {
			statusLine: canJoinNow ? RECONNECTING_TEXT + JOIN_NOW_TEXT : RECONNECTING_TEXT,
			joinLabel: joining ? 'Joining…' : canJoinNow ? 'Join now' : 'Trying to rejoin…',
			joinDisabled: !canJoinNow,
			showStopTrying: true,
			stopNote: STOP_TRYING_NOTE
		};
	}
	if (state.wasInCall && state.status === 'idle') {
		return {
			statusLine: REJOIN_TEXT,
			joinLabel: 'Rejoin call',
			joinDisabled: false,
			showStopTrying: false,
			stopNote: ''
		};
	}
	return {
		statusLine: statusText(state.status),
		joinLabel: joinLabel(state.status),
		joinDisabled: joinDisabled(state.status),
		showStopTrying: false,
		stopNote: ''
	};
}

/** "try 3" while reconnecting from the second try on, else an empty string. Not announced. */
export function reconnectCounter(state: Pick<MediaClientState, 'reconnecting' | 'reconnectAttempt'>): string {
	return state.reconnecting && state.reconnectAttempt > 1 ? `try ${state.reconnectAttempt}` : '';
}

/**
 * Whether to show the call's last failure. While the module is retrying, a lost connection or a
 * refused token is not news: the status line already says it is trying again.
 */
export function showFailure(state: Pick<MediaClientState, 'failure' | 'reconnecting'>): boolean {
	if (!state.failure) return false;
	if (!state.reconnecting) return true;
	return state.failure.kind !== 'connection_lost' && state.failure.kind !== 'token_refused';
}

export interface ControlView {
	/** The mic and camera buttons can be pressed. */
	enabled: boolean;
	/** Why they cannot, when that is something the person can understand. */
	reason: string;
}

/** Mute and camera buttons: only in a call, and never for a spectator (subscribe-only token). */
export function controlsView(state: Pick<MediaClientState, 'status' | 'canPublish'>): ControlView {
	if (state.status !== 'joined') return { enabled: false, reason: 'Join the call first.' };
	if (!state.canPublish) {
		return { enabled: false, reason: 'Spectators can watch and listen, but cannot use a camera or microphone.' };
	}
	return { enabled: true, reason: '' };
}

export function micButtonLabel(micEnabled: boolean): string {
	return micEnabled ? 'Turn microphone off' : 'Turn microphone on';
}

export function cameraButtonLabel(cameraEnabled: boolean): string {
	return cameraEnabled ? 'Turn camera off' : 'Turn camera on';
}

export type CameraStatus = 'on' | 'off' | 'waiting';

export interface TileView {
	id: string;
	name: string;
	micText: string;
	cameraText: string;
	/** `waiting` is a camera that is on but whose video has not arrived yet. */
	camera: CameraStatus;
	/** The person is talking right now. Shown in words as well as styling. */
	speaking: boolean;
	/** Read out for screen readers as one sentence. */
	summary: string;
}

/**
 * What a participant's tile shows. A missing name is "Unknown", never a guess. "Waiting for"
 * applies to other people only: it means they have turned the track on but it has not reached
 * this browser yet, which is different from it being off. Your own tracks need no network step.
 */
export function tileView(p: ParticipantInfo): TileView {
	const base = p.name.trim() === '' ? 'Unknown' : p.name.trim();
	const name = p.isLocal ? `${base} (you)` : base;
	const camera: CameraStatus = !p.cameraEnabled
		? 'off'
		: !p.isLocal && !p.camera.subscribed
			? 'waiting'
			: 'on';
	const micText = !p.micEnabled
		? 'Microphone off'
		: !p.isLocal && !p.mic.subscribed
			? 'Waiting for audio'
			: 'Microphone on';
	const cameraText = camera === 'off' ? 'Camera off' : camera === 'waiting' ? 'Waiting for video' : 'Camera on';
	const speaking = p.isSpeaking;
	return {
		id: p.id,
		name,
		micText,
		cameraText,
		camera,
		speaking,
		summary: `${name}. ${micText}. ${cameraText}.${speaking ? ' Speaking.' : ''}`
	};
}

/**
 * The local tile must match the Mic and Camera buttons. The media module rebuilds the
 * participant list only on remote and mute events, so for yourself the call's own mic and
 * camera state is the one to show. Other people are shown as reported.
 */
export function shownParticipant(
	p: ParticipantInfo,
	call: Pick<MediaClientState, 'micEnabled' | 'cameraEnabled'>
): ParticipantInfo {
	return p.isLocal ? { ...p, micEnabled: call.micEnabled, cameraEnabled: call.cameraEnabled } : p;
}

/** Remote participants only: the person's own microphone is never played back to them. */
export function audioParticipants(participants: readonly ParticipantInfo[]): ParticipantInfo[] {
	return participants.filter((p) => !p.isLocal);
}

/**
 * Whether to show the "enable sound" prompt: only while you are in the call. The media module
 * keeps `audioPlaybackBlocked` set after a call ends, and a prompt for a call that is over would
 * send someone to click a button that does nothing.
 */
export function showAudioPrompt(call: Pick<MediaClientState, 'status' | 'audioPlaybackBlocked'>): boolean {
	return call.audioPlaybackBlocked && call.status === 'joined';
}

/** Shown while the browser blocks sound from the call (autoplay policy). */
export const AUDIO_BLOCKED_TEXT = 'Your browser is blocking sound from the call.';
export const AUDIO_BLOCKED_BUTTON = 'Tap to enable sound';

export const DEFAULT_DEVICE_LABEL = 'Browser default';

/** A device's label, or a stand-in when the browser hides labels until permission is given. */
export function deviceLabel(label: string, index: number, kind: 'audioinput' | 'videoinput'): string {
	const trimmed = label.trim();
	if (trimmed) return trimmed;
	return `${kind === 'audioinput' ? 'Microphone' : 'Camera'} ${index + 1}`;
}
