// The only file in `web/media/` that imports `livekit-client` (ADR 0007, web/media/CLAUDE.md).
// `client.ts` talks only to the `RoomLike` interface below, so a test can supply a fake room
// with no LiveKit import and no real SFU, and the exported `MediaClient` interface in
// `client.ts` never carries a LiveKit type.
import {
	DisconnectReason,
	MediaDeviceFailure,
	Room,
	RoomEvent,
	Track,
	type LocalParticipant,
	type Participant
} from 'livekit-client';
import type {
	DeviceKind,
	MediaDeviceOption,
	MediaFailureKind,
	ParticipantInfo,
	TrackAvailability,
	TrackKind
} from './types';

/** Why the room disconnected, classified into the few reasons `client.ts` treats differently —
 * never LiveKit's own `DisconnectReason` type, so no LiveKit type crosses into `client.ts`.
 * `'other'` covers everything `client.ts` should still try to reconnect from (a dropped network
 * connection, a server restart, and so on). */
export type DisconnectCause = 'duplicate_identity' | 'removed' | 'room_closed' | 'other';

function classifyDisconnect(reason: DisconnectReason | undefined): DisconnectCause {
	switch (reason) {
		case DisconnectReason.DUPLICATE_IDENTITY:
			return 'duplicate_identity';
		case DisconnectReason.PARTICIPANT_REMOVED:
			return 'removed';
		case DisconnectReason.ROOM_DELETED:
			return 'room_closed';
		default:
			return 'other';
	}
}

/** A failure classified well enough for `client.ts` to turn into a `MediaFailure`. */
export class RoomFailure extends Error {
	readonly kind: MediaFailureKind | 'other';
	constructor(kind: RoomFailure['kind'], message: string) {
		super(message);
		this.name = 'RoomFailure';
		this.kind = kind;
	}
}

/** The message keeps the browser's own error text (for example `NotReadableError: Could not
 * start video source`), so the video panel's "Details:" line can tell a busy device from a
 * missing one, or a blocked prompt from a denied one (#250). The panel's plain-language line
 * comes from the kind; the fixed strings here are only a fallback when the error has no text. */
function classifyDeviceError(error: unknown): RoomFailure {
	const failure = MediaDeviceFailure.getFailure(error);
	const detail = describeDeviceError(error);
	if (failure === MediaDeviceFailure.PermissionDenied) {
		return new RoomFailure('permission_denied', detail || 'Camera or microphone permission was denied.');
	}
	if (failure === MediaDeviceFailure.NotFound || failure === MediaDeviceFailure.DeviceInUse) {
		return new RoomFailure('no_device', detail || 'No usable camera or microphone was found.');
	}
	return new RoomFailure('other', detail || describeError(error));
}

function describeError(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}

/** A device error's name and message, such as `NotAllowedError: Permission denied`. The name
 * (a DOMException's `NotAllowedError`, `NotFoundError`, `NotReadableError`, ...) is what tells
 * the failures apart, so it is kept unless it is the generic `Error` or the message already
 * starts with it. Empty when the error carries no text at all. */
function describeDeviceError(error: unknown): string {
	if (error == null) return '';
	// Any object with a name, as livekit-client's own `getFailure` checks, not only an `Error`.
	if (typeof error !== 'object') return String(error).trim();
	const { name, message } = error as { name?: unknown; message?: unknown };
	if (typeof name !== 'string' && typeof message !== 'string') return String(error).trim();
	return joinNameAndMessage(
		typeof name === 'string' ? name.trim() : '',
		typeof message === 'string' ? message.trim() : ''
	);
}

function joinNameAndMessage(name: string, message: string): string {
	if (!name || name === 'Error' || message.startsWith(name)) return message;
	return message ? `${name}: ${message}` : name;
}

function trackSource(kind: TrackKind) {
	return kind === 'audio' ? Track.Source.Microphone : Track.Source.Camera;
}

function trackAvailability(participant: Participant | LocalParticipant, source: Track.Source): TrackAvailability {
	const publication = participant.getTrackPublication(source);
	return { published: !!publication, subscribed: publication?.isSubscribed ?? false };
}

function toParticipantInfo(participant: Participant | LocalParticipant, isLocal: boolean): ParticipantInfo {
	return {
		id: participant.identity,
		name: participant.name || participant.identity,
		isLocal,
		micEnabled: participant.isMicrophoneEnabled,
		cameraEnabled: participant.isCameraEnabled,
		mic: trackAvailability(participant, Track.Source.Microphone),
		camera: trackAvailability(participant, Track.Source.Camera),
		isSpeaking: participant.isSpeaking
	};
}

/** The subset of a connected LiveKit room `client.ts` needs. */
export interface RoomLike {
	connect(url: string, token: string): Promise<void>;
	disconnect(): Promise<void>;
	/** `deviceId`, when given, captures that device from the start instead of the system
	 * default, so a remembered device choice never opens the wrong one first and switches. */
	setMicrophoneEnabled(enabled: boolean, deviceId?: string): Promise<void>;
	setCameraEnabled(enabled: boolean, deviceId?: string): Promise<void>;
	switchActiveDevice(kind: DeviceKind, deviceId: string): Promise<void>;
	participants(): ParticipantInfo[];
	attach(participantId: string, kind: TrackKind, element: HTMLMediaElement): boolean;
	detach(participantId: string, kind: TrackKind, element: HTMLMediaElement): void;
	/** Resumes blocked audio playback from a user gesture (for example a click handler). */
	startAudioPlayback(): Promise<void>;
	isAudioPlaybackBlocked(): boolean;
	onDisconnected(callback: (cause: DisconnectCause) => void): void;
	onParticipantsChanged(callback: () => void): void;
	onAudioPlaybackStatusChanged(callback: (blocked: boolean) => void): void;
	/** Removes every listener this wrapper registered. Called once per room, during teardown;
	 * a fake room's events after this point must produce no further effect. */
	dispose(): void;
}

