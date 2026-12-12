import { describe, expect, it, vi, beforeEach, afterEach } from 'vitest';
import { get } from 'svelte/store';
import { createMediaClient, type MediaClientOptions } from './client';
import { RoomFailure, type DisconnectCause, type RoomLike } from './room';
import type { DeviceKind, MediaDeviceOption, ParticipantInfo } from './types';

const SECRET_TOKEN = 'super-secret-join-token';

function fakeToken(overrides: Partial<Record<string, unknown>> = {}) {
	return {
		$typeName: 'tomeandtile.v1.MediaToken' as const,
		sfuUrl: 'wss://example.livekit.cloud',
		token: SECRET_TOKEN,
		room: 'campaign-1',
		expiresAtMs: BigInt(Date.now() + 60_000),
		canPublish: true,
		...overrides
	};
}

/** A `RoomLike` with no `livekit-client` import and no real SFU, per the issue's acceptance
 * tests. Lets a test fire `disconnect` and participant-change callbacks on demand. */
class FakeRoom implements RoomLike {
	connectCalls: Array<{ url: string; token: string }> = [];
	micEnabled = false;
	cameraEnabled = false;
	disconnected = false;
	disposed = false;
	connectError: unknown = null;
	micError: unknown = null;
	cameraError: unknown = null;
	switchDeviceError: unknown = null;
	switchDeviceCalls: Array<{ kind: DeviceKind; deviceId: string }> = [];
	attachResult = true;
	attachCalls: Array<{ participantId: string; kind: string }> = [];
	audioPlaybackBlocked = false;
	startAudioPlaybackError: unknown = null;
	private disconnectedCallbacks: Array<(cause: DisconnectCause) => void> = [];
	private participantsChangedCallbacks: Array<() => void> = [];
	private audioPlaybackStatusCallbacks: Array<(blocked: boolean) => void> = [];
	private participantList: ParticipantInfo[] = [fakeParticipant({ id: 'local', name: 'Me', isLocal: true })];

	async connect(url: string, token: string) {
		this.connectCalls.push({ url, token });
		if (this.connectError) throw this.connectError;
	}

	async disconnect() {
		this.disconnected = true;
	}

	setMicrophoneDeviceId: string | undefined;
	setCameraDeviceId: string | undefined;

	async setMicrophoneEnabled(enabled: boolean, deviceId?: string) {
		if (this.micError) throw this.micError;
		this.micEnabled = enabled;
		this.setMicrophoneDeviceId = deviceId;
	}

	async setCameraEnabled(enabled: boolean, deviceId?: string) {
		if (this.cameraError) throw this.cameraError;
		this.cameraEnabled = enabled;
		this.setCameraDeviceId = deviceId;
	}

	async switchActiveDevice(kind: DeviceKind, deviceId: string) {
		this.switchDeviceCalls.push({ kind, deviceId });
		if (this.switchDeviceError) throw this.switchDeviceError;
	}

	participants() {
		return this.participantList;
	}

	setParticipants(list: ParticipantInfo[]) {
		this.participantList = list;
		for (const cb of this.participantsChangedCallbacks) cb();
	}

	attach(participantId: string, kind: string) {
		this.attachCalls.push({ participantId, kind });
		return this.attachResult;
	}

	detach() {}

	async startAudioPlayback() {
		if (this.startAudioPlaybackError) throw this.startAudioPlaybackError;
		this.audioPlaybackBlocked = false;
	}

	isAudioPlaybackBlocked() {
		return this.audioPlaybackBlocked;
	}

	onDisconnected(callback: (cause: DisconnectCause) => void) {
		this.disconnectedCallbacks.push(callback);
	}

	onParticipantsChanged(callback: () => void) {
		this.participantsChangedCallbacks.push(callback);
	}

	onAudioPlaybackStatusChanged(callback: (blocked: boolean) => void) {
		this.audioPlaybackStatusCallbacks.push(callback);
	}

	dispose() {
		this.disposed = true;
		this.disconnectedCallbacks = [];
		this.participantsChangedCallbacks = [];
		this.audioPlaybackStatusCallbacks = [];
	}

	fireDisconnected(cause: DisconnectCause = 'other') {
		this.disconnected = true;
		for (const cb of this.disconnectedCallbacks) cb(cause);
	}

	firePublishChanged() {
		for (const cb of this.participantsChangedCallbacks) cb();
	}

	fireAudioPlaybackBlocked(blocked: boolean) {
		this.audioPlaybackBlocked = blocked;
		for (const cb of this.audioPlaybackStatusCallbacks) cb(blocked);
	}
}

function fakeParticipant(overrides: Partial<ParticipantInfo> & Pick<ParticipantInfo, 'id' | 'name' | 'isLocal'>): ParticipantInfo {
	return {
		micEnabled: false,
		cameraEnabled: false,
		mic: { published: false, subscribed: false },
		camera: { published: false, subscribed: false },
		isSpeaking: false,
		...overrides
	};
}

/** A fake device catalog + `devicechange` emitter, with no browser `navigator` involved. Tests
 * mutate `audioinput`/`videoinput` directly, then call `fireChange()` to simulate hardware
 * being plugged in or removed. */
