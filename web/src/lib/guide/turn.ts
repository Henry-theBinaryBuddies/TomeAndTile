// The line that says whose turn it is, for the strip over the map. It only reads what the
// server sent (the encounter, its turn index and who controls the token): it never decides
// whose turn it is or whether a turn may end (ADR 0005). The server still has the last word
// on End turn.
import { Role, type Encounter, type Token } from '@tomeandtile/contracts';
import { initiativeView } from '../initiative';

export type TurnKind = 'yours' | 'run' | 'other';

export interface TurnNotice {
	kind: TurnKind;
	/** Short heading, said in words so colour is never the only sign. */
	heading: string;
	/** What to do next, in one sentence. */
	text: string;
	/** The whole thing for a screen reader. */
	announcement: string;
}

type TurnTokens = Readonly<Record<string, Pick<Token, 'name' | 'controllerUserIds'>>>;

/** True when this user controls the token whose turn it is. The GM role does not count here. */
export function isMyToken(
	userId: string,
	token: Pick<Token, 'controllerUserIds'> | undefined
): boolean {
	return userId !== '' && !!token && token.controllerUserIds.includes(userId);
}

/**
 * What to say about the current turn, or null when there is no encounter or nobody's turn. A
 * player whose token is up is told it is their turn and what to do. The GM is told to run the
 * turn. Everyone else, spectators included, is told whose turn it is.
 */
export function turnNotice(
	encounter: Encounter | null,
	tokens: TurnTokens,
	role: Role,
	userId: string
): TurnNotice | null {
	if (!encounter) return null;
	const view = initiativeView(encounter, tokens);
	const current = view.rows.find((r) => r.current);
	if (!current) return null;
	const token = tokens[current.tokenId];
	const name = current.name;
	const round = `Round ${view.round}.`;
	if (role === Role.PLAYER && isMyToken(userId, token)) {
		const text = `Move ${name} on the map or use an ability from your Sheet. Then press End turn in Initiative.`;
		return {
			kind: 'yours',
			heading: `Your turn: ${name}`,
			text,
			announcement: `${round} It is your turn, ${name}. ${text}`
		};
	}
	if (role === Role.GM) {
		const text = 'Play it out, then press End turn in Initiative.';
		return {
			kind: 'run',
			heading: `${name}'s turn`,
			text,
			announcement: `${round} It is ${name}'s turn. ${text}`
		};
	}
	const text = role === Role.PLAYER ? 'Wait for it to end. Your turn is coming.' : 'You are watching.';
	return {
		kind: 'other',
		heading: `${name}'s turn`,
		text,
		announcement: `${round} It is ${name}'s turn. ${text}`
	};
}
