import { describe, expect, it, vi } from 'vitest';

const getLocalDevices = vi.fn(async () => []);

// The real string values (livekit-client's RoomEvent is a plain string enum), so a test can
// assert on *which* event a call registered, not just that `room.on` was called at all.
const RoomEventValues = {
	Disconnected: 'disconnected',
	ParticipantConnected: 'participantConnected',
	ParticipantDisconnected: 'participantDisconnected',
	TrackMuted: 'trackMuted',
	TrackUnmuted: 'trackUnmuted',
	TrackPublished: 'trackPublished',
	TrackUnpublished: 'trackUnpublished',
	TrackSubscribed: 'trackSubscribed',
	TrackUnsubscribed: 'trackUnsubscribed',
	LocalTrackPublished: 'localTrackPublished',
	LocalTrackUnpublished: 'localTrackUnpublished',
	ActiveSpeakersChanged: 'activeSpeakersChanged',
	AudioPlaybackStatusChanged: 'audioPlaybackChanged'
} as const;

vi.mock('livekit-client', () => ({
	Room: { getLocalDevices },
	// Only what room.ts imports at module scope; this file never constructs a real Room.
	RoomEvent: RoomEventValues,
	Track: { Source: { Microphone: 'microphone', Camera: 'camera' } },
	// A copy of livekit-client's own enum values and `getFailure` (src/room/errors.ts).
	MediaDeviceFailure: {
		PermissionDenied: 'PermissionDenied',
		NotFound: 'NotFound',
		DeviceInUse: 'DeviceInUse',
		Other: 'Other',
		getFailure: (error: any) => {
			if (error && 'name' in error) {
				if (error.name === 'NotFoundError' || error.name === 'DevicesNotFoundError') return 'NotFound';
				if (error.name === 'NotAllowedError' || error.name === 'PermissionDeniedError') return 'PermissionDenied';
				if (error.name === 'NotReadableError' || error.name === 'TrackStartError') return 'DeviceInUse';
				return 'Other';
			}
		}
	}
}));

describe('listLocalDevices', () => {
	it('never asks for permission, only lists what the browser already exposes', async () => {
		const { listLocalDevices } = await import('./room');
		await listLocalDevices('audioinput');

		expect(getLocalDevices).toHaveBeenCalledWith('audioinput', false);
	});
});

describe('wrapLiveKitRoom', () => {
	it('onParticipantsChanged registers TrackPublished/TrackUnpublished, not just TrackSubscribed', async () => {
		const { wrapLiveKitRoom } = await import('./room');
		const registeredEvents: string[] = [];
		// A bare stub, not a mock of the whole Room class: onParticipantsChanged only calls
		// `.on`, so that is all this needs to implement.
		const fakeRoom = { on: (event: string) => registeredEvents.push(event) };

		wrapLiveKitRoom(fakeRoom as never).onParticipantsChanged(() => {});

		// Published/Unpublished (a track becoming known at all) is what makes "waiting for
		// video" distinguishable from "camera off"; Subscribed/Unsubscribed alone (already
		// registered before this test was added) only covers the media actually arriving.
		expect(registeredEvents).toContain(RoomEventValues.TrackPublished);
		expect(registeredEvents).toContain(RoomEventValues.TrackUnpublished);
		expect(registeredEvents).toContain(RoomEventValues.TrackSubscribed);
		expect(registeredEvents).toContain(RoomEventValues.TrackUnsubscribed);
	});
});

describe('device errors (#250)', () => {
	/** A wrapped room whose camera, microphone and device switch all reject with `error`. */
	async function failingRoom(error: unknown) {
		const { wrapLiveKitRoom } = await import('./room');
		const reject = async () => {
			throw error;
		};
		const fakeRoom = {
			on: () => {},
			localParticipant: { setCameraEnabled: reject, setMicrophoneEnabled: reject },
			switchActiveDevice: reject
		};
		return wrapLiveKitRoom(fakeRoom as never);
	}

	function domError(name: string, message: string) {
		const error = new Error(message);
		error.name = name;
		return error;
	}

	it('permission_denied keeps the browser error name and text', async () => {
		const room = await failingRoom(domError('NotAllowedError', 'Permission denied'));
		await expect(room.setCameraEnabled(true)).rejects.toMatchObject({
			kind: 'permission_denied',
			message: 'NotAllowedError: Permission denied'
		});
	});

	it('no_device tells a busy device from a missing one', async () => {
		const busy = await failingRoom(domError('NotReadableError', 'Could not start video source'));
		await expect(busy.setCameraEnabled(true)).rejects.toMatchObject({
			kind: 'no_device',
			message: 'NotReadableError: Could not start video source'
		});
		const missing = await failingRoom(domError('NotFoundError', 'Requested device not found'));
		await expect(missing.setMicrophoneEnabled(true)).rejects.toMatchObject({
			kind: 'no_device',
			message: 'NotFoundError: Requested device not found'
		});
	});

	it('switching devices keeps the real text too', async () => {
		const room = await failingRoom(domError('NotReadableError', 'Device in use'));
		await expect(room.switchActiveDevice('videoinput', 'cam-2')).rejects.toMatchObject({
			kind: 'no_device',
			message: 'NotReadableError: Device in use'
		});
	});

	it('does not repeat a name the message already starts with, or the generic "Error"', async () => {
		const named = await failingRoom(domError('NotAllowedError', 'NotAllowedError: blocked'));
		await expect(named.setCameraEnabled(true)).rejects.toMatchObject({ message: 'NotAllowedError: blocked' });
		const plain = await failingRoom(new Error('something broke'));
		await expect(plain.setCameraEnabled(true)).rejects.toMatchObject({ kind: 'other', message: 'something broke' });
	});

	it('reads the name and message from a plain object too, not only an Error', async () => {
		const room = await failingRoom({ name: 'PermissionDeniedError', message: 'blocked by policy' });
		await expect(room.setCameraEnabled(true)).rejects.toMatchObject({
			kind: 'permission_denied',
			message: 'PermissionDeniedError: blocked by policy'
		});
	});

	it('shows the name alone when there is no message, and nothing for an empty error', async () => {
		const room = await failingRoom(domError('NotAllowedError', ''));
		await expect(room.setCameraEnabled(true)).rejects.toMatchObject({
			kind: 'permission_denied',
			message: 'NotAllowedError'
		});
		const empty = await failingRoom(Object.assign(new Error(''), { name: '' }));
		await expect(empty.setCameraEnabled(true)).rejects.toMatchObject({ kind: 'other', message: '' });
	});
});
