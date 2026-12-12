import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import { CombatantSchema, EncounterSchema, Role } from '@tomeandtile/contracts';
import { NOT_YOUR_TURN, turnRefusal } from './turn';

function encounter(tokenIds: string[], turnIndex: number, encounterId = 'e1') {
	return create(EncounterSchema, {
		encounterId,
		sceneId: 's1',
		turnIndex,
		round: 1,
		combatants: tokenIds.map((tokenId, order) => create(CombatantSchema, { tokenId, order }))
	});
}

describe('turnRefusal', () => {
	const fight = [encounter(['t-aria', 't-goblin', 't-brannoch'], 1)];

	it('lets the token whose turn it is move', () => {
		expect(turnRefusal(Role.PLAYER, fight, 't-goblin')).toBeNull();
	});

	it("refuses a combatant on another token's turn", () => {
		expect(turnRefusal(Role.PLAYER, fight, 't-aria')).toBe(NOT_YOUR_TURN);
		expect(turnRefusal(Role.PLAYER, fight, 't-brannoch')).toBe(NOT_YOUR_TURN);
	});

	it('refuses every combatant while a hidden one has the turn (turn index past the end)', () => {
		const hiddenTurn = [encounter(['t-aria', 't-brannoch'], 2)];
		expect(turnRefusal(Role.PLAYER, hiddenTurn, 't-aria')).toBe(NOT_YOUR_TURN);
		expect(turnRefusal(Role.PLAYER, hiddenTurn, 't-brannoch')).toBe(NOT_YOUR_TURN);
	});

	it('never refuses the GM', () => {
		expect(turnRefusal(Role.GM, fight, 't-aria')).toBeNull();
		expect(turnRefusal(Role.GM, [encounter(['t-aria'], 1)], 't-aria')).toBeNull();
	});

	it('lets a token that is not in the fight move', () => {
		expect(turnRefusal(Role.PLAYER, fight, 't-familiar')).toBeNull();
	});

	it('lets every token move when there is no encounter', () => {
		expect(turnRefusal(Role.PLAYER, [], 't-aria')).toBeNull();
	});

	it('judges a token by the encounter that lists it', () => {
		const two = [encounter(['t-goblin'], 0, 'e1'), encounter(['t-aria', 't-ogre'], 1, 'e2')];
		expect(turnRefusal(Role.PLAYER, two, 't-aria')).toBe(NOT_YOUR_TURN);
		expect(turnRefusal(Role.PLAYER, two, 't-ogre')).toBeNull();
	});
});
