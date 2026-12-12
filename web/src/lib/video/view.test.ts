import { describe, expect, it } from 'vitest';
import type { MediaFailureKind, MediaStatus, ParticipantInfo } from '../../../media/index';
import {
	audioParticipants,
	callView,
	cameraButtonLabel,
	controlsView,
	deviceLabel,
	FAILURE_DETAIL_MAX,
	failureDetail,
	failureText,
	joinDisabled,
	joinLabel,
	micButtonLabel,
	reconnectCounter,
	JOIN_NOW_AFTER_TRIES,
	JOIN_NOW_TEXT,
	REJOIN_TEXT,
	RECONNECTING_TEXT,
	STOP_TRYING_NOTE,
	shownParticipant,
	showFailure,
	showAudioPrompt,
	statusText,
	tileView
} from './view';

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

describe('failureText', () => {
	const kinds: MediaFailureKind[] = ['permission_denied', 'no_device', 'token_refused', 'connection_lost'];

	it('has its own plain words for each failure', () => {
		const seen = new Set(kinds.map(failureText));
		expect(seen.size).toBe(4);
		for (const kind of kinds) expect(failureText(kind)).not.toContain(kind);
	});

	it('covers a server with video off or silent under token_refused', () => {
		expect(failureText('token_refused')).toMatch(/not be set up|did not answer/);
	});

	it('never shows the module message and has a fallback for a new kind', () => {
		expect(failureText('something_new')).toBe('Something went wrong with the call. Try again.');
	});
});

describe('join button', () => {
	const cases: [MediaStatus, string, boolean][] = [
		['idle', 'Join call', false],
		['connecting', 'Joining…', true],
		['joined', 'Leave call', false],
		['leaving', 'Leaving…', true]
	];
	it.each(cases)('%s says %s (disabled: %s)', (status, label, disabled) => {
		expect(joinLabel(status)).toBe(label);
		expect(joinDisabled(status)).toBe(disabled);
	});

	it('announces only the states that change', () => {
		expect(statusText('idle')).toBe('');
		expect(statusText('connecting')).toMatch(/Joining/);
		expect(statusText('joined')).toMatch(/in the call/);
		expect(statusText('leaving')).toMatch(/Leaving/);
	});
});

describe('controlsView', () => {
	it('is off with a reason before joining', () => {
		const v = controlsView({ status: 'idle', canPublish: true });
		expect(v.enabled).toBe(false);
		expect(v.reason).toMatch(/Join the call/);
	});

	it('is off while joining or leaving', () => {
		expect(controlsView({ status: 'connecting', canPublish: true }).enabled).toBe(false);
		expect(controlsView({ status: 'leaving', canPublish: true }).enabled).toBe(false);
	});

	it('is on for someone who can publish', () => {
		expect(controlsView({ status: 'joined', canPublish: true })).toEqual({ enabled: true, reason: '' });
	});

	it('is off with an explanation for a spectator', () => {
		const v = controlsView({ status: 'joined', canPublish: false });
		expect(v.enabled).toBe(false);
		expect(v.reason).toMatch(/Spectators/);
	});

	it('labels the buttons by what pressing does', () => {
		expect(micButtonLabel(true)).toBe('Turn microphone off');
		expect(micButtonLabel(false)).toBe('Turn microphone on');
		expect(cameraButtonLabel(true)).toBe('Turn camera off');
		expect(cameraButtonLabel(false)).toBe('Turn camera on');
	});
});

