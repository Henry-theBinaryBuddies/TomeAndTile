// The video/voice client module (ADR 0007, web/media/CLAUDE.md). Owns the LiveKit room for one
// call, exposes only the small interface below, and never changes state outside of it.
//
// The token is kept in the closure only: never assigned to a module-level variable, never
// logged, never read back out of `MediaClientState`. See `client.test.ts` for the test that
// asserts this.
import { readable, type Readable } from 'svelte/store';
import type { MediaToken } from '@tomeandtile/contracts';
import { listLocalDevices, wrapLiveKitRoom, RoomFailure, type DisconnectCause, type RoomLike } from './room';
import type {
	DeviceKind,
	DeviceLists,
	MediaClientState,
	MediaDeviceOption,
	MediaFailure,
	MediaStorage,
	ParticipantInfo,
	SelectedDeviceIds,
	TrackAvailability,
	TrackKind
} from './types';

export type {
	DeviceKind,
	DeviceLists,
	MediaClientState,
	MediaDeviceOption,
	MediaFailure,
	MediaStorage,
	ParticipantInfo,
	SelectedDeviceIds,
	TrackAvailability,
	TrackKind
};

// A reload must only ever restore the chosen device ids and whether the user was in a call --
// never the join token (kept in memory only, see the module comment above) and nothing that
// would let this module reconnect or open a device before the user actually presses Join.
const STORAGE_KEY = 'tomeandtile:media';

interface StoredMedia {
	selectedDeviceId: SelectedDeviceIds;
	wasInCall: boolean;
}

function noopStorage(): MediaStorage {
	return { getItem: () => null, setItem: () => {}, removeItem: () => {} };
}

function defaultStorage(): MediaStorage {
	// No-op outside a real browser (SSR, or a test constructing the client directly), the same
	// spirit as `defaultOnDeviceChange` below.
	if (typeof localStorage === 'undefined') return noopStorage();
	return localStorage;
}

function readStoredMedia(storage: MediaStorage): StoredMedia | null {
	try {
		const raw = storage.getItem(STORAGE_KEY);
		if (!raw) return null;
		const parsed = JSON.parse(raw);
		if (
			typeof parsed !== 'object' ||
			parsed === null ||
			typeof parsed.wasInCall !== 'boolean' ||
			typeof parsed.selectedDeviceId !== 'object' ||
			parsed.selectedDeviceId === null
		) {
			return null;
		}
		const { audioinput = null, videoinput = null } = parsed.selectedDeviceId;
		return {
			wasInCall: parsed.wasInCall,
			selectedDeviceId: {
				audioinput: typeof audioinput === 'string' ? audioinput : null,
				videoinput: typeof videoinput === 'string' ? videoinput : null
			}
		};
	} catch {
		// Malformed or inaccessible storage (private browsing, a quota error, hand-edited JSON)
		// is never fatal: this module just starts as if nothing were stored.
		return null;
	}
}

// A token's expiry only matters for the initial connection: LiveKit's client library refreshes
// its own token for a network-drop reconnect, so there is no pre-expiry renewal here (see
// https://docs.livekit.io/home/get-started/authentication/#access-tokens-and-grants). What this
// module does handle is a dropped connection: it rejoins (asking the server for a new token)
// with a delay that grows on repeated failures, so a server that accepts and immediately drops
// the connection cannot spin in a tight loop.
const BASE_RECONNECT_DELAY_MS = 1_000;
const MAX_RECONNECT_DELAY_MS = 16_000;
// A join only counts as "successful" for backoff purposes once the connection has stayed up
// this long. Resetting the backoff the instant `connect()` resolves would let a server that
// accepts and immediately drops the connection reset to the base delay every cycle, which is
// exactly the tight loop the backoff exists to prevent.
const STABLE_CONNECTION_MS = 5_000;

