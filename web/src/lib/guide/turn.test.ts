import { describe, expect, it } from 'vitest';
import { Role, type Encounter } from '@tomeandtile/contracts';
import { isMyToken, turnNotice } from './turn';

const tokens = {
	t1: { name: 'Aldric', controllerUserIds: ['u-player'] },
	t2: { name: 'Goblin', controllerUserIds: [] as string[] }
};

function encounter(turnIndex: number, round = 2): Encounter {
	return {
		encounterId: 'e1',
		sceneId: 's1',
		round,
		turnIndex,
		combatants: [
			{ tokenId: 't1', initiative: 15, order: 0 },
			{ tokenId: 't2', initiative: 9, order: 1 }
		]
	} as unknown as Encounter;
}

describe('isMyToken', () => {
	it('is true only for a controller, and never for an empty user id', () => {
		expect(isMyToken('u-player', tokens.t1)).toBe(true);
		expect(isMyToken('u-other', tokens.t1)).toBe(false);
		expect(isMyToken('', { controllerUserIds: [''] })).toBe(false);
		expect(isMyToken('u-player', undefined)).toBe(false);
	});
});

describe('turnNotice', () => {
	it('tells a player it is their turn and what to do', () => {
		const n = turnNotice(encounter(0), tokens, Role.PLAYER, 'u-player');
		expect(n?.kind).toBe('yours');
		expect(n?.heading).toBe('Your turn: Aldric');
		expect(n?.text).toMatch(/End turn in Initiative/);
		expect(n?.announcement).toMatch(/Round 2\. It is your turn, Aldric/);
	});

	it('tells a player whose turn it is when it is not theirs', () => {
		const n = turnNotice(encounter(1), tokens, Role.PLAYER, 'u-player');
		expect(n?.kind).toBe('other');
		expect(n?.heading).toBe("Goblin's turn");
		expect(n?.text).toMatch(/Your turn is coming/);
	});

	it('tells the GM to run the turn, whoever controls the token', () => {
		for (const index of [0, 1]) {
			const n = turnNotice(encounter(index), tokens, Role.GM, 'u-gm');
			expect(n?.kind).toBe('run');
			expect(n?.text).toMatch(/End turn in Initiative/);
		}
		// Even a GM who also controls the token is told as the GM.
		expect(turnNotice(encounter(0), tokens, Role.GM, 'u-player')?.kind).toBe('run');
	});

	it('tells a spectator whose turn it is, and that they are watching', () => {
		const n = turnNotice(encounter(1), tokens, Role.SPECTATOR, 'u-spec');
		expect(n?.kind).toBe('other');
		expect(n?.text).toBe('You are watching.');
	});

	it('does not tell a spectator it is their turn, even with a matching id', () => {
		const n = turnNotice(encounter(0), tokens, Role.SPECTATOR, 'u-player');
		expect(n?.kind === 'yours' || n?.kind === 'run').toBe(false);
	});

	it('says nothing with no encounter or when the turn points at nobody', () => {
		expect(turnNotice(null, tokens, Role.PLAYER, 'u-player')).toBeNull();
		expect(turnNotice(encounter(7), tokens, Role.PLAYER, 'u-player')).toBeNull();
	});

	it('uses "Unknown" for a token the server did not name', () => {
		const n = turnNotice(encounter(0), { t1: { name: ' ', controllerUserIds: [] }, t2: tokens.t2 }, Role.GM, 'g');
		expect(n?.heading).toBe("Unknown's turn");
	});
});
