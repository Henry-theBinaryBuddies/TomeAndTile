import { describe, expect, it } from 'vitest';
import { Role } from '@tomeandtile/contracts';
import { howToPlay, howToStorageKey, markHowToSeen, shouldShowHowTo } from './howto';

function store(initial?: string) {
	const data = new Map<string, string>();
	if (initial !== undefined) data.set(howToStorageKey(Role.PLAYER), initial);
	return {
		data,
		getItem: (k: string) => data.get(k) ?? null,
		setItem: (k: string, v: string) => void data.set(k, v)
	};
}

describe('howToPlay', () => {
	it('has a card for each role, and none before the role is known', () => {
		for (const role of [Role.PLAYER, Role.GM, Role.SPECTATOR]) {
			const card = howToPlay(role);
			expect(card?.title).toBeTruthy();
			expect(card?.steps.length).toBeGreaterThan(1);
		}
		expect(howToPlay(Role.UNSPECIFIED)).toBeNull();
	});

	it('gives a player the steps to move, act, roll and end a turn', () => {
		const text = howToPlay(Role.PLAYER)!.steps.map((s) => `${s.lead} ${s.text}`).join(' ');
		for (const word of ['Drag your token', 'Sheet', 'Confirm', 'Roll dice', 'End turn']) {
			expect(text).toContain(word);
		}
	});

	it('tells a player about the keys and that a fight moves only on their turn', () => {
		const text = howToPlay(Role.PLAYER)!.steps.map((s) => `${s.lead} ${s.text}`).join(' ');
		expect(text).toContain('arrow keys or W A S D');
		expect(text).toContain('only on its own turn');
	});

	it('gives the GM the tools, the encounter and the undo steps', () => {
		const text = howToPlay(Role.GM)!.steps.map((s) => `${s.lead} ${s.text}`).join(' ');
		for (const word of ['Tools', 'Start an encounter', 'End turn', 'Undo']) {
			expect(text).toContain(word);
		}
	});

	it('tells the GM they move any token, and players only on their turn', () => {
		const text = howToPlay(Role.GM)!.steps.map((s) => `${s.lead} ${s.text}`).join(' ');
		expect(text).toContain('arrow keys or W A S D');
		expect(text).toContain('move any token at any time');
		expect(text).toContain('players move only on their own turn');
	});

	it('explains zoom and pinch on the map for every role', () => {
		for (const role of [Role.PLAYER, Role.GM, Role.SPECTATOR]) {
			const map = howToPlay(role)!.steps.find((s) => s.lead === 'The map')!.text;
			expect(map).toMatch(/Scroll/);
			expect(map).toMatch(/pinch on a touchpad/);
		}
	});

	it('explains the ping to a player and the GM', () => {
		for (const role of [Role.PLAYER, Role.GM]) {
			const map = howToPlay(role)!.steps.find((s) => s.lead === 'The map')!.text;
			expect(map).toMatch(/Hold a spot for half a second to ping it/);
		}
	});

	it('does not offer a spectator the ping, which the server refuses', () => {
		const map = howToPlay(Role.SPECTATOR)!.steps.find((s) => s.lead === 'The map')!.text;
		expect(map).not.toMatch(/ping/i);
	});

	it('does not tell a spectator to do what a spectator cannot', () => {
		const text = howToPlay(Role.SPECTATOR)!.steps.map((s) => `${s.lead} ${s.text}`).join(' ');
		expect(text).not.toMatch(/Drag your token|Drag any token|arrow keys|Confirm|End turn|Tools|Hold a spot|ping/);
	});

	it('uses the panel names that are on screen', () => {
		const all = [Role.PLAYER, Role.GM, Role.SPECTATOR]
			.flatMap((r) => howToPlay(r)!.steps.map((s) => s.text))
			.join(' ');
		expect(all).not.toMatch(/character sheet|turn order|initiative bar|result card\b(?! )/i);
	});
});

describe('showing it once', () => {
	it('shows on a first visit and not after it was closed', () => {
		const s = store();
		expect(shouldShowHowTo(s, Role.PLAYER)).toBe(true);
		markHowToSeen(s, Role.PLAYER);
		expect(shouldShowHowTo(s, Role.PLAYER)).toBe(false);
		expect(s.data.get(howToStorageKey(Role.PLAYER))).toBe('seen');
	});

	it('keeps a separate flag for each role', () => {
		const s = store();
		markHowToSeen(s, Role.PLAYER);
		// Someone who first visited as a player still sees the GM card when they join as GM.
		expect(shouldShowHowTo(s, Role.GM)).toBe(true);
		expect(shouldShowHowTo(s, Role.SPECTATOR)).toBe(true);
		expect(howToStorageKey(Role.GM)).not.toBe(howToStorageKey(Role.PLAYER));
	});

	it('shows when storage is missing or throws', () => {
		expect(shouldShowHowTo(undefined, Role.PLAYER)).toBe(true);
		const broken = {
			getItem: () => {
				throw new Error('blocked');
			},
			setItem: () => {
				throw new Error('blocked');
			}
		};
		expect(shouldShowHowTo(broken, Role.PLAYER)).toBe(true);
		expect(() => markHowToSeen(broken, Role.PLAYER)).not.toThrow();
		expect(() => markHowToSeen(undefined, Role.PLAYER)).not.toThrow();
	});

	it('ignores any other saved value', () => {
		expect(shouldShowHowTo(store('1'), Role.PLAYER)).toBe(true);
	});
});