describe('tileView', () => {
	it('shows the name and the mic and camera state', () => {
		const v = tileView(person());
		expect(v.name).toBe('Gale');
		expect(v.micText).toBe('Microphone on');
		expect(v.cameraText).toBe('Camera off');
		expect(v.summary).toBe('Gale. Microphone on. Camera off.');
	});

	it('tells a camera that is off from one whose video has not arrived', () => {
		const off = tileView(person({ cameraEnabled: false }));
		expect(off.camera).toBe('off');
		expect(off.cameraText).toBe('Camera off');
		const waiting = tileView(
			person({ cameraEnabled: true, camera: { published: true, subscribed: false } })
		);
		expect(waiting.camera).toBe('waiting');
		expect(waiting.cameraText).toBe('Waiting for video');
		const on = tileView(person({ cameraEnabled: true, camera: { published: true, subscribed: true } }));
		expect(on.camera).toBe('on');
		expect(on.cameraText).toBe('Camera on');
	});

	it('says waiting for audio only for someone else whose microphone has not arrived', () => {
		const notYet = { mic: { published: true, subscribed: false } };
		expect(tileView(person(notYet)).micText).toBe('Waiting for audio');
		expect(tileView(person({ ...notYet, micEnabled: false })).micText).toBe('Microphone off');
		expect(tileView(person({ ...notYet, isLocal: true })).micText).toBe('Microphone on');
	});

	it('never says waiting for your own camera, which has no network step', () => {
		const mine = person({ isLocal: true, cameraEnabled: true, camera: { published: false, subscribed: false } });
		expect(tileView(mine).camera).toBe('on');
	});

	it('says who is speaking in words', () => {
		const v = tileView(person({ isSpeaking: true }));
		expect(v.speaking).toBe(true);
		expect(v.summary).toBe('Gale. Microphone on. Camera off. Speaking.');
		expect(tileView(person()).speaking).toBe(false);
	});

	it('marks the local tile', () => {
		expect(tileView(person({ isLocal: true })).name).toBe('Gale (you)');
	});

	it('says Unknown for a missing name, never a guess', () => {
		expect(tileView(person({ name: '   ' })).name).toBe('Unknown');
		expect(tileView(person({ name: '', isLocal: true })).name).toBe('Unknown (you)');
	});

	it('keeps markup as plain text', () => {
		const v = tileView(person({ name: '<img src=x onerror=alert(1)>' }));
		expect(v.name).toBe('<img src=x onerror=alert(1)>');
	});
});

describe('shownParticipant', () => {
	const call = { micEnabled: true, cameraEnabled: true };

	it('shows yourself as the call reports it, not as the last participant list said', () => {
		const stale = person({ isLocal: true, micEnabled: false, cameraEnabled: false });
		const shown = shownParticipant(stale, call);
		expect(shown.micEnabled).toBe(true);
		expect(shown.cameraEnabled).toBe(true);
		expect(tileView(shown).summary).toBe('Gale (you). Microphone on. Camera on.');
	});

	it('shows other people exactly as reported', () => {
		const other = person({ micEnabled: false, cameraEnabled: false });
		expect(shownParticipant(other, call)).toBe(other);
	});

	it('does not change the participant it was given', () => {
		const stale = person({ isLocal: true, micEnabled: false });
		shownParticipant(stale, call);
		expect(stale.micEnabled).toBe(false);
	});
});

describe('audioParticipants', () => {
	it('leaves out the local participant so your own voice is never played back', () => {
		const list = [person({ id: 'a', isLocal: true }), person({ id: 'b' }), person({ id: 'c' })];
		expect(audioParticipants(list).map((p) => p.id)).toEqual(['b', 'c']);
	});
});

describe('deviceLabel', () => {
	it('uses the browser label, or a numbered stand-in when labels are hidden', () => {
		expect(deviceLabel('USB Mic', 0, 'audioinput')).toBe('USB Mic');
		expect(deviceLabel('', 1, 'audioinput')).toBe('Microphone 2');
		expect(deviceLabel('  ', 0, 'videoinput')).toBe('Camera 1');
	});
});

describe('the "enable sound" prompt', () => {
	const statuses: MediaStatus[] = ['idle', 'connecting', 'joined', 'leaving'];

	it('shows only while joined and the browser is blocking sound', () => {
		for (const status of statuses) {
			expect(showAudioPrompt({ status, audioPlaybackBlocked: true }), status).toBe(status === 'joined');
		}
	});

	it('does not show when sound is not blocked', () => {
		for (const status of statuses) expect(showAudioPrompt({ status, audioPlaybackBlocked: false }), status).toBe(false);
	});

	it('goes away after a call ends even though the module keeps the flag set', () => {
		expect(showAudioPrompt({ status: 'joined', audioPlaybackBlocked: true })).toBe(true);
		expect(showAudioPrompt({ status: 'idle', audioPlaybackBlocked: true })).toBe(false);
	});
});