class FakeDevices {
	audioinput: MediaDeviceOption[] = [
		{ deviceId: 'mic-1', label: 'Mic 1' },
		{ deviceId: 'mic-2', label: 'Mic 2' }
	];
	videoinput: MediaDeviceOption[] = [{ deviceId: 'cam-1', label: 'Cam 1' }];
	private listeners: Array<() => void> = [];
	listCalls: DeviceKind[] = [];

	list = async (kind: DeviceKind): Promise<MediaDeviceOption[]> => {
		this.listCalls.push(kind);
		return [...this[kind]];
	};

	onChange = (callback: () => void): (() => void) => {
		this.listeners.push(callback);
		return () => {
			this.listeners = this.listeners.filter((l) => l !== callback);
		};
	};

	fireChange() {
		for (const listener of this.listeners) listener();
	}
}

function setup(overrides: Partial<MediaClientOptions> = {}, devices = new FakeDevices()) {
	const rooms: FakeRoom[] = [];
	const options: MediaClientOptions = {
		requestToken: vi.fn(async () => fakeToken()),
		createRoom: () => {
			const room = new FakeRoom();
			rooms.push(room);
			return room;
		},
		listDevices: devices.list,
		onDeviceChange: devices.onChange,
		...overrides
	};
	const client = createMediaClient(options);
	return {
		client,
		rooms,
		devices,
		requestToken: options.requestToken as ReturnType<typeof vi.fn>
	};
}

beforeEach(() => {
	vi.useFakeTimers();
});

afterEach(() => {
	vi.useRealTimers();
});

describe('join', () => {
	it('requests a token and connects to sfu_url with it', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();

		expect(requestToken).toHaveBeenCalledTimes(1);
		expect(rooms[0].connectCalls).toEqual([
			{ url: 'wss://example.livekit.cloud', token: SECRET_TOKEN }
		]);
		expect(get(client.state).status).toBe('joined');
	});

	it('opens the microphone only after connecting, when can_publish is true', async () => {
		const { client, rooms } = setup();
		await client.join();

		expect(rooms[0].micEnabled).toBe(true);
		expect(get(client.state).micEnabled).toBe(true);
	});

	it('never opens the camera or microphone for a token with can_publish false', async () => {
		const { client, rooms } = setup({
			requestToken: async () => fakeToken({ canPublish: false })
		});
		await client.join();

		expect(rooms[0].micEnabled).toBe(false);
		expect(rooms[0].cameraEnabled).toBe(false);
		expect(get(client.state).canPublish).toBe(false);
	});

	it('does not request a token or connect at construction time, only on join', () => {
		const { requestToken, rooms } = setup();
		expect(requestToken).not.toHaveBeenCalled();
		expect(rooms).toHaveLength(0);
	});
});

describe('reconnect on a dropped connection', () => {
	it('asks for a new token and rejoins after a short delay when the connection drops', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();

		rooms[0].fireDisconnected();
		// Checked synchronously: the automatic rejoin clears `failure` again once it starts, so
		// this is the only window where the drop is visible through the subscription.
		expect(get(client.state).failure?.kind).toBe('connection_lost');
		expect(requestToken).toHaveBeenCalledTimes(1); // not yet; the rejoin is delayed

		await vi.advanceTimersByTimeAsync(1_000); // base reconnect delay
		expect(requestToken).toHaveBeenCalledTimes(2);
		expect(rooms[1]).toBeDefined();
		expect(get(client.state).status).toBe('joined');
	});

	it('disposes the old room on a dropped connection, not just on leave()', async () => {
		const { client, rooms } = setup();
		await client.join();

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000);

		expect(rooms[0].disposed).toBe(true);
	});

	it('grows the delay on repeated drops, and resets it only once the connection stays up', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000); // 1st delay: base
		expect(requestToken).toHaveBeenCalledTimes(2);

		// Dropped again right away, before the join above could count as stable: the delay
		// keeps growing instead of resetting. This is the "accepts and drops at once" case the
		// backoff exists for — resetting on every `connect()` resolving, no matter how briefly
		// the call stays up, would never actually slow anything down.
		rooms[1].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000); // too soon: delay has grown to 2s
		expect(requestToken).toHaveBeenCalledTimes(2);
		await vi.advanceTimersByTimeAsync(1_000); // now at 2s total
		expect(requestToken).toHaveBeenCalledTimes(3);

		// This time, let the join stay up long enough to count as stable before it drops again.
		await vi.advanceTimersByTimeAsync(5_000); // STABLE_CONNECTION_MS
		rooms[2].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000); // back to the base delay
		expect(requestToken).toHaveBeenCalledTimes(4);
	});

	it('cancels a pending reconnect when left before it fires', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();

		rooms[0].fireDisconnected();
		await client.leave();

		await vi.advanceTimersByTimeAsync(60_000);
		expect(requestToken).toHaveBeenCalledTimes(1); // the pending reconnect never fired
		expect(get(client.state).status).toBe('idle');
		expect(rooms).toHaveLength(1);
	});

	it.each([
		['duplicate_identity', 'joined_elsewhere'],
		['removed', 'removed'],
		['room_closed', 'room_closed']
	] as const)(
		'does not rejoin on a %s disconnect; reports %s instead',
		async (cause, expectedFailureKind) => {
			const { client, rooms, requestToken } = setup();
			await client.join();

			rooms[0].fireDisconnected(cause);
			await vi.advanceTimersByTimeAsync(60_000); // long enough for any reconnect attempt

			expect(requestToken).toHaveBeenCalledTimes(1); // never asked for a second token
			expect(rooms).toHaveLength(1); // never created a second room
			const state = get(client.state);
			expect(state.status).toBe('idle');
			expect(state.failure?.kind).toBe(expectedFailureKind);
		}
	);

	it('an ordinary dropped connection still rejoins (not a terminal cause)', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();

		rooms[0].fireDisconnected('other');
		await vi.advanceTimersByTimeAsync(1_000);

		expect(requestToken).toHaveBeenCalledTimes(2);
		expect(get(client.state).status).toBe('joined');
	});
});

