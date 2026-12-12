// The open and closed state of the how-to card, apart from the page, so it can be tested without a
// browser. The card opens once, when the role is first known, unless that role's card was closed
// before. A button opens it again. Escape closes it and saves the flag.
import { writable, get, type Writable } from 'svelte/store';
import type { Role } from '@tomeandtile/contracts';
import { markHowToSeen, shouldShowHowTo } from './howto';
import { howToOpen } from './request';

type Storage = Pick<globalThis.Storage, 'getItem' | 'setItem'>;

export interface EscapeKey {
	key: string;
	isComposing?: boolean;
	preventDefault(): void;
	stopPropagation(): void;
	stopImmediatePropagation(): void;
}

export interface HowToSession {
	open: Writable<boolean>;
	/** Call when the role is known. Opens the card the first time this role is seen, never again by itself. */
	roleKnown(role: Role): void;
	reopen(): void;
	close(): void;
	/** Closes the card on Escape. Returns true if it handled the key. */
	escape(e: EscapeKey): boolean;
}

export function createHowToSession(
	storage: () => Storage | undefined,
	open: Writable<boolean> = writable(false)
): HowToSession {
	let current: Role | null = null;
	return {
		open,
		roleKnown(role) {
			if (role === current) return;
			current = role;
			if (shouldShowHowTo(storage(), role)) open.set(true);
		},
		reopen() {
			open.set(true);
		},
		close() {
			open.set(false);
			if (current !== null) markHowToSeen(storage(), current);
		},
		escape(e) {
			if (!get(open) || e.key !== 'Escape' || e.isComposing) return false;
			e.preventDefault();
			// Also stops the map's own Escape listener when it is on the same target and runs later.
			e.stopPropagation();
			e.stopImmediatePropagation();
			this.close();
			return true;
		}
	};
}

/** The one the page uses. Its state is shared through `howToOpen`. */
export const howToSession = createHowToSession(
	() => (typeof localStorage === 'undefined' ? undefined : localStorage),
	howToOpen
);