describe('callView (#186)', () => {
	const slice = (over: Partial<Parameters<typeof callView>[0]> = {}) => ({
		status: 'idle' as const,
		reconnecting: false,
		reconnectAttempt: 0,
		wasInCall: false,
		...over
	});

	it('is the plain status when nothing special is going on', () => {
		for (const status of ['idle', 'connecting', 'joined', 'leaving'] as const) {
			const v = callView(slice({ status }));
			expect(v.statusLine).toBe(statusText(status));
			expect(v.joinLabel).toBe(joinLabel(status));
			expect(v.joinDisabled).toBe(joinDisabled(status));
			expect(v.showStopTrying).toBe(false);
			expect(v.stopNote).toBe('');
		}
	});

	it('does not offer Join now in the first tries, so a press cannot end the retries early', () => {
		for (let attempt = 1; attempt < JOIN_NOW_AFTER_TRIES; attempt++) {
			const v = callView(slice({ reconnecting: true, reconnectAttempt: attempt }));
			expect(v.statusLine).toBe(RECONNECTING_TEXT);
			expect(v.joinLabel).not.toBe('Join now');
			expect(v.joinDisabled).toBe(true);
			expect(v.showStopTrying).toBe(true);
		}
	});

	it('offers Join now after a few tries, and says it tries only once', () => {
		const v = callView(slice({ reconnecting: true, reconnectAttempt: JOIN_NOW_AFTER_TRIES }));
		expect(v.statusLine).toBe(RECONNECTING_TEXT + JOIN_NOW_TEXT);
		expect(v.statusLine).toMatch(/tries once/);
		expect(v.joinLabel).toBe('Join now');
		expect(v.joinDisabled).toBe(false);
		expect(v.showStopTrying).toBe(true);
	});

	it('disables the button while a retry is in flight, however many tries there were', () => {
		for (const attempt of [1, 5]) {
			const v = callView(slice({ reconnecting: true, status: 'connecting', reconnectAttempt: attempt }));
			expect(v.joinLabel).toBe('Joining…');
			expect(v.joinDisabled).toBe(true);
			expect(v.showStopTrying).toBe(true);
		}
	});

	it('says what Stop trying does to the microphone', () => {
		const v = callView(slice({ reconnecting: true, reconnectAttempt: 1 }));
		expect(v.stopNote).toBe(STOP_TRYING_NOTE);
		expect(v.stopNote).toMatch(/microphone starts on/);
	});

	it('does not say it is trying while the call is being left', () => {
		const v = callView(slice({ reconnecting: true, status: 'leaving', reconnectAttempt: 2 }));
		expect(v.statusLine).toBe(statusText('leaving'));
		expect(v.statusLine).not.toMatch(/trying/i);
		expect(v.joinLabel).toBe('Leaving…');
		expect(v.joinDisabled).toBe(true);
		expect(v.showStopTrying).toBe(false);
	});

	it('keeps the announcement free of the counter, so it is not read out at every try', () => {
		const a = callView(slice({ reconnecting: true, reconnectAttempt: 3 })).statusLine;
		const b = callView(slice({ reconnecting: true, reconnectAttempt: 4 })).statusLine;
		expect(a).toBe(b);
		expect(a).not.toMatch(/\d/);
	});

	it('offers a one-tap rejoin after a reload, without claiming the call was certainly open', () => {
		const v = callView(slice({ wasInCall: true }));
		expect(v.joinLabel).toBe('Rejoin call');
		expect(v.joinDisabled).toBe(false);
		expect(v.statusLine).toBe(REJOIN_TEXT);
		expect(REJOIN_TEXT).toMatch(/^You may have been in a call/);
	});

	it('says the camera stays off and the microphone follows the last choice', () => {
		expect(REJOIN_TEXT).toMatch(/camera stays off/);
		expect(REJOIN_TEXT).toMatch(/microphone follows your last choice/);
		expect(REJOIN_TEXT).not.toMatch(/until you rejoin/);
	});

	it('does not offer the rejoin once a join is under way or the call is joined', () => {
		expect(callView(slice({ wasInCall: true, status: 'connecting' })).joinLabel).toBe('Joining…');
		expect(callView(slice({ wasInCall: true, status: 'joined' })).joinLabel).toBe('Leave call');
	});

	it('prefers the reconnecting view when both flags are set', () => {
		const v = callView(slice({ wasInCall: true, reconnecting: true, reconnectAttempt: 1 }));
		expect(v.statusLine).toBe(RECONNECTING_TEXT);
		expect(v.joinLabel).not.toBe('Rejoin call');
	});
});

