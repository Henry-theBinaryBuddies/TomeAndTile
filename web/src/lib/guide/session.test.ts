import { describe, expect, it, vi } from 'vitest';
import { get } from 'svelte/store';
import { Role } from '@tomeandtile/contracts';
import { howToStorageKey } from './howto';
import { createHowToSession, type EscapeKey } from './session';

function store() {
	const data = new Map<string, string>();
	return {
		data,
		getItem: (k: string) => data.get(k) ?? null,
		setItem: (k: string, v: string) => void data.set(k, v)
	};
}

function key(name: string): EscapeKey & { stops: number } {
	const e = {
		key: name,
		stops: 0,
		preventDefault: vi.fn(),
		stopPropagation: vi.fn(),
		stopImmediatePropagation: () => void e.stops++
	};
	return e;
}

describe('the how-to card session', () => {
	it('opens once, when the role is first known', () => {
		const s = store();
		const session = createHowToSession(() => s);
		expect(get(session.open)).toBe(false);
		session.roleKnown(Role.PLAYER);
		expect(get(session.open)).toBe(true);
		// Closed, then the same role is announced again (a reconnect): it stays closed.
		session.close();
		session.roleKnown(Role.PLAYER);
		expect(get(session.open)).toBe(false);
	});

	it('does not open for a role whose card was closed before', () => {
		const s = store();
		s.setItem(howToStorageKey(Role.PLAYER), 'seen');
		const session = createHowToSession(() => s);
		session.roleKnown(Role.PLAYER);
		expect(get(session.open)).toBe(false);
	});

	it('opens for the GM card after a player card was closed', () => {
		const s = store();
		s.setItem(howToStorageKey(Role.PLAYER), 'seen');
		const session = createHowToSession(() => s);
		session.roleKnown(Role.PLAYER);
		session.roleKnown(Role.GM);
		expect(get(session.open)).toBe(true);
	});

	it('is opened again by the button, and the button does not touch the flag', () => {
		const s = store();
		const session = createHowToSession(() => s);
		session.roleKnown(Role.PLAYER);
		session.close();
		session.reopen();
		expect(get(session.open)).toBe(true);
		expect(s.data.get(howToStorageKey(Role.PLAYER))).toBe('seen');
	});

	it('closes on Escape, saves the flag and stops the key from reaching other listeners', () => {
		const s = store();
		const session = createHowToSession(() => s);
		session.roleKnown(Role.PLAYER);
		const e = key('Escape');
		expect(session.escape(e)).toBe(true);
		expect(get(session.open)).toBe(false);
		expect(s.data.get(howToStorageKey(Role.PLAYER))).toBe('seen');
		expect(e.stops).toBe(1);
	});

	it('leaves Escape alone when the card is closed or the key is something else', () => {
		const session = createHowToSession(() => store());
		session.roleKnown(Role.PLAYER);
		const other = key('a');
		expect(session.escape(other)).toBe(false);
		expect(get(session.open)).toBe(true);
		session.close();
		const e = key('Escape');
		expect(session.escape(e)).toBe(false);
		expect(e.stops).toBe(0);
	});

	it('still works when storage is blocked', () => {
		const session = createHowToSession(() => undefined);
		session.roleKnown(Role.SPECTATOR);
		expect(get(session.open)).toBe(true);
		expect(() => session.close()).not.toThrow();
	});
});
