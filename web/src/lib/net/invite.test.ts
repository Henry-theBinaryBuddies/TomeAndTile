import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
	captureInvite,
	clearInvite,
	INVITE_STORAGE_KEY,
	isInviteSecret,
	parseInviteFragment,
	readInvite,
	resetInviteMemory,
	resolveSessionToken,
	storeInvite,
	watchInviteLinks
} from './invite';

// Obviously fake values, valid in shape.
const SECRET = 'FAKE_invite_secret_for_tests-0123456789';
const OTHER = 'ANOTHER_fake_secret_for_tests-abcdefghij';

class MemoryStorage {
	items = new Map<string, string>();
	getItem(k: string) {
		return this.items.get(k) ?? null;
	}
	setItem(k: string, v: string) {
		this.items.set(k, v);
	}
	removeItem(k: string) {
		this.items.delete(k);
	}
}

let store: MemoryStorage;

beforeEach(() => {
	store = new MemoryStorage();
	vi.stubGlobal('sessionStorage', store);
	resetInviteMemory();
});
afterEach(() => {
	vi.unstubAllGlobals();
});

function history() {
	return { state: { keep: 1 }, replaceState: vi.fn() };
}

describe('parseInviteFragment', () => {
	it('reads a lone invite and leaves nothing behind', () => {
		expect(parseInviteFragment(`#invite=${SECRET}`)).toEqual({
			secret: SECRET,
			rest: '',
			hadInvite: true
		});
	});

	it('keeps other entries, whichever side the invite is on', () => {
		expect(parseInviteFragment(`#a=1&invite=${SECRET}&b=2`).rest).toBe('#a=1&b=2');
		expect(parseInviteFragment(`#invite=${SECRET}&b=2`).rest).toBe('#b=2');
		expect(parseInviteFragment(`#a=1&invite=${SECRET}`).rest).toBe('#a=1');
	});

	it('finds nothing in a missing or unrelated fragment', () => {
		for (const hash of ['', '#', '#section', '#a=1&b=2', '#invited=abc']) {
			const parsed = parseInviteFragment(hash);
			expect(parsed.secret).toBeNull();
			expect(parsed.hadInvite).toBe(false);
			expect(parsed.rest).toBe(hash === '#' ? '' : hash);
		}
	});

	it('ignores garbage values but still removes the entry', () => {
		const garbage = [
			'',
			'short',
			'has spaces in it 1234567890',
			'x'.repeat(129),
			'%00%00%00%00%00%00%00%00%00%00',
			'<script>alert(1)</script>'
		];
		for (const bad of garbage) {
			const parsed = parseInviteFragment(`#invite=${bad}&k=v`);
			expect(parsed.secret).toBeNull();
			expect(parsed.hadInvite).toBe(true);
			expect(parsed.rest).toBe('#k=v');
		}
	});

	it('accepts the longest allowed value', () => {
		expect(isInviteSecret('a'.repeat(128))).toBe(true);
		expect(isInviteSecret('a'.repeat(129))).toBe(false);
	});
});

describe('storage', () => {
	it('stores in sessionStorage under one key, reads, and clears', () => {
		storeInvite(SECRET);
		expect(store.items.get(INVITE_STORAGE_KEY)).toBe(SECRET);
		expect(readInvite()).toBe(SECRET);
		clearInvite();
		expect(store.items.size).toBe(0);
		expect(readInvite()).toBeNull();
	});

	it('survives a reload: a fresh module state still reads the stored secret', () => {
		storeInvite(SECRET);
		resetInviteMemory();
		expect(readInvite()).toBe(SECRET);
	});

	it('ignores a stored value that is not a secret', () => {
		store.setItem(INVITE_STORAGE_KEY, 'not a secret!!');
		expect(readInvite()).toBeNull();
	});

	it('does not crash when storage throws, and keeps the secret in memory', () => {
		const fail = () => {
			throw new Error('blocked');
		};
		vi.stubGlobal('sessionStorage', { getItem: fail, setItem: fail, removeItem: fail });
		expect(() => storeInvite(SECRET)).not.toThrow();
		expect(readInvite()).toBe(SECRET);
		expect(() => clearInvite()).not.toThrow();
		expect(readInvite()).toBeNull();
	});

	it('does not crash when the sessionStorage accessor itself throws', () => {
		Object.defineProperty(globalThis, 'sessionStorage', {
			configurable: true,
			get() {
				throw new Error('denied');
			}
		});
		expect(() => storeInvite(SECRET)).not.toThrow();
		expect(readInvite()).toBe(SECRET);
		clearInvite();
		delete (globalThis as { sessionStorage?: unknown }).sessionStorage;
	});
});