// Issue #160: the first live-device check found the camera never reaching a weak-uplink phone.
// Both are off by default in livekit-client — adaptiveStream caps a subscriber's received
// resolution to what their tile actually renders, and dynacast stops publishing a simulcast
// layer nobody is subscribed to, so a phone on a bad connection no longer has to push full
// quality to every viewer regardless of their tile size.
const DEFAULT_ROOM_OPTIONS = { adaptiveStream: true, dynacast: true };

/** Wraps a real `livekit-client` `Room` as a `RoomLike`. */
export function wrapLiveKitRoom(room: Room = new Room(DEFAULT_ROOM_OPTIONS)): RoomLike {
	const findParticipant = (participantId: string): Participant | LocalParticipant | undefined =>
		room.localParticipant.identity === participantId
			? room.localParticipant
			: room.remoteParticipants.get(participantId);

	// Tracked so `dispose()` can remove exactly the listeners this wrapper added, rather than
	// every listener on the room (which could belong to another part of the app).
	const registeredListeners: Array<[RoomEvent, (...args: any[]) => void]> = [];
	function addListener(event: RoomEvent, callback: (...args: any[]) => void) {
		room.on(event, callback);
		registeredListeners.push([event, callback]);
	}

	return {
		async connect(url, token) {
			try {
				await room.connect(url, token);
			} catch (error) {
				throw new RoomFailure('token_refused', describeError(error));
			}
		},
		async disconnect() {
			await room.disconnect();
		},
		async setMicrophoneEnabled(enabled, deviceId) {
			try {
				await room.localParticipant.setMicrophoneEnabled(enabled, deviceId ? { deviceId } : undefined);
			} catch (error) {
				throw classifyDeviceError(error);
			}
		},
		async setCameraEnabled(enabled, deviceId) {
			try {
				await room.localParticipant.setCameraEnabled(enabled, deviceId ? { deviceId } : undefined);
			} catch (error) {
				throw classifyDeviceError(error);
			}
		},
		async switchActiveDevice(kind, deviceId) {
			try {
				await room.switchActiveDevice(kind, deviceId);
			} catch (error) {
				throw classifyDeviceError(error);
			}
		},
		participants() {
			const list = [toParticipantInfo(room.localParticipant, true)];
			for (const participant of room.remoteParticipants.values()) {
				list.push(toParticipantInfo(participant, false));
			}
			return list;
		},
		attach(participantId, kind, element) {
			const track = findParticipant(participantId)?.getTrackPublication(trackSource(kind))?.track;
			if (!track) return false;
			track.attach(element);
			return true;
		},
		detach(participantId, kind, element) {
			findParticipant(participantId)?.getTrackPublication(trackSource(kind))?.track?.detach(element);
		},
		async startAudioPlayback() {
			await room.startAudio();
		},
		isAudioPlaybackBlocked() {
			return !room.canPlaybackAudio;
		},
		onDisconnected(callback) {
			addListener(RoomEvent.Disconnected, (reason?: DisconnectReason) => callback(classifyDisconnect(reason)));
		},
		onParticipantsChanged(callback) {
			addListener(RoomEvent.ParticipantConnected, callback);
			addListener(RoomEvent.ParticipantDisconnected, callback);
			addListener(RoomEvent.TrackMuted, callback);
			addListener(RoomEvent.TrackUnmuted, callback);
			// TrackPublished/TrackUnpublished (a remote participant's track becoming known at
			// all) are distinct from TrackSubscribed/TrackUnsubscribed (that track's media
			// actually arriving): without the former, a tile has no "waiting for video" state to
			// show between "camera off" and the subscription completing.
			addListener(RoomEvent.TrackPublished, callback);
			addListener(RoomEvent.TrackUnpublished, callback);
			addListener(RoomEvent.TrackSubscribed, callback);
			addListener(RoomEvent.TrackUnsubscribed, callback);
			addListener(RoomEvent.LocalTrackPublished, callback);
			addListener(RoomEvent.LocalTrackUnpublished, callback);
			addListener(RoomEvent.ActiveSpeakersChanged, callback);
		},
		onAudioPlaybackStatusChanged(callback) {
			addListener(RoomEvent.AudioPlaybackStatusChanged, () => callback(!room.canPlaybackAudio));
		},
		dispose() {
			for (const [event, callback] of registeredListeners) room.off(event, callback);
			registeredListeners.length = 0;
		}
	};
}

/**
 * Lists local devices of one kind. Passes `requestPermissions: false` so that merely listing
 * devices (for example to populate a picker before joining) never itself prompts for camera or
 * microphone access — only `join()`/`enableCamera()` do that.
 */
export async function listLocalDevices(kind: DeviceKind): Promise<MediaDeviceOption[]> {
	const devices = await Room.getLocalDevices(kind, false);
	return devices.map((device, index) => ({
		deviceId: device.deviceId,
		label: device.label || `${kind === 'audioinput' ? 'Microphone' : 'Camera'} ${index + 1}`
	}));
}