describe('reconnectCounter and showFailure (#186)', () => {
	it('counts from the second try, only while reconnecting', () => {
		expect(reconnectCounter({ reconnecting: true, reconnectAttempt: 1 })).toBe('');
		expect(reconnectCounter({ reconnecting: true, reconnectAttempt: 3 })).toBe('try 3');
		expect(reconnectCounter({ reconnecting: false, reconnectAttempt: 3 })).toBe('');
	});

	it('hides a lost connection or refused token while retrying, but not other failures', () => {
		const fail = (kind: string) => ({ kind, message: 'x' }) as never;
		expect(showFailure({ failure: null, reconnecting: false })).toBe(false);
		expect(showFailure({ failure: fail('connection_lost'), reconnecting: false })).toBe(true);
		expect(showFailure({ failure: fail('connection_lost'), reconnecting: true })).toBe(false);
		expect(showFailure({ failure: fail('token_refused'), reconnecting: true })).toBe(false);
		expect(showFailure({ failure: fail('removed'), reconnecting: true })).toBe(true);
		expect(showFailure({ failure: fail('permission_denied'), reconnecting: true })).toBe(true);
	});
});

describe('failureDetail (#230)', () => {
	it('gives the module message, so a real-device failure can be told apart', () => {
		expect(failureDetail({ kind: 'permission_denied', message: 'NotAllowedError: Permission denied' })).toBe(
			'NotAllowedError: Permission denied'
		);
		expect(failureDetail({ kind: 'no_device', message: 'NotReadableError: Device in use' })).toBe(
			'NotReadableError: Device in use'
		);
		expect(failureDetail({ kind: 'token_refused', message: 'could not establish signal connection' })).toBe(
			'could not establish signal connection'
		);
	});

	it('says nothing when there is no failure, no message, or only spaces', () => {
		expect(failureDetail(null)).toBe('');
		expect(failureDetail(undefined)).toBe('');
		expect(failureDetail({ kind: 'no_device', message: '' })).toBe('');
		expect(failureDetail({ kind: 'no_device', message: '  \n ' })).toBe('');
	});

	it('says nothing when the message only repeats the plain-language line', () => {
		expect(failureDetail({ kind: 'removed', message: failureText('removed') })).toBe('');
	});

	it('puts a long or multi-line message on one line and cuts it', () => {
		expect(failureDetail({ kind: 'no_device', message: 'a\n\n  b\tc' })).toBe('a b c');
		const long = failureDetail({ kind: 'no_device', message: 'x'.repeat(500) });
		expect(long.length).toBe(FAILURE_DETAIL_MAX);
		expect(long.endsWith('…')).toBe(true);
	});

	it('returns markup as plain text for the panel to escape', () => {
		expect(failureDetail({ kind: 'no_device', message: '<img src=x onerror=alert(1)>' })).toBe(
			'<img src=x onerror=alert(1)>'
		);
	});

	it('keeps the plain-language line for every kind, whatever the message', () => {
		for (const kind of ['permission_denied', 'no_device', 'token_refused', 'connection_lost', 'joined_elsewhere', 'removed', 'room_closed']) {
			expect(failureText(kind)).not.toContain('Details');
		}
	});
});