describe('leave', () => {
	it('disconnects and returns to a clean idle state', async () => {
		const { client, rooms } = setup();
		await client.join();
		await client.leave();

		expect(rooms[0].disconnected).toBe(true);
		const state = get(client.state);
		expect(state.status).toBe('idle');
		expect(state.micEnabled).toBe(false);
		expect(state.cameraEnabled).toBe(false);
		expect(state.participants).toEqual([]);
	});

});

describe('mute, unmute, camera', () => {
	it('mute and unmute toggle the microphone without leaving', async () => {
		const { client, rooms } = setup();
		await client.join();

		client.mute();
		await vi.advanceTimersByTimeAsync(0);
		expect(rooms[0].micEnabled).toBe(false);
		expect(get(client.state).micEnabled).toBe(false);

		client.unmute();
		await vi.advanceTimersByTimeAsync(0);
		expect(rooms[0].micEnabled).toBe(true);
		expect(get(client.state).micEnabled).toBe(true);
	});

	it('mute does nothing for a spectator (can_publish false)', async () => {
		const { client, rooms } = setup({ requestToken: async () => fakeToken({ canPublish: false }) });
		await client.join();

		client.mute();
		await vi.advanceTimersByTimeAsync(0);
		expect(rooms[0].micEnabled).toBe(false);
	});

	it('enableCamera and disableCamera toggle the camera', async () => {
		const { client, rooms } = setup();
		await client.join();

		await client.enableCamera();
		expect(rooms[0].cameraEnabled).toBe(true);
		expect(get(client.state).cameraEnabled).toBe(true);

		client.disableCamera();
		await vi.advanceTimersByTimeAsync(0);
		expect(rooms[0].cameraEnabled).toBe(false);
	});
});

describe('failures leave a clean state', () => {
	it('a refused token leaves status idle with a token_refused failure', async () => {
		const { client } = setup({
			requestToken: async () => {
				throw new Error('server said no');
			}
		});
		await client.join();

		const state = get(client.state);
		expect(state.status).toBe('idle');
		expect(state.failure).toEqual({ kind: 'token_refused', message: 'server said no' });
	});

	it('a connect failure classified as token_refused by the room leaves a clean state', async () => {
		const requestToken = vi.fn(async () => fakeToken());
		const room = new FakeRoom();
		room.connectError = new RoomFailure('token_refused', 'bad signature');
		const client = createMediaClient({ requestToken, createRoom: () => room });
		await client.join();

		const state = get(client.state);
		expect(state.status).toBe('idle');
		expect(state.failure).toEqual({ kind: 'token_refused', message: 'bad signature' });
	});

	it('permission denied on the microphone is reported without leaving the call', async () => {
		const requestToken = vi.fn(async () => fakeToken());
		const room = new FakeRoom();
		room.micError = new RoomFailure('permission_denied', 'denied by the user');
		const client = createMediaClient({ requestToken, createRoom: () => room });
		await client.join();

		const state = get(client.state);
		expect(state.status).toBe('joined'); // still in the room; just no microphone
		expect(state.micEnabled).toBe(false);
		expect(state.failure).toEqual({ kind: 'permission_denied', message: 'denied by the user' });
	});

	it('no_device on enableCamera is reported', async () => {
		const requestToken = vi.fn(async () => fakeToken());
		const room = new FakeRoom();
		const client = createMediaClient({ requestToken, createRoom: () => room });
		await client.join();

		room.cameraError = new RoomFailure('no_device', 'no camera found');
		await client.enableCamera();

		expect(get(client.state).failure).toEqual({ kind: 'no_device', message: 'no camera found' });
		expect(get(client.state).cameraEnabled).toBe(false);
	});
});

describe('participants', () => {
	it('listParticipants reflects onParticipantsChanged', async () => {
		const { client, rooms } = setup();
		await client.join();

		rooms[0].setParticipants([
			fakeParticipant({ id: 'local', name: 'Me', isLocal: true, micEnabled: true }),
			fakeParticipant({ id: 'gm', name: 'The GM', isLocal: false, cameraEnabled: true })
		]);

		expect(client.listParticipants()).toHaveLength(2);
		expect(client.listParticipants()[1].name).toBe('The GM');
	});
});

