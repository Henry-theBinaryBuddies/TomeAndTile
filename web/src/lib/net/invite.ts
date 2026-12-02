// Invite-link sign-in, the browser half (ADR 0017 section 1). A member's link ends in
// `#invite=<secret>`. The first time the page needs a token, the secret moves into
// `sessionStorage` and the fragment is removed from the address bar. A reload in the same tab
// keeps working; a new tab needs the link again.
//
// The secret is never put in localStorage, a query string, a log line or an error message.
import { tokenFromSearch } from './client';

/** The one `sessionStorage` key that holds the secret. */
export const INVITE_STORAGE_KEY = 'tt.invite';

const FRAGMENT_PARAM = 'invite';
// Loose on purpose: real secrets are 43 base64url characters; anything else is garbage.
const SECRET_SHAPE = /^[A-Za-z0-9_-]{16,128}$/;

/** Used when `sessionStorage` is blocked: the secret then lasts for this page load only. */
let memorySecret: string | null = null;

/** Whether `value` looks like an invite secret (base64url, at most 128 characters). */
export function isInviteSecret(value: string): boolean {
	return SECRET_SHAPE.test(value);
}

export interface ParsedFragment {
	/** The valid secret from `invite=`, or null if there was none or it was garbage. */
	secret: string | null;
	/** What is left of the fragment once `invite=` is removed: `''` or `#other=1`. */
	rest: string;
	/** True if the fragment had an `invite=` entry, valid or not. */
	hadInvite: boolean;
}

/** Read `invite=<secret>` out of a hash such as `#invite=abc&x=1`, leaving the other entries. */
export function parseInviteFragment(hash: string): ParsedFragment {
	const body = hash.startsWith('#') ? hash.slice(1) : hash;
	if (body === '') return { secret: null, rest: '', hadInvite: false };
	let secret: string | null = null;
	let hadInvite = false;
	const kept: string[] = [];
	for (const part of body.split('&')) {
		if (part.startsWith(`${FRAGMENT_PARAM}=`)) {
			hadInvite = true;
			const value = part.slice(FRAGMENT_PARAM.length + 1);
			// The first valid one wins.
			if (secret === null && isInviteSecret(value)) secret = value;
		} else {
			kept.push(part);
		}
	}
	const rest = kept.join('&');
	return { secret, rest: rest === '' ? '' : `#${rest}`, hadInvite };
}

function storage(): Storage | null {
	try {
		return globalThis.sessionStorage ?? null;
	} catch {
		return null;
	}
}

/** Keep the secret for this tab. Falls back to memory if storage is blocked. */
export function storeInvite(secret: string): void {
	memorySecret = secret;
	try {
		storage()?.setItem(INVITE_STORAGE_KEY, secret);
	} catch {
		// Blocked or full: the in-memory copy still works for this page load.
	}
}

/** The stored secret, or null. A stored value that is not a valid secret counts as none. */
export function readInvite(): string | null {
	let stored: string | null = null;
	try {
		stored = storage()?.getItem(INVITE_STORAGE_KEY) ?? null;
	} catch {
		stored = null;
	}
	const value = stored ?? memorySecret;
	return value !== null && isInviteSecret(value) ? value : null;
}

/** Forget the secret everywhere, e.g. after the server refused it. */
export function clearInvite(): void {
	memorySecret = null;
	try {
		storage()?.removeItem(INVITE_STORAGE_KEY);
	} catch {
		// Nothing more to do.
	}
}

/** For tests: forget the in-memory copy only. */
export function resetInviteMemory(): void {
	memorySecret = null;
}

export interface LocationLike {
	hash: string;
	pathname: string;
	search: string;
}

export interface HistoryLike {
	state: unknown;
	replaceState(state: unknown, unused: string, url: string): void;
}

/**
 * If the address has `#invite=<secret>`, store the secret and remove it from the address,
 * keeping the path, the query and any other fragment entries.
 */
export function captureInvite(location: LocationLike, history: HistoryLike): void {
	const { secret, rest, hadInvite } = parseInviteFragment(location.hash);
	if (!hadInvite) return;
	if (secret !== null) storeInvite(secret);
	try {
		history.replaceState(history.state, '', location.pathname + location.search + rest);
	} catch {
		// Leave the address alone if the browser refuses.
	}
}

/**
 * The token for this page: the development `?token=` when in development and present,
 * otherwise the invite secret, otherwise an empty string. Captures a fragment invite first.
 */
export function resolveSessionToken(
	location: LocationLike | undefined,
	history: HistoryLike | undefined,
	dev: boolean
): string {
	if (location && history) captureInvite(location, history);
	const devToken = location ? tokenFromSearch(location.search, dev) : '';
	return devToken || readInvite() || '';
}

export interface InviteWindowLike {
	location: LocationLike & { reload(): void };
	history: HistoryLike;
	addEventListener(type: 'hashchange', listener: () => void): void;
}

/**
 * Pasting an invite link into a tab that already has the page open only changes the fragment,
 * so the page does not load again and the client keeps its old (missing) token. Watch for that:
 * capture the new secret and reload, so the page signs in with it.
 */
export function watchInviteLinks(win: InviteWindowLike): void {
	win.addEventListener('hashchange', () => {
		const { secret, hadInvite } = parseInviteFragment(win.location.hash);
		if (!hadInvite) return;
		captureInvite(win.location, win.history);
		if (secret !== null) win.location.reload();
	});
}
