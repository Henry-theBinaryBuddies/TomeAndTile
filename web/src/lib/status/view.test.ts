import { describe, expect, it } from 'vitest';
import { Role } from '@tomeandtile/contracts';
import type { ConnectionState } from '../net';
import { connectionNotice, noMapText, noSheetText, type ConnectionInput } from './view';

const input = (over: Partial<ConnectionInput> = {}): ConnectionInput => ({
	connection: 'open',
	joined: true,
	everJoined: true,
	welcomeBack: false,
	...over
});

describe('connectionNotice when sign-in is refused', () => {
	it('says the link is not valid and promises no retry', () => {
		const n = connectionNotice(input({ connection: 'closed', joined: false, refused: true }));
		expect(n).toEqual({
			kind: 'lost',
			text: "This invite link isn't valid. Ask your GM for a new one."
		});
	});

	it('asks for the invite link when the page had none', () => {
		const n = connectionNotice(
			input({ connection: 'closed', joined: false, refused: true, hadToken: false })
		);
		expect(n?.text).toBe('Open the invite link your GM sent you.');
	});
});

describe('connectionNotice', () => {
	it('says nothing while all is well, and nothing during the first connection', () => {
		expect(connectionNotice(input())).toBeNull();
		for (const connection of ['connecting', 'open'] as ConnectionState[]) {
			expect(connectionNotice(input({ connection, joined: false, everJoined: false }))).toBeNull();
		}
	});

	it('says the connection is lost, that actions are not sent, and what to do', () => {
		const n = connectionNotice(input({ connection: 'closed', joined: false }));
		expect(n?.kind).toBe('lost');
		expect(n?.text).toMatch(/Connection lost/);
		expect(n?.text).toMatch(/not sent/);
		expect(n?.text).toMatch(/reload the page/);
	});

	it('says the server cannot be reached when the page never joined', () => {
		const n = connectionNotice(input({ connection: 'closed', joined: false, everJoined: false }));
		expect(n?.kind).toBe('lost');
		expect(n?.text).toMatch(/Could not reach the server/);
		expect(n?.text).not.toMatch(/Connection lost/);
	});

	it('follows the way back: reconnecting, then loading, then back online', () => {
		const a = connectionNotice(input({ connection: 'connecting', joined: false }));
		const b = connectionNotice(input({ connection: 'open', joined: false }));
		const c = connectionNotice(input({ welcomeBack: true }));
		expect(a).toEqual({ kind: 'info', text: 'Reconnecting to the table…' });
		expect(b?.text).toMatch(/Loading the table/);
		expect(c?.text).toMatch(/Back online/);
		expect(c?.text).toMatch(/caught up/);
		expect(c?.text).toMatch(/while offline was not sent/);
		expect(c?.kind).toBe('info');
	});

	it('never shows the back-online line while the connection is down', () => {
		expect(connectionNotice(input({ connection: 'closed', joined: false, welcomeBack: true }))?.kind).toBe('lost');
	});
});

describe('noMapText', () => {
	it('tells the GM where to add a map and a player to wait', () => {
		expect(noMapText({ joined: true, hasMap: false, role: Role.GM })).toMatch(/Tools panel/);
		expect(noMapText({ joined: true, hasMap: false, role: Role.PLAYER })).toMatch(/The GM will put one here/);
		expect(noMapText({ joined: true, hasMap: false, role: Role.SPECTATOR })).toMatch(/The GM will put one here/);
	});

	it('says nothing before the table loads or when there is a map', () => {
		expect(noMapText({ joined: false, hasMap: false, role: Role.GM })).toBeNull();
		expect(noMapText({ joined: true, hasMap: true, role: Role.GM })).toBeNull();
	});
});

describe('noSheetText', () => {
	it('gives each role its next step', () => {
		expect(noSheetText({ role: Role.GM })).toMatch(/import a creature file/);
		expect(noSheetText({ role: Role.PLAYER })).toMatch(/Ask the GM/);
		expect(noSheetText({ role: Role.SPECTATOR })).toMatch(/Spectators/);
	});

	it('falls back to the player text for an unknown role', () => {
		expect(noSheetText({ role: Role.UNSPECIFIED })).toMatch(/Ask the GM/);
	});
});