export interface MediaClientOptions {
	/** Returns the next join token. Backed by the game socket client's `requestMediaToken()`. */
	requestToken: () => Promise<MediaToken>;
	/** Creates the room for one join. Defaults to a real LiveKit room; tests supply a fake. */
	createRoom?: () => RoomLike;
	/** Lists local devices of one kind. Defaults to `listLocalDevices` (never asks for
	 * permission); tests supply a fake catalog. */
	listDevices?: (kind: DeviceKind) => Promise<MediaDeviceOption[]>;
	/** Subscribes to the browser's device-plugged-in/removed event; returns an unsubscribe
	 * function. Defaults to `navigator.mediaDevices`'s `devicechange` event; tests fire it by
	 * hand instead of simulating real hardware. */
	onDeviceChange?: (callback: () => void) => () => void;
	/** Where the chosen device ids and the "was in a call" flag survive a page reload. Defaults
	 * to `localStorage`; tests supply a fake backed by a plain object. Never holds a join
	 * token. */
	storage?: MediaStorage;
}

export interface MediaClient {
	readonly state: Readable<MediaClientState>;
	join(): Promise<void>;
	leave(): Promise<void>;
	mute(): void;
	unmute(): void;
	enableCamera(): Promise<void>;
	disableCamera(): void;
	listDevices(kind: DeviceKind): Promise<MediaDeviceOption[]>;
	selectDevice(kind: DeviceKind, deviceId: string): Promise<void>;
	listParticipants(): ParticipantInfo[];
	/** Returns whether a track was actually there to attach. */
	attachTrack(participantId: string, kind: TrackKind, element: HTMLMediaElement): boolean;
	detachTrack(participantId: string, kind: TrackKind, element: HTMLMediaElement): void;
	/** Resumes playback after the browser blocked it (`state.audioPlaybackBlocked`). Call this
	 * from a user gesture, such as a click handler on a "tap to enable sound" prompt. */
	startAudioPlayback(): Promise<void>;
}

function emptyDeviceLists(): DeviceLists {
	return { audioinput: [], videoinput: [] };
}

function noSelectedDevices(): SelectedDeviceIds {
	return { audioinput: null, videoinput: null };
}

function initialState(stored: StoredMedia | null): MediaClientState {
	return {
		status: 'idle',
		canPublish: false,
		micEnabled: false,
		cameraEnabled: false,
		participants: [],
		failure: null,
		devices: emptyDeviceLists(),
		selectedDeviceId: stored?.selectedDeviceId ?? noSelectedDevices(),
		audioPlaybackBlocked: false,
		reconnecting: false,
		reconnectAttempt: 0,
		wasInCall: stored?.wasInCall ?? false
	};
}

function defaultOnDeviceChange(callback: () => void): () => void {
	// No-op outside a real browser (SSR, or a test that constructs the client directly without
	// supplying this option) rather than throwing: device-change notification is best-effort,
	// the same spirit as `refreshDevices` swallowing a listing failure.
	if (typeof navigator === 'undefined' || !navigator.mediaDevices) return () => {};
	navigator.mediaDevices.addEventListener('devicechange', callback);
	return () => navigator.mediaDevices.removeEventListener('devicechange', callback);
}

function deviceLabel(kind: DeviceKind): string {
	return kind === 'audioinput' ? 'microphone' : 'camera';
}

function toFailure(error: unknown): MediaFailure {
	if (error instanceof RoomFailure && error.kind !== 'other') {
		return { kind: error.kind, message: error.message };
	}
	return { kind: 'no_device', message: error instanceof Error ? error.message : String(error) };
}

// The server ended this participant's membership in the call on purpose. Automatically
// rejoining would either immediately repeat the same disconnect (another tab or device fighting
// this one over the same identity) or just fail again (removed, room closed), so these report a
// failure and stop instead of going through scheduleReconnect like every other disconnect.
const TERMINAL_DISCONNECT_FAILURES: Partial<Record<DisconnectCause, MediaFailure>> = {
	duplicate_identity: {
		kind: 'joined_elsewhere',
		message: 'You joined the call from another tab or device.'
	},
	removed: { kind: 'removed', message: 'You were removed from the call.' },
	room_closed: { kind: 'room_closed', message: 'The call has ended.' }
};