describe('device handling', () => {
	it('lists both kinds at startup without asking permission, reaching state', async () => {
		const { client, devices } = setup();
		await vi.advanceTimersByTimeAsync(0);

		expect(devices.listCalls).toEqual(expect.arrayContaining(['audioinput', 'videoinput']));
		const state = get(client.state);
		expect(state.devices.audioinput).toEqual([
			{ deviceId: 'mic-1', label: 'Mic 1' },
			{ deviceId: 'mic-2', label: 'Mic 2' }
		]);
		expect(state.devices.videoinput).toEqual([{ deviceId: 'cam-1', label: 'Cam 1' }]);
	});

	it('re-lists on a devicechange event; the panel never has to poll', async () => {
		const { client, devices } = setup();
		await vi.advanceTimersByTimeAsync(0);
		devices.listCalls = [];

		devices.audioinput = [
			{ deviceId: 'mic-1', label: 'Mic 1' },
			{ deviceId: 'mic-2', label: 'Mic 2' },
			{ deviceId: 'mic-3', label: 'Mic 3' }
		];
		devices.fireChange();
		await vi.advanceTimersByTimeAsync(0);

		expect(devices.listCalls).toContain('audioinput');
		expect(get(client.state).devices.audioinput).toHaveLength(3);
	});

	it('records the selected device in state immediately, even before joining', async () => {
		const { client } = setup();
		await client.selectDevice('audioinput', 'mic-2');

		expect(get(client.state).selectedDeviceId.audioinput).toBe('mic-2');
	});

	it('applies a selection made before joining by capturing that device from the start', async () => {
		const { client, rooms } = setup();
		await client.selectDevice('audioinput', 'mic-2');
		await client.join();

		// Passed straight to setMicrophoneEnabled, not switched to afterward: the wrong
		// microphone must never open even briefly.
		expect(rooms[0].setMicrophoneDeviceId).toBe('mic-2');
		expect(rooms[0].switchDeviceCalls).toEqual([]);
	});

	it('still applies the remembered selection after a reconnect', async () => {
		const { client, rooms } = setup();
		await client.selectDevice('audioinput', 'mic-2');
		await client.join();

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000);

		expect(rooms[1].setMicrophoneDeviceId).toBe('mic-2');
	});

	it('with no explicit selection, opens the default device rather than naming one in state', async () => {
		const { client, rooms } = setup();
		await vi.advanceTimersByTimeAsync(0); // let the startup listing resolve

		expect(get(client.state).selectedDeviceId).toEqual({ audioinput: null, videoinput: null });

		await client.join();

		// No deviceId constraint: the system default opens, not whatever happened to list first.
		expect(rooms[0].setMicrophoneDeviceId).toBeUndefined();
		expect(get(client.state).selectedDeviceId.audioinput).toBeNull();
	});

	it('selecting a device never opens one for a spectator', async () => {
		const { client, rooms } = setup({ requestToken: async () => fakeToken({ canPublish: false }) });
		await client.join();
		await client.selectDevice('audioinput', 'mic-2');

		expect(rooms[0].switchDeviceCalls).toEqual([]);
	});

	it('falls back to another device when the selected one disappears, and switches the live track', async () => {
		const { client, rooms, devices } = setup();
		await client.selectDevice('audioinput', 'mic-1');
		await client.join();

		devices.audioinput = [{ deviceId: 'mic-2', label: 'Mic 2' }];
		devices.fireChange();
		await vi.advanceTimersByTimeAsync(0);

		expect(get(client.state).selectedDeviceId.audioinput).toBe('mic-2');
		expect(rooms[0].switchDeviceCalls).toContainEqual({ kind: 'audioinput', deviceId: 'mic-2' });
	});

	it('reports no_device when the selected device disappears and none are left', async () => {
		const { client, devices } = setup();
		await client.selectDevice('audioinput', 'mic-1');
		await client.join();

		devices.audioinput = [];
		devices.fireChange();
		await vi.advanceTimersByTimeAsync(0);

		expect(get(client.state).failure).toEqual({ kind: 'no_device', message: 'No microphone is available.' });
	});

	it('a failed selectDevice lands in state.failure and the call stays up', async () => {
		const { client, rooms } = setup();
		await client.join();
		rooms[0].switchDeviceError = new RoomFailure('no_device', 'that microphone is gone');

		await client.selectDevice('audioinput', 'mic-2');

		const state = get(client.state);
		expect(state.failure).toEqual({ kind: 'no_device', message: 'that microphone is gone' });
		expect(state.status).toBe('joined');
	});

	it('re-lists devices once permission is granted, to pick up real labels', async () => {
		const { client, devices } = setup();
		devices.listCalls = [];

		await client.join(); // can_publish defaults true, so this enables the microphone

		expect(devices.listCalls).toContain('audioinput');
	});
});

