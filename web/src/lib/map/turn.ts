// Whether a keyboard step would be refused with not_your_turn (#208, ADR 0018), so the map
// can skip sending it. This copies the server's rule exactly (move_token in
// crates/server/src/campaign.rs) and adds nothing: the server still decides every move. A
// step the server refused used to leave its preview behind, and the next step was built on
// it, so a step sent after the turn started mid-hold jumped several cells.
import { Role, type Encounter } from '@tomeandtile/contracts';

/** The code the server refuses an out-of-turn move with. */
export const NOT_YOUR_TURN = 'not_your_turn';

/**
 * The refusal code the server would give a move of `tokenId` by this viewer, as far as the
 * turn rule goes, or null. `encounters` is the viewer's own copy: for a player, combatants
 * hidden from players are left out and `turnIndex` points past the end while one of them has
 * the turn (#207), so no player combatant moves then. The GM is never checked, and a token
 * that no encounter lists (not in the fight, or no fight at all) moves freely.
 */
export function turnRefusal(
	role: Role,
	encounters: readonly Encounter[],
	tokenId: string
): string | null {
	if (role === Role.GM) return null;
	const listing = encounters.find((e) => e.combatants.some((c) => c.tokenId === tokenId));
	if (!listing) return null;
	return listing.combatants[listing.turnIndex]?.tokenId === tokenId ? null : NOT_YOUR_TURN;
}