export function createMediaClient(options: MediaClientOptions): MediaClient {
	const {
		requestToken,
		createRoom = () => wrapLiveKitRoom(),
		listDevices: fetchDeviceList = listLocalDevices,
		onDeviceChange = defaultOnDeviceChange,
		storage = defaultStorage()
	} = options;

	const stored = readStoredMedia(storage);
	let state = initialState(stored);
	let room: RoomLike | null = null;
	// The user's chosen device per kind, remembered across leave/join and reconnects (restored
	// from `storage` at construction, so it survives a page reload too). Applied to the room
	// right after that kind's track is first enabled, in connect().
	const selectedDeviceId: SelectedDeviceIds = { ...state.selectedDeviceId };
	// What the user wants on, independent of whatever is actually live right now: mic defaults
	// on (matching the existing "join turns the microphone on" behavior), camera defaults off
	// (matching "camera stays off until enableCamera() is called"). mute()/unmute()/
	// enableCamera()/disableCamera() update these; connect() reads them for *every* successful
	// join, first or rejoin alike -- which is exactly what keeps a rejoin's mic/camera state the
	// same as it was right before the drop, with no special-casing needed.
	let desiredMic = true;
	let desiredCamera = false;

	function persist() {
		try {
			storage.setItem(
				STORAGE_KEY,
				JSON.stringify({ selectedDeviceId, wasInCall: state.status === 'joined' || state.reconnecting })
			);
		} catch {
			// Storage can throw (quota, private browsing in some browsers); losing the ability
			// to resume across a reload is not worth breaking the call over.
		}
	}
	// Bumped every time something sets `selectedDeviceId[kind]` (an explicit `selectDevice`, or
	// `refreshDevices`'s own fallback). A `refreshDevices` call that started before such a change
	// checks this after its (asynchronous) device listing resolves, and skips touching the
	// selection if it no longer matches — otherwise a device list fetched before a fresh
	// `selectDevice` call could resolve after it and silently overwrite the user's new choice.
	const selectionVersion: Record<DeviceKind, number> = { audioinput: 0, videoinput: 0 };

	function setSelectedDevice(kind: DeviceKind, deviceId: string | null) {
		selectionVersion[kind]++;
		selectedDeviceId[kind] = deviceId;
	}
	let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
	let stabilityTimer: ReturnType<typeof setTimeout> | null = null;
	// Grows on every dropped-connection rejoin, reset to 0 once a join stays up for
	// STABLE_CONNECTION_MS.
	let reconnectAttempt = 0;
	// Bumped on every join/leave. A callback from an earlier join compares against this before
	// touching `state` or `room`, so a stale rejoin or disconnect handler can never clobber a
	// newer one.
	let generation = 0;
	const subscribers = new Set<(state: MediaClientState) => void>();

	function setState(patch: Partial<MediaClientState>) {
		state = { ...state, ...patch };
		for (const subscriber of subscribers) subscriber(state);
		persist();
	}

	// Re-lists one kind of device and, only when there is an explicit remembered selection,
	// reconciles it against the fresh list: if that device is gone, falls back to whatever is
	// first in the new list (or reports no_device if nothing of that kind is left), and moves
	// the live track there when one is active. With no explicit selection, `null` is left as it
	// is ("use the browser's own default") rather than naming a specific device: the first
	// device in a list is not necessarily the system default (Firefox lists no explicit default
	// entry at all), so writing it into `selectedDeviceId` would make the state claim a choice
	// nobody made and silently stop the no-device/fallback handling above from ever running for
	// a device that was never actually selected. Never throws — listing devices is best-effort
	// and must not break a call.
	async function refreshDevices(kind: DeviceKind) {
		const versionAtStart = selectionVersion[kind];
		let list: MediaDeviceOption[];
		try {
			list = await fetchDeviceList(kind);
		} catch {
			return;
		}

		if (selectionVersion[kind] !== versionAtStart) {
			// Something else (an explicit selectDevice, or another refreshDevices call) already
			// changed the selection while this listing was in flight. That change is newer and
			// more deliberate than whatever this call would conclude from a now-stale list, so
			// only update what is shown, never the selection itself.
			setState({ devices: { ...state.devices, [kind]: list } });
			return;
		}

		const hadSelection = selectedDeviceId[kind];
		if (hadSelection === null || list.some((device) => device.deviceId === hadSelection)) {
			setState({ devices: { ...state.devices, [kind]: list } });
			return;
		}

		// The explicitly selected device is gone: fall back to whatever is first in the new
		// list, or report no_device if nothing of that kind is left.
		const nextSelection = list[0]?.deviceId ?? null;
		setSelectedDevice(kind, nextSelection);
		setState({
			devices: { ...state.devices, [kind]: list },
			selectedDeviceId: { ...state.selectedDeviceId, [kind]: nextSelection }
		});

		if (nextSelection === null) {
			setState({ failure: { kind: 'no_device', message: `No ${deviceLabel(kind)} is available.` } });
			return;
		}
		if (room && state.canPublish) {
			try {
				await room.switchActiveDevice(kind, nextSelection);
			} catch (error) {
				setState({ failure: toFailure(error) });
			}
		}
	}

	onDeviceChange(() => {
		void refreshDevices('audioinput');
		void refreshDevices('videoinput');
	});
	void refreshDevices('audioinput');
	void refreshDevices('videoinput');

	function clearReconnectTimer() {
		if (reconnectTimer !== null) {
			clearTimeout(reconnectTimer);
			reconnectTimer = null;
		}
	}

	function clearStabilityTimer() {
		if (stabilityTimer !== null) {
			clearTimeout(stabilityTimer);
			stabilityTimer = null;
		}
	}

	function scheduleReconnect(myGeneration: number) {
		clearReconnectTimer();
		const delay = Math.min(BASE_RECONNECT_DELAY_MS * 2 ** reconnectAttempt, MAX_RECONNECT_DELAY_MS);
		reconnectAttempt++;
		setState({ reconnecting: true, reconnectAttempt });
		reconnectTimer = setTimeout(() => {
			reconnectTimer = null;
			if (myGeneration === generation) void rejoin(myGeneration);
		}, delay);
	}

	async function teardown() {
		clearReconnectTimer();
		clearStabilityTimer();
		const current = room;
		room = null;
		if (current) {
			// Remove our listeners before disconnecting, so a disconnect-triggered event firing
			// on the way out can never touch state for a room we've already moved on from.
			current.dispose();
			try {
				await current.disconnect();
			} catch {
				// Already gone (for example after a connection drop); nothing left to tear down.
			}
		}
	}

	async function rejoin(myGeneration: number) {
		await teardown();
		if (myGeneration !== generation) return; // a newer join/leave took over while we waited
		await connect(myGeneration, true);
	}

	/**
	 * `isRejoin` is the only difference between the user's first `join()` and an automatic
	 * rejoin after a drop: a first join fails at once on any error, same as always, while a
	 * rejoin keeps retrying with the existing backoff instead of stopping -- a token request
	 * that fails because the game socket happens to be down right now, or an SFU connect that
	 * fails for the same kind of transient reason, both get another attempt instead of leaving
	 * the call dead until the user notices and rejoins by hand.
	 */
	async function connect(myGeneration: number, isRejoin: boolean) {
		// wasInCall is a one-shot "offer a Rejoin button" flag read from storage at construction;
		// once any connect attempt (manual or automatic) actually starts, its job is done --
		// `status`/`reconnecting` are the live indicators from here on.
		setState({ status: 'connecting', failure: null, wasInCall: false });

		let token: MediaToken;
		try {
			token = await requestToken();
		} catch (error) {
			if (myGeneration !== generation) return;
			const failure: MediaFailure = { kind: 'token_refused', message: describeError(error) };
			setState({ status: 'idle', failure });
			if (isRejoin) scheduleReconnect(myGeneration);
			return;
		}
		if (myGeneration !== generation) return;

		const nextRoom = createRoom();
		try {
			await nextRoom.connect(token.sfuUrl, token.token);
		} catch (error) {
			if (myGeneration !== generation) return;
			setState({ status: 'idle', failure: toFailure(error) });
			if (isRejoin) scheduleReconnect(myGeneration);
			return;
		}
		if (myGeneration !== generation) {
			await nextRoom.disconnect().catch(() => {});
			return;
		}

		room = nextRoom;
		nextRoom.onDisconnected((cause) => {
			if (myGeneration !== generation || room !== nextRoom) return;
			room = null;
			// Same reasoning as teardown(): remove this room's listeners now, not just on an
			// explicit leave(). Otherwise every dropped-connection rejoin leaves one more set
			// of listeners on an old room behind (harmless under the generation check above,
			// but a real leak over a long session with several reconnects).
			nextRoom.dispose();

			const terminalFailure = TERMINAL_DISCONNECT_FAILURES[cause];
			if (terminalFailure) {
				setState({
					status: 'idle',
					canPublish: false,
					micEnabled: false,
					cameraEnabled: false,
					participants: [],
					failure: terminalFailure,
					reconnecting: false
				});
				return; // no scheduleReconnect: the server meant to end this participant's call
			}

			// micEnabled/cameraEnabled drop to false since nothing is live right now, but
			// desiredMic/desiredCamera (what the user actually wants) are untouched, so the
			// rejoin this triggers brings them back exactly as they were.
			setState({
				status: 'idle',
				micEnabled: false,
				cameraEnabled: false,
				failure: { kind: 'connection_lost', message: 'Disconnected from the call.' }
			});
			scheduleReconnect(myGeneration);
		});
		nextRoom.onParticipantsChanged(() => {
			if (myGeneration !== generation || room !== nextRoom) return;
			setState({ participants: nextRoom.participants() });
		});
		nextRoom.onAudioPlaybackStatusChanged((blocked) => {
			if (myGeneration !== generation || room !== nextRoom) return;
			setState({ audioPlaybackBlocked: blocked });
		});

		clearStabilityTimer();
		stabilityTimer = setTimeout(() => {
			stabilityTimer = null;
			if (myGeneration === generation) {
				reconnectAttempt = 0;
				setState({ reconnectAttempt: 0 });
			}
		}, STABLE_CONNECTION_MS);
		setState({
			status: 'joined',
			canPublish: token.canPublish,
			participants: nextRoom.participants(),
			audioPlaybackBlocked: nextRoom.isAudioPlaybackBlocked(),
			reconnecting: false
		});

		if (token.canPublish) {
			// The remembered device, if any, is captured from the start (instead of the system
			// default and then switched), so the wrong device never opens even briefly. Both
			// are driven by desiredMic/desiredCamera, not a hardcoded "mic on, camera off": that
			// is what makes a rejoin come back with the same mic/camera state it had before the
			// drop, while a true first join still gets the ordinary mic-on/camera-off defaults.
			if (desiredMic) {
				try {
					await nextRoom.setMicrophoneEnabled(true, selectedDeviceId.audioinput ?? undefined);
					if (myGeneration !== generation) return;
					setState({ micEnabled: true });
					void refreshDevices('audioinput');
				} catch (error) {
					if (myGeneration !== generation) return;
					setState({ failure: toFailure(error) });
				}
			}
			if (desiredCamera) {
				try {
					await nextRoom.setCameraEnabled(true, selectedDeviceId.videoinput ?? undefined);
					if (myGeneration !== generation) return;
					setState({ cameraEnabled: true });
					void refreshDevices('videoinput');
				} catch (error) {
					if (myGeneration !== generation) return;
					setState({ failure: toFailure(error) });
				}
			}
		}
	}

	return {
		state: readable(state, (set) => {
			const subscriber = (next: MediaClientState) => set(next);
			subscribers.add(subscriber);
			set(state);
			return () => subscribers.delete(subscriber);
		}),

		async join() {
			if (state.status === 'connecting' || state.status === 'joined') return;
			const myGeneration = ++generation;
			await connect(myGeneration, false);
		},

		async leave() {
			generation++; // invalidate any in-flight connect/rejoin/event handler
			// An explicit leave is the one place desiredMic/desiredCamera reset to their plain
			// defaults: the next join() is a deliberate new session, not a rejoin, and should
			// behave like one (mic on, camera off) rather than carry over whatever was on when
			// this call ended.
			desiredMic = true;
			desiredCamera = false;
			setState({ status: 'leaving' });
			await teardown();
			// Reset everything about the call, but not the device catalog or the user's chosen
			// device: those are standing preferences, not per-call state, and should still show
			// correctly while idle and still apply to the next join.
			setState({
				status: 'idle',
				canPublish: false,
				micEnabled: false,
				cameraEnabled: false,
				participants: [],
				failure: null,
				reconnecting: false,
				reconnectAttempt: 0,
				wasInCall: false
			});
		},

		mute() {
			desiredMic = false;
			if (!room || !state.canPublish) return;
			room
				.setMicrophoneEnabled(false)
				.then(() => setState({ micEnabled: false }))
				.catch((error) => setState({ failure: toFailure(error) }));
		},

		unmute() {
			desiredMic = true;
			if (!room || !state.canPublish) return;
			room
				.setMicrophoneEnabled(true)
				.then(() => setState({ micEnabled: true }))
				.catch((error) => setState({ failure: toFailure(error) }));
		},

		async enableCamera() {
			desiredCamera = true;
			if (!room || !state.canPublish) return;
			try {
				// Same reasoning as in connect(): capture the remembered device from the start,
				// never switch to it after the wrong one is already live.
				await room.setCameraEnabled(true, selectedDeviceId.videoinput ?? undefined);
				setState({ cameraEnabled: true });
				void refreshDevices('videoinput');
			} catch (error) {
				setState({ failure: toFailure(error) });
			}
		},

		disableCamera() {
			desiredCamera = false;
			if (!room) return;
			room
				.setCameraEnabled(false)
				.then(() => setState({ cameraEnabled: false }))
				.catch((error) => setState({ failure: toFailure(error) }));
		},

		listDevices(kind) {
			return fetchDeviceList(kind);
		},

		async selectDevice(kind, deviceId) {
			setSelectedDevice(kind, deviceId);
			setState({ selectedDeviceId: { ...state.selectedDeviceId, [kind]: deviceId } });
			if (!room || !state.canPublish) return; // remembered for the next enable; nothing live to switch yet
			try {
				await room.switchActiveDevice(kind, deviceId);
			} catch (error) {
				setState({ failure: toFailure(error) });
			}
		},

		listParticipants() {
			return state.participants;
		},

		attachTrack(participantId, kind, element) {
			return room?.attach(participantId, kind, element) ?? false;
		},

		detachTrack(participantId, kind, element) {
			room?.detach(participantId, kind, element);
		},

		async startAudioPlayback() {
			if (!room) return;
			try {
				await room.startAudioPlayback();
			} catch (error) {
				setState({ failure: toFailure(error) });
				return;
			}
			setState({ audioPlaybackBlocked: room.isAudioPlaybackBlocked() });
		}
	};
}

function describeError(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}