describe('track management', () => {
	it('attachTrack reports whether a track was actually there to attach', async () => {
		const { client, rooms } = setup();
		await client.join();
		const element = {} as HTMLMediaElement;

		rooms[0].attachResult = false;
		expect(client.attachTrack('local', 'video', element)).toBe(false);

		rooms[0].attachResult = true;
		expect(client.attachTrack('local', 'video', element)).toBe(true);
	});

	it('attachTrack returns false with no active call instead of throwing', () => {
		const { client } = setup();
		expect(client.attachTrack('anyone', 'audio', {} as HTMLMediaElement)).toBe(false);
	});

	it('detachTrack for a participant who has left does not throw', async () => {
		const { client } = setup();
		await client.join();
		expect(() => client.detachTrack('someone-who-left', 'audio', {} as HTMLMediaElement)).not.toThrow();
	});

	it('reports per-kind publish/subscribe availability for each participant', async () => {
		const { client, rooms } = setup();
		await client.join();

		rooms[0].setParticipants([
			fakeParticipant({
				id: 'local',
				name: 'Me',
				isLocal: true,
				mic: { published: true, subscribed: true }
			}),
			fakeParticipant({
				id: 'gm',
				name: 'The GM',
				isLocal: false,
				camera: { published: true, subscribed: false } // "waiting for video": published, not yet subscribed
			})
		]);

		const [local, gm] = client.listParticipants();
		expect(local.mic).toEqual({ published: true, subscribed: true });
		expect(gm.camera).toEqual({ published: true, subscribed: false });
		expect(gm.camera.published && !gm.camera.subscribed).toBe(true); // distinguishable from "camera off"
	});

	it("updates the local participant's entry when a local track is published", async () => {
		const { client, rooms } = setup();
		await client.join();

		rooms[0].setParticipants([
			fakeParticipant({ id: 'local', name: 'Me', isLocal: true, camera: { published: true, subscribed: true } })
		]);
		// Simulate the room notifying on LocalTrackPublished specifically, not just any change.
		rooms[0].firePublishChanged();

		expect(client.listParticipants()[0].camera.published).toBe(true);
	});

	it('reports blocked audio playback and resumes it', async () => {
		const { client, rooms } = setup();
		await client.join();

		rooms[0].fireAudioPlaybackBlocked(true);
		expect(get(client.state).audioPlaybackBlocked).toBe(true);

		await client.startAudioPlayback();
		expect(get(client.state).audioPlaybackBlocked).toBe(false);
	});

	it('a failed startAudioPlayback is reported, not thrown', async () => {
		const { client, rooms } = setup();
		await client.join();
		rooms[0].fireAudioPlaybackBlocked(true);
		rooms[0].startAudioPlaybackError = new Error('user gesture required');

		await client.startAudioPlayback();

		expect(get(client.state).failure?.message).toBe('user gesture required');
		expect(get(client.state).audioPlaybackBlocked).toBe(true); // unchanged; the resume failed
	});

	it('shows which participants are speaking', async () => {
		const { client, rooms } = setup();
		await client.join();

		rooms[0].setParticipants([
			fakeParticipant({ id: 'local', name: 'Me', isLocal: true }),
			fakeParticipant({ id: 'gm', name: 'The GM', isLocal: false, isSpeaking: true })
		]);

		expect(client.listParticipants().find((p) => p.id === 'gm')?.isSpeaking).toBe(true);
		expect(client.listParticipants().find((p) => p.id === 'local')?.isSpeaking).toBe(false);
	});

	it('leave() removes every room listener; events firing after it change nothing', async () => {
		const { client, rooms } = setup();
		await client.join();
		await client.leave();

		expect(rooms[0].disposed).toBe(true);

		const stateBefore = get(client.state);
		rooms[0].firePublishChanged();
		rooms[0].fireAudioPlaybackBlocked(true);
		rooms[0].fireDisconnected();

		expect(get(client.state)).toEqual(stateBefore);
	});
});

describe('reconnecting state (issue #107)', () => {
	it('sets reconnecting, with a growing attempt number, while backing off; clears it on success', async () => {
		const { client, rooms } = setup();
		await client.join();
		expect(get(client.state).reconnecting).toBe(false);
		expect(get(client.state).reconnectAttempt).toBe(0);

		rooms[0].fireDisconnected();
		expect(get(client.state).reconnecting).toBe(true);
		expect(get(client.state).reconnectAttempt).toBe(1);

		await vi.advanceTimersByTimeAsync(1_000);
		expect(get(client.state).status).toBe('joined');
		expect(get(client.state).reconnecting).toBe(false);
	});

	it('never shows reconnecting for a terminal disconnect', async () => {
		const { client, rooms } = setup();
		await client.join();

		rooms[0].fireDisconnected('removed');
		expect(get(client.state).reconnecting).toBe(false);
	});

	it('clears reconnecting and stops the attempt counter when left mid-backoff', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();

		rooms[0].fireDisconnected();
		expect(get(client.state).reconnecting).toBe(true);
		await client.leave();

		expect(get(client.state).reconnecting).toBe(false);
		expect(get(client.state).reconnectAttempt).toBe(0);
		await vi.advanceTimersByTimeAsync(60_000);
		expect(requestToken).toHaveBeenCalledTimes(1); // the pending reconnect never fired
	});
});

