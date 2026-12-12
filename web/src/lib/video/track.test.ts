import { describe, expect, it } from 'vitest';
import type { ParticipantInfo } from '../../../media/index';
import { audioTrackParams, isBackCamera, mirrorSelfView, track, videoTrackParams, type TrackParams } from './track';

function fakeMedia() {
	const calls: string[] = [];
	return {
		calls,
		media: {
			attachTrack: (id: string, kind: string) => {
				calls.push(`attach ${id} ${kind}`);
				return true;
			},
			detachTrack: (id: string, kind: string) => void calls.push(`detach ${id} ${kind}`)
		} as TrackParams['media']
	};
}
const element = {} as HTMLMediaElement;

describe('track action', () => {
	it('attaches on mount and detaches when the element goes away', () => {
		const { media, calls } = fakeMedia();
		const action = track(element, { media, participantId: 'p1', kind: 'video' });
		expect(calls).toEqual(['attach p1 video']);
		action.destroy();
		expect(calls).toEqual(['attach p1 video', 'detach p1 video']);
	});

	it('moves the element when the participant changes', () => {
		const { media, calls } = fakeMedia();
		const action = track(element, { media, participantId: 'p1', kind: 'audio' });
		action.update({ media, participantId: 'p2', kind: 'audio' });
		expect(calls).toEqual(['attach p1 audio', 'detach p1 audio', 'attach p2 audio']);
		action.destroy();
		expect(calls.at(-1)).toBe('detach p2 audio');
	});

	it('re-attaches when the version changes, for example a camera switched on', () => {
		const { media, calls } = fakeMedia();
		const action = track(element, { media, participantId: 'p1', kind: 'video', version: false });
		action.update({ media, participantId: 'p1', kind: 'video', version: true });
		expect(calls).toEqual(['attach p1 video', 'detach p1 video', 'attach p1 video']);
	});

	it('does nothing when nothing changed', () => {
		const { media, calls } = fakeMedia();
		const action = track(element, { media, participantId: 'p1', kind: 'video', version: 1 });
		action.update({ media, participantId: 'p1', kind: 'video', version: 1 });
		expect(calls).toEqual(['attach p1 video']);
	});

	it('attaches a track that was not there at mount once the participant info is refreshed', () => {
		// At mount a remote track often does not exist yet, so the first attach finds nothing;
		// when the track arrives its version changes and the action must try again. (Here the
		// version is a stand-in object; the tiles pass a text made from the track state.)
		const found = new Set<string>();
		const calls: string[] = [];
		const media = {
			attachTrack: (id: string, kind: string) => {
				const wasFound = found.has(id);
				calls.push(`${id} ${kind} ${wasFound ? 'found' : 'nothing'}`);
				return wasFound;
			},
			detachTrack: () => {}
		} as TrackParams['media'];
		const first = { id: 'p1', cameraEnabled: false };
		const action = track(element, { media, participantId: 'p1', kind: 'video', version: first });
		found.add('p1');
		// The same object again: nothing to do.
		action.update({ media, participantId: 'p1', kind: 'video', version: first });
		expect(calls).toEqual(['p1 video nothing']);
		// A new participant object with the same content (a refresh): attach again, now found.
		action.update({ media, participantId: 'p1', kind: 'video', version: { ...first } });
		expect(calls).toEqual(['p1 video nothing', 'p1 video found']);
	});
});

