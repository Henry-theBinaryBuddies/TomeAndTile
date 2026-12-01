import { describe, expect, it } from 'vitest';
import { Role } from '@tomeandtile/contracts';
import { HOWTO_STORAGE_KEY, howToPlay, markHowToSeen, shouldShowHowTo } from './howto';

function store(initial?: string) {
	const data = new Map<string, string>();
	if (initial !== undefined) data.set(HOWTO_STORAGE_KEY, initial);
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

	it('gives the GM the tools, the encounter and the undo steps', () => {
		const text = howToPlay(Role.GM)!.steps.map((s) => `${s.lead} ${s.text}`).join(' ');
		for (const word of ['Tools', 'Start an encounter', 'End turn', 'Undo']) {
			expect(text).toContain(word);
		}
	});

	it('does not tell a spectator to do what a spectator cannot', () => {
		const text = howToPlay(Role.SPECTATOR)!.steps.map((s) => `${s.lead} ${s.text}`).join(' ');
		expect(text).not.toMatch(/Drag your token|Confirm|End turn|Tools/);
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
		expect(shouldShowHowTo(s)).toBe(true);
		markHowToSeen(s);
		expect(shouldShowHowTo(s)).toBe(false);
		expect(s.data.get(HOWTO_STORAGE_KEY)).toBe('seen');
	});

	it('shows when storage is missing or throws', () => {
		expect(shouldShowHowTo(undefined)).toBe(true);
		const broken = {
			getItem: () => {
				throw new Error('blocked');
			},
			setItem: () => {
				throw new Error('blocked');
			}
		};
		expect(shouldShowHowTo(broken)).toBe(true);
		expect(() => markHowToSeen(broken)).not.toThrow();
		expect(() => markHowToSeen(undefined)).not.toThrow();
	});

	it('ignores any other saved value', () => {
		expect(shouldShowHowTo(store('1'))).toBe(true);
	});
});