describe('captureInvite', () => {
	it('stores the secret and replaces the address, keeping path, query and other entries', () => {
		const h = history();
		captureInvite({ hash: `#invite=${SECRET}&x=1`, pathname: '/play/', search: '?room=2' }, h);
		expect(readInvite()).toBe(SECRET);
		expect(h.replaceState).toHaveBeenCalledWith({ keep: 1 }, '', '/play/?room=2#x=1');
	});

	it('leaves no fragment when the invite was alone', () => {
		const h = history();
		captureInvite({ hash: `#invite=${SECRET}`, pathname: '/', search: '' }, h);
		expect(h.replaceState).toHaveBeenCalledWith({ keep: 1 }, '', '/');
	});

	it('does nothing without an invite', () => {
		const h = history();
		captureInvite({ hash: '#x=1', pathname: '/', search: '' }, h);
		expect(h.replaceState).not.toHaveBeenCalled();
		expect(readInvite()).toBeNull();
	});

	it('removes a garbage invite from the address without storing it', () => {
		const h = history();
		captureInvite({ hash: '#invite=nope', pathname: '/', search: '' }, h);
		expect(readInvite()).toBeNull();
		expect(h.replaceState).toHaveBeenCalledWith({ keep: 1 }, '', '/');
	});

	it('keeps an earlier good secret when a later garbage link is opened', () => {
		storeInvite(SECRET);
		captureInvite({ hash: '#invite=nope', pathname: '/', search: '' }, history());
		expect(readInvite()).toBe(SECRET);
	});

	it('does not throw if replaceState does', () => {
		const h = {
			state: null,
			replaceState: () => {
				throw new Error('no');
			}
		};
		expect(() =>
			captureInvite({ hash: `#invite=${SECRET}`, pathname: '/', search: '' }, h)
		).not.toThrow();
	});
});

describe('resolveSessionToken', () => {
	const loc = (hash: string, search = '') => ({ hash, pathname: '/', search });

	it('uses the invite from the fragment, and again from storage after the fragment is gone', () => {
		expect(resolveSessionToken(loc(`#invite=${SECRET}`), history(), false)).toBe(SECRET);
		expect(resolveSessionToken(loc(''), history(), false)).toBe(SECRET);
	});

	it('uses the stored invite on a reload', () => {
		storeInvite(OTHER);
		expect(resolveSessionToken(loc(''), history(), false)).toBe(OTHER);
	});

	it('is empty with no invite', () => {
		expect(resolveSessionToken(loc(''), history(), false)).toBe('');
		expect(resolveSessionToken(undefined, undefined, false)).toBe('');
	});

	it('ignores ?token= outside development', () => {
		expect(resolveSessionToken(loc('', '?token=dev:gm'), history(), false)).toBe('');
		storeInvite(SECRET);
		expect(resolveSessionToken(loc('', '?token=dev:gm'), history(), false)).toBe(SECRET);
	});

	it('lets ?token= win in development, and falls back to the invite without it', () => {
		storeInvite(SECRET);
		expect(resolveSessionToken(loc('', '?token=dev:gm'), history(), true)).toBe('dev:gm');
		expect(resolveSessionToken(loc(''), history(), true)).toBe(SECRET);
	});

	it('still stores a fragment invite in development when ?token= wins', () => {
		const token = resolveSessionToken(loc(`#invite=${SECRET}`, '?token=dev:gm'), history(), true);
		expect(token).toBe('dev:gm');
		expect(readInvite()).toBe(SECRET);
	});

	it('clears after a refusal: no token follows', () => {
		storeInvite(SECRET);
		clearInvite();
		expect(resolveSessionToken(loc(''), history(), false)).toBe('');
	});
});

describe('watchInviteLinks', () => {
	function fakeWindow(hash: string) {
		let listener: (() => void) | null = null;
		const win = {
			location: { hash, pathname: '/', search: '', reload: vi.fn() },
			history: history(),
			addEventListener: (_type: 'hashchange', l: () => void) => {
				listener = l;
			}
		};
		watchInviteLinks(win);
		return { win, fire: () => listener?.() };
	}

	it('stores a pasted invite, clears the fragment and reloads', () => {
		const { win, fire } = fakeWindow('');
		win.location.hash = `#invite=${SECRET}`;
		fire();
		expect(readInvite()).toBe(SECRET);
		expect(win.history.replaceState).toHaveBeenCalledWith({ keep: 1 }, '', '/');
		expect(win.location.reload).toHaveBeenCalledOnce();
	});

	it('ignores fragment changes without an invite', () => {
		const { win, fire } = fakeWindow('');
		win.location.hash = '#x=1';
		fire();
		expect(win.history.replaceState).not.toHaveBeenCalled();
		expect(win.location.reload).not.toHaveBeenCalled();
	});

	it('removes a garbage invite from the address without reloading', () => {
		const { win, fire } = fakeWindow('');
		win.location.hash = '#invite=nope';
		fire();
		expect(readInvite()).toBeNull();
		expect(win.history.replaceState).toHaveBeenCalled();
		expect(win.location.reload).not.toHaveBeenCalled();
	});
});