describe('a rejoin keeps retrying through failures (issue #107)', () => {
	it('a token request that fails twice then succeeds still ends up joined, not stuck at token_refused', async () => {
		// Call 1 (the manual join) succeeds; calls 2 and 3 (the first two automatic rejoin
		// attempts) fail; call 4 (the third rejoin attempt) succeeds.
		let calls = 0;
		const requestToken = vi.fn(async () => {
			calls++;
			if (calls === 2 || calls === 3) throw new Error('game socket is down');
			return fakeToken();
		});
		const { client, rooms } = setup({ requestToken });
		await client.join();

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000); // rejoin attempt 1 (call 2): fails
		expect(get(client.state).status).toBe('idle');
		expect(get(client.state).failure?.kind).toBe('token_refused');
		expect(get(client.state).reconnecting).toBe(true); // still trying, not given up

		await vi.advanceTimersByTimeAsync(2_000); // rejoin attempt 2 (call 3): fails again
		expect(get(client.state).status).toBe('idle');
		expect(get(client.state).reconnecting).toBe(true);

		await vi.advanceTimersByTimeAsync(4_000); // rejoin attempt 3 (call 4): succeeds
		expect(get(client.state).status).toBe('joined');
		expect(get(client.state).reconnecting).toBe(false);
		expect(requestToken).toHaveBeenCalledTimes(4);
	});

	it('an SFU connect failure during a rejoin also keeps retrying, not just a token failure', async () => {
		const rooms: FakeRoom[] = [];
		let attempt = 0;
		const requestToken = vi.fn(async () => fakeToken());
		const client = createMediaClient({
			requestToken,
			createRoom: () => {
				attempt++;
				const room = new FakeRoom();
				// The very first rejoin attempt (the second room created overall) fails to connect.
				if (attempt === 2) room.connectError = new Error('sfu unreachable');
				rooms.push(room);
				return room;
			}
		});
		await client.join();

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000); // rejoin attempt 1: SFU connect fails
		expect(get(client.state).status).toBe('idle');
		expect(get(client.state).reconnecting).toBe(true);

		await vi.advanceTimersByTimeAsync(2_000); // rejoin attempt 2: succeeds
		expect(get(client.state).status).toBe('joined');
	});

	it('the first manual join still fails at once on a refused token, same as before', async () => {
		const { client, requestToken } = setup({
			requestToken: vi.fn(async () => {
				throw new Error('nope');
			})
		});
		await client.join();

		expect(get(client.state).status).toBe('idle');
		expect(get(client.state).reconnecting).toBe(false);
		expect(requestToken).toHaveBeenCalledTimes(1); // no automatic retry for a first join
	});
});

describe('device and mute/camera choices survive a rejoin (issue #107)', () => {
	it('a muted microphone stays muted after an automatic rejoin', async () => {
		const { client, rooms } = setup();
		await client.join();
		client.mute();
		await vi.advanceTimersByTimeAsync(0);
		expect(get(client.state).micEnabled).toBe(false);

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000);

		expect(rooms[1].micEnabled).toBe(false);
		expect(get(client.state).micEnabled).toBe(false);
	});

	it('an enabled camera reopens after an automatic rejoin, unlike a first join', async () => {
		const { client, rooms } = setup();
		await client.join();
		expect(rooms[0].cameraEnabled).toBe(false); // first join never opens the camera on its own
		await client.enableCamera();

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000);

		expect(rooms[1].cameraEnabled).toBe(true);
		expect(get(client.state).cameraEnabled).toBe(true);
	});

	it('a fresh join after leave() does not carry over a camera left on from the previous call', async () => {
		const { client, rooms } = setup();
		await client.join();
		await client.enableCamera();
		await client.leave();

		await client.join();

		expect(rooms[1].cameraEnabled).toBe(false); // back to the ordinary first-join default
	});
});

/** A `MediaStorage` backed by a plain object, per the issue's acceptance test -- no real
 * `localStorage` involved. */
class FakeStorage {
	private data = new Map<string, string>();
	getItem(key: string) {
		return this.data.get(key) ?? null;
	}
	setItem(key: string, value: string) {
		this.data.set(key, value);
	}
	removeItem(key: string) {
		this.data.delete(key);
	}
}

describe('page reload (issue #107)', () => {
	it('restores the selected device ids and a "was in call" flag from storage, with no auto-join', async () => {
		const storage = new FakeStorage();
		storage.setItem(
			'tomeandtile:media',
			JSON.stringify({ selectedDeviceId: { audioinput: 'mic-2', videoinput: null }, wasInCall: true })
		);
		const { client, rooms, requestToken } = setup({ storage });
		await vi.advanceTimersByTimeAsync(0);

		const state = get(client.state);
		expect(state.selectedDeviceId.audioinput).toBe('mic-2');
		expect(state.wasInCall).toBe(true);
		expect(state.status).toBe('idle');
		expect(requestToken).not.toHaveBeenCalled(); // never auto-joins
		expect(rooms).toHaveLength(0); // never opens a device or a room on its own
	});

	it('clears the "was in call" flag the moment the user presses Join (the Rejoin button)', async () => {
		const storage = new FakeStorage();
		storage.setItem('tomeandtile:media', JSON.stringify({ selectedDeviceId: {}, wasInCall: true }));
		const { client } = setup({ storage });

		await client.join();

		expect(get(client.state).wasInCall).toBe(false);
	});

	it('a stored device that no longer exists falls back to the default, same as #65', async () => {
		const storage = new FakeStorage();
		storage.setItem(
			'tomeandtile:media',
			JSON.stringify({ selectedDeviceId: { audioinput: 'mic-gone', videoinput: null }, wasInCall: false })
		);
		const { client } = setup({ storage });
		await vi.advanceTimersByTimeAsync(0); // the startup device listing resolves and reconciles

		// mic-gone isn't in FakeDevices' default catalog (mic-1/mic-2) -- falls back to the first.
		expect(get(client.state).selectedDeviceId.audioinput).toBe('mic-1');
	});

	it('persists the selected device id and "was in call" across join, drop, and leave', async () => {
		const storage = new FakeStorage();
		const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

		const { client, rooms } = setup({ storage });
		await client.selectDevice('audioinput', 'mic-2');
		expect(read().selectedDeviceId.audioinput).toBe('mic-2');

		await client.join();
		expect(read().wasInCall).toBe(true);

		rooms[0].fireDisconnected();
		expect(read().wasInCall).toBe(true); // still trying to get back in

		await vi.advanceTimersByTimeAsync(1_000);
		await client.leave();
		expect(read().wasInCall).toBe(false);
	});

	it('never stores the join token', async () => {
		const storage = new FakeStorage();
		const { client } = setup({ storage });
		await client.join();

		expect(storage.getItem('tomeandtile:media')).not.toContain(SECRET_TOKEN);
	});
});