// What the tiles really pass to the action (the same functions the components call), so these
// fail if a tile stops re-attaching when it should.
describe('what a tile re-attaches on', () => {
	const person = (over: Partial<ParticipantInfo> = {}): ParticipantInfo => ({
		id: 'p1',
		name: 'Gale',
		isLocal: false,
		micEnabled: true,
		cameraEnabled: false,
		mic: { published: true, subscribed: true },
		camera: { published: false, subscribed: false },
		isSpeaking: false,
		...over
	});
	const call = { micEnabled: true, cameraEnabled: false };

	it('leaves video alone when someone else gets a new participant object with the same tracks', () => {
		const { media, calls } = fakeMedia();
		const p = person();
		const action = track(element, videoTrackParams(media, p, call));
		action.update(videoTrackParams(media, { ...p }, call));
		expect(calls).toEqual(['attach p1 video']);
	});

	it('leaves video and audio alone when someone starts or stops speaking', () => {
		const { media, calls } = fakeMedia();
		const quiet = person();
		const talking = person({ isSpeaking: true });
		const video = track(element, videoTrackParams(media, quiet, call));
		video.update(videoTrackParams(media, talking, call));
		video.update(videoTrackParams(media, quiet, call));
		const audio = track(element, audioTrackParams(media, quiet));
		audio.update(audioTrackParams(media, talking));
		audio.update(audioTrackParams(media, quiet));
		expect(calls).toEqual(['attach p1 video', 'attach p1 audio']);
	});

	it('re-attaches video when their camera track is published or arrives', () => {
		const { media, calls } = fakeMedia();
		const off = person();
		const published = person({ cameraEnabled: true, camera: { published: true, subscribed: false } });
		const arrived = person({ cameraEnabled: true, camera: { published: true, subscribed: true } });
		const action = track(element, videoTrackParams(media, off, call));
		action.update(videoTrackParams(media, published, call));
		action.update(videoTrackParams(media, arrived, call));
		expect(calls).toEqual([
			'attach p1 video',
			'detach p1 video',
			'attach p1 video',
			'detach p1 video',
			'attach p1 video'
		]);
	});

	it('leaves video alone when nothing about the participant or the call changed', () => {
		const { media, calls } = fakeMedia();
		const p = person();
		const action = track(element, videoTrackParams(media, p, call));
		action.update(videoTrackParams(media, p, call));
		expect(calls).toEqual(['attach p1 video']);
	});

	it('attaches your own video when your camera is turned on, though your participant object is the same', () => {
		// The media module does not rebuild the list when your own track is published, so
		// the participant object stays the same; the call state is what changes.
		const { media, calls } = fakeMedia();
		const me = person({ isLocal: true });
		const action = track(element, videoTrackParams(media, me, { micEnabled: true, cameraEnabled: false }));
		action.update(videoTrackParams(media, me, { micEnabled: true, cameraEnabled: true }));
		expect(calls).toEqual(['attach p1 video', 'detach p1 video', 'attach p1 video']);
	});

	it('re-attaches audio when their mic track arrives', () => {
		const { media, calls } = fakeMedia();
		const waiting = person({ mic: { published: true, subscribed: false } });
		const action = track(element, audioTrackParams(media, waiting));
		action.update(audioTrackParams(media, { ...waiting }));
		action.update(audioTrackParams(media, person()));
		expect(calls).toEqual(['attach p1 audio', 'detach p1 audio', 'attach p1 audio']);
	});
});

describe('self-view mirror', () => {
	const streamOf = (...settings: MediaTrackSettings[]) =>
		({ getVideoTracks: () => settings.map((s) => ({ getSettings: () => s })) }) as unknown as MediaStream;
	const el = (srcObject: unknown) => ({ srcObject }) as Pick<HTMLMediaElement, 'srcObject'>;

	it('treats a front camera, an unknown camera and no stream as not the back camera', () => {
		expect(isBackCamera(el(streamOf({ facingMode: 'user' })))).toBe(false);
		expect(isBackCamera(el(streamOf({})))).toBe(false);
		expect(isBackCamera(el(streamOf()))).toBe(false);
		expect(isBackCamera(el(null))).toBe(false);
		expect(isBackCamera(el({}))).toBe(false);
	});

	it('spots a back camera by facingMode "environment"', () => {
		expect(isBackCamera(el(streamOf({ facingMode: 'environment' })))).toBe(true);
	});

	it('mirrors your own front or unknown camera', () => {
		expect(mirrorSelfView(true, el(streamOf({ facingMode: 'user' })))).toBe(true);
		expect(mirrorSelfView(true, el(streamOf({})))).toBe(true);
		expect(mirrorSelfView(true, el(null))).toBe(true);
	});

	it('does not mirror your own back camera', () => {
		expect(mirrorSelfView(true, el(streamOf({ facingMode: 'environment' })))).toBe(false);
	});

	it("never mirrors anyone else's tile, whatever the camera", () => {
		expect(mirrorSelfView(false, el(streamOf({ facingMode: 'user' })))).toBe(false);
		expect(mirrorSelfView(false, el(streamOf({})))).toBe(false);
		expect(mirrorSelfView(false, el(null))).toBe(false);
	});

	it('tells the tile after each attach, with whether a track was there', () => {
		const seen: boolean[] = [];
		const media = { attachTrack: () => true, detachTrack: () => {} } as TrackParams['media'];
		const action = track(element, { media, participantId: 'p1', kind: 'video', version: 1, onAttach: (_e, ok) => seen.push(ok) });
		action.update({ media, participantId: 'p1', kind: 'video', version: 2, onAttach: (_e, ok) => seen.push(ok) });
		action.update({ media, participantId: 'p1', kind: 'video', version: 2 });
		expect(seen).toEqual([true, true]);
	});
});
