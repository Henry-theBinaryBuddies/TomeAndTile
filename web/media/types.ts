// Public types for the video/voice client module (ADR 0007). None of these come from
// `livekit-client` — see `room.ts` for the only file in this module allowed to import it.

export type DeviceKind = 'audioinput' | 'videoinput';

export interface MediaDeviceOption {
	deviceId: string;
	label: string;
}

export type TrackKind = 'audio' | 'video';

/** Whether a track of one kind exists for a participant at all (`published`), and, if so,
 * whether it has actually arrived (`subscribed`). A tile tells "camera off" (not published)
 * from "waiting for video" (published but not yet subscribed) from these two booleans. For the
 * local participant `subscribed` mirrors `published`: there is no network subscription step for
 * your own track. */
export interface TrackAvailability {
	published: boolean;
	subscribed: boolean;
}

export interface ParticipantInfo {
	id: string;
	name: string;
	isLocal: boolean;
	micEnabled: boolean;
	cameraEnabled: boolean;
	mic: TrackAvailability;
	camera: TrackAvailability;
	isSpeaking: boolean;
}

export type MediaFailureKind =
	| 'permission_denied'
	| 'no_device'
	| 'token_refused'
	| 'connection_lost'
	// The following three never trigger an automatic rejoin (unlike connection_lost): the
	// server ended this participant's membership in the call on purpose, not by accident, so
	// retrying would either immediately repeat the same disconnect (joined_elsewhere) or just
	// fail again (removed, room_closed).
	| 'joined_elsewhere'
	| 'removed'
	| 'room_closed';

export interface MediaFailure {
	kind: MediaFailureKind;
	message: string;
}

export type MediaStatus = 'idle' | 'connecting' | 'joined' | 'leaving';

/** One device list per kind, refreshed on a `devicechange` event. The panel reads this instead
 * of polling `listDevices`. */
export interface DeviceLists {
	audioinput: MediaDeviceOption[];
	videoinput: MediaDeviceOption[];
}

/** The chosen device per kind, or `null` for "no explicit choice, use the default". Set by
 * `selectDevice` and kept even while idle, so a choice made before joining is remembered. */
export interface SelectedDeviceIds {
	audioinput: string | null;
	videoinput: string | null;
}

/** The subset of the Web Storage API (`localStorage`/`sessionStorage` both qualify) this module
 * needs to survive a page reload. Never stores a join token -- only device ids and whether the
 * user was in a call, both fine to keep in plain storage. A test supplies a fake backed by a
 * plain object instead of a real browser storage. */
export interface MediaStorage {
	getItem(key: string): string | null;
	setItem(key: string, value: string): void;
	removeItem(key: string): void;
}

export interface MediaClientState {
	status: MediaStatus;
	/** From the last `MediaToken`. Spectators (`false`) never get a camera or microphone. */
	canPublish: boolean;
	micEnabled: boolean;
	cameraEnabled: boolean;
	participants: ParticipantInfo[];
	/** The most recent failure, if any. Cleared on the next successful join. */
	failure: MediaFailure | null;
	devices: DeviceLists;
	selectedDeviceId: SelectedDeviceIds;
	/** True when the browser has blocked remote audio playback (a common autoplay policy).
	 * `startAudioPlayback()` resumes it from a user gesture (a click handler, for example). */
	audioPlaybackBlocked: boolean;
	/** True while the module is automatically rejoining on its own, after a dropped connection
	 * or a failed rejoin attempt (a token request that failed because the game socket was
	 * down, for example) -- distinct from a plain `idle` after the user left. Never true for
	 * the terminal disconnect kinds (`joined_elsewhere`/`removed`/`room_closed`): those stop
	 * trying rather than retry. Becomes `false` the moment a join actually succeeds. */
	reconnecting: boolean;
	/** How many automatic rejoin attempts have been made since the last successful join, for a
	 * panel that wants to show "Reconnecting (attempt 3)...". Reset to 0 once a join stays up
	 * for a few seconds. */
	reconnectAttempt: number;
	/** True when a previous session (this tab or an earlier one, before a reload) was in a
	 * call and hadn't explicitly left it -- set from storage at construction, before anything
	 * else runs, so a panel can offer a one-tap "Rejoin call" instead of auto-joining (nothing
	 * here ever opens a camera or microphone, or asks for permission, on its own). Cleared the
	 * moment `join()` or `leave()` is actually called. */
	wasInCall: boolean;
}