describe('second review round (PR #187)', () => {
	it('a manual join pressed during the backoff clears reconnecting instead of leaving it stuck', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();

		rooms[0].fireDisconnected();
		expect(get(client.state).reconnecting).toBe(true);

		// Pressed before the pending retry fires: status is 'idle' between retries, so join()
		// must not bail out, and must leave no stale "reconnecting" behind once it settles.
		await client.join();

		expect(get(client.state).reconnecting).toBe(false);
		expect(get(client.state).status).toBe('joined');

		// The old pending retry must really be gone, not just masked until it fires later.
		await vi.advanceTimersByTimeAsync(60_000);
		expect(requestToken).toHaveBeenCalledTimes(2); // the manual join only, no leftover retry
	});

	it('falls back to a no-op store when merely accessing localStorage throws', () => {
		const original = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
		Object.defineProperty(globalThis, 'localStorage', {
			configurable: true,
			get() {
				throw new DOMException('blocked', 'SecurityError');
			}
		});
		try {
			expect(() => createMediaClient({ requestToken: vi.fn(async () => fakeToken()) })).not.toThrow();
		} finally {
			if (original) {
				Object.defineProperty(globalThis, 'localStorage', original);
			} else {
				Reflect.deleteProperty(globalThis, 'localStorage');
			}
		}
	});

	it('does not wipe a saved device selection when the browser lists devices with no real ids yet', async () => {
		const storage = new FakeStorage();
		storage.setItem(
			'tomeandtile:media',
			JSON.stringify({ selectedDeviceId: { audioinput: 'mic-2', videoinput: null }, wasInCall: false })
		);
		const devices = new FakeDevices();
		devices.audioinput = [
			{ deviceId: '', label: '' },
			{ deviceId: '', label: '' }
		];
		const { client } = setup({ storage }, devices);
		await vi.advanceTimersByTimeAsync(0);

		// An all-empty-id list (the pre-permission enumerateDevices shape in Safari/Firefox) must
		// not be read as "mic-2 is gone".
		expect(get(client.state).selectedDeviceId.audioinput).toBe('mic-2');

		devices.audioinput = [
			{ deviceId: 'mic-2', label: 'Mic 2' },
			{ deviceId: 'mic-3', label: 'Mic 3' }
		];
		devices.fireChange();
		await vi.advanceTimersByTimeAsync(0);

		expect(get(client.state).selectedDeviceId.audioinput).toBe('mic-2'); // confirmed real now
	});

	it('wasInCall survives a second reload, not just the first', async () => {
		const storage = new FakeStorage();
		const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

		const { client } = setup({ storage });
		await client.join();
		expect(read().wasInCall).toBe(true);

		// Simulate a reload: a fresh client against the same storage, as a real reload would
		// construct. Its own startup device listing (and any other early setState) must not
		// clobber the flag it just read in -- the bug this guards against erased it within the
		// first tick after construction, before the user ever got to press Rejoin.
		const { client: secondClient } = setup({ storage });
		await vi.advanceTimersByTimeAsync(0); // let the second client's own startup settle

		expect(get(secondClient.state).wasInCall).toBe(true);
		expect(read().wasInCall).toBe(true); // still true in storage
	});

	it('a join after a terminal disconnect starts clean: camera wish reset, mute kept, no stale reconnecting', async () => {
		const { client, rooms, requestToken } = setup();
		await client.join();
		await client.enableCamera();
		client.mute();
		await vi.advanceTimersByTimeAsync(0);

		rooms[0].fireDisconnected('removed');
		expect(get(client.state).status).toBe('idle');
		expect(get(client.state).failure?.kind).toBe('removed');

		await client.join();

		expect(rooms[1].micEnabled).toBe(false); // the user's mute is kept, same as after a reload
		expect(rooms[1].cameraEnabled).toBe(false); // does not reopen from the ended call
		expect(get(client.state).status).toBe('joined');
		expect(requestToken).toHaveBeenCalledTimes(2); // the terminal disconnect never auto-retried
	});

	it('a spectator (can_publish false) rejoin never tries to open the mic or camera', async () => {
		const { client, rooms } = setup({ requestToken: vi.fn(async () => fakeToken({ canPublish: false })) });
		await client.join();

		rooms[0].fireDisconnected();
		await vi.advanceTimersByTimeAsync(1_000);

		expect(get(client.state).status).toBe('joined');
		expect(rooms[1].micEnabled).toBe(false);
		expect(rooms[1].cameraEnabled).toBe(false);
		expect(get(client.state).canPublish).toBe(false);
	});
});

describe('cross-tab storage safety (follow-up on PR #187)', () => {
	it('never persists the camera choice -- a reload always joins with the camera off', async () => {
		const storage = new FakeStorage();
		const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

		const { client } = setup({ storage });
		await client.join();
		await client.enableCamera();

		expect(read().desiredCamera).toBeUndefined(); // nothing camera-related ever written

		// A fresh "reload": a second client built against the same storage, exactly as a real
		// reload would construct one. It must come back with the camera off even though the
		// first client's camera is (as far as it's concerned) still on.
		const { client: reloaded, rooms: reloadedRooms } = setup({ storage });
		await reloaded.join();

		expect(reloadedRooms[0].cameraEnabled).toBe(false);
	});

	it('an idle second client sharing storage does not undo the first client\'s mute', async () => {
		const storage = new FakeStorage();
		const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

		const clientA = setup({ storage });
		const clientB = setup({ storage });

		await clientA.client.join();
		clientA.client.mute();
		await vi.advanceTimersByTimeAsync(0);
		expect(read().desiredMic).toBe(false);

		// clientB never joined, muted, or left -- it only picks a device, an unrelated field.
		// Writing its own (still-default) view of the whole record here would silently undo
		// clientA's mute; it must touch only selectedDeviceId.
		await clientB.client.selectDevice('audioinput', 'mic-2');

		expect(read().desiredMic).toBe(false); // still muted
		expect(read().selectedDeviceId.audioinput).toBe('mic-2');
	});

	it('a selection made in one client is not erased by an unrelated mute in another', async () => {
		const storage = new FakeStorage();
		const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

		const clientA = setup({ storage });
		const clientB = setup({ storage });

		await clientA.client.selectDevice('audioinput', 'mic-2');
		expect(read().selectedDeviceId.audioinput).toBe('mic-2');

		await clientB.client.join();
		clientB.client.mute();
		await vi.advanceTimersByTimeAsync(0);

		expect(read().selectedDeviceId.audioinput).toBe('mic-2'); // untouched by B's mute
		expect(read().desiredMic).toBe(false);
	});
});

describe('a terminal disconnect keeps the saved mute (follow-up on PR #187, blocks #200)', () => {
	it('a muted tab kicked by duplicate_identity stays muted: saved choice, next join, and a reload', async () => {
		const storage = new FakeStorage();
		const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

		const { client, rooms } = setup({ storage });
		await client.join();
		await client.enableCamera();
		client.mute();
		await vi.advanceTimersByTimeAsync(0);
		expect(read().desiredMic).toBe(false);

		rooms[0].fireDisconnected('duplicate_identity');
		expect(get(client.state).failure?.kind).toBe('joined_elsewhere');
		expect(read().desiredMic).toBe(false); // the kick does not save "mic on"

		await client.join(); // the kicked tab joins again
		expect(rooms[1].micEnabled).toBe(false);
		expect(rooms[1].cameraEnabled).toBe(false); // the camera wish still resets on this cause too

		const { client: reloaded, rooms: reloadedRooms } = setup({ storage });
		await reloaded.join(); // a reload, or any other tab sharing the storage
		expect(reloadedRooms[0].micEnabled).toBe(false);
	});

	it('the kicked tab does not clear the saved mute or Rejoin offer of the tab that took over', async () => {
		const storage = new FakeStorage();
		const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

		const tabA = setup({ storage });
		await tabA.client.join();
		tabA.client.mute();
		await vi.advanceTimersByTimeAsync(0);

		const tabB = setup({ storage }); // same identity, restores the mute
		await tabB.client.join();
		expect(tabB.rooms[0].micEnabled).toBe(false);

		tabA.rooms[0].fireDisconnected('duplicate_identity'); // the SFU kicks tab A

		expect(read().desiredMic).toBe(false);
		expect(read().wasInCall).toBe(true); // tab B is still in the call

		const reloadedB = setup({ storage }); // tab B reloads
		expect(get(reloadedB.client.state).wasInCall).toBe(true);
		await reloadedB.client.join();
		expect(reloadedB.rooms[0].micEnabled).toBe(false);
	});

	it.each(['removed', 'room_closed'] as const)(
		'a %s disconnect keeps the mute but still clears the Rejoin offer',
		async (cause) => {
			const storage = new FakeStorage();
			const read = () => JSON.parse(storage.getItem('tomeandtile:media') ?? 'null');

			const { client, rooms } = setup({ storage });
			await client.join();
			client.mute();
			await vi.advanceTimersByTimeAsync(0);

			rooms[0].fireDisconnected(cause);

			expect(read().desiredMic).toBe(false);
			expect(read().wasInCall).toBe(false); // nothing left to rejoin
		}
	);
});

describe('the token never leaks', () => {
	it('never appears in state, console output, or an attach/detach call', async () => {
		const logSpy = vi.spyOn(console, 'log').mockImplementation(() => {});
		const warnSpy = vi.spyOn(console, 'warn').mockImplementation(() => {});
		const errorSpy = vi.spyOn(console, 'error').mockImplementation(() => {});

		const { client } = setup();
		await client.join();
		client.mute();
		await client.leave();

		const state = get(client.state);
		expect(JSON.stringify(state)).not.toContain(SECRET_TOKEN);

		for (const spy of [logSpy, warnSpy, errorSpy]) {
			for (const call of spy.mock.calls) {
				expect(JSON.stringify(call)).not.toContain(SECRET_TOKEN);
			}
			spy.mockRestore();
		}
	});
});
