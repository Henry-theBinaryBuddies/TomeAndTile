// What the initiative bar shows, built from the server's `Encounter`. The UI
// never orders, rolls or advances anything: it shows the server's order, the
// server's `turn_index` and the server's round.
import type { Encounter, Token } from '@tomeandtile/contracts';
import { healthView, type HealthInfo, type HealthView } from '../health';

/** The state's token map, or anything with names (and, if known, health) by token id. */
export type TokenNames = Readonly<Record<string, Pick<Token, 'name'> & Partial<Pick<Token, 'hidden'>> & HealthInfo>>;

export interface InitiativeRow {
	/** Position in the server's order. A creature that acts twice appears twice. */
	index: number;
	tokenId: string;
	/** The token's name, or "Unknown" if the server did not send one. */
	name: string;
	/** The server's initiative number. */
	initiative: number;
	current: boolean;
	/**
	 * The token is hidden on the map. Only the GM's token list holds hidden tokens (a player's
	 * copy of the order leaves them out, ADR 0019), so only the GM's bar can show this.
	 */
	hidden: boolean;
	/** How hurt the combatant is: numbers only if the server sent them, else the state in words. */
	health: HealthView;
}

export interface InitiativeView {
	encounterId: string;
	round: number;
	rows: InitiativeRow[];
	/** Whose turn it is, or null if `turn_index` points at nobody. */
	currentName: string | null;
}

/** The encounter to show: the one in the active scene, else the first, else none. */
export function currentEncounter(
	encounters: readonly Encounter[],
	activeSceneId: string
): Encounter | null {
	return (
		encounters.find((e) => activeSceneId !== '' && e.sceneId === activeSceneId) ??
		encounters[0] ??
		null
	);
}

export function nameFor(tokens: TokenNames, tokenId: string): string {
	return tokens[tokenId]?.name.trim() || 'Unknown';
}

export function initiativeView(
	encounter: Encounter,
	tokens: TokenNames
): InitiativeView {
	const rows = encounter.combatants.map((c, index) => ({
		index,
		tokenId: c.tokenId,
		name: nameFor(tokens, c.tokenId),
		initiative: c.initiative,
		current: index === encounter.turnIndex,
		hidden: tokens[c.tokenId]?.hidden === true,
		health: healthView(tokens[c.tokenId])
	}));
	return {
		encounterId: encounter.encounterId,
		round: encounter.round,
		rows,
		currentName: rows.find((r) => r.current)?.name ?? null
	};
}

/** A row's name for the bar: the GM's hidden creatures carry a tag, so they are not mistaken for visible ones. */
export function rowLabel(row: Pick<InitiativeRow, 'name' | 'hidden'>): string {
	return row.hidden ? `${row.name} (hidden)` : row.name;
}

/** One sentence for screen readers, said when the turn or the round changes. */
export function turnAnnouncement(view: InitiativeView): string {
	return view.currentName === null
		? `Round ${view.round}`
		: `Round ${view.round}. It is ${view.currentName}'s turn.`;
}

/**
 * One unique key per row that stays with the combatant when the order changes: the token id,
 * with "#2", "#3" for a token that appears again (a creature that acts twice). Rows and typed
 * but unsent initiative values are kept by this key, so a move never hands one combatant's
 * controls or draft to another.
 */
export function rowKeys(rows: readonly Pick<InitiativeRow, 'tokenId'>[]): string[] {
	const seen = new Map<string, number>();
	return rows.map((r) => {
		const n = (seen.get(r.tokenId) ?? 0) + 1;
		seen.set(r.tokenId, n);
		return n === 1 ? r.tokenId : `${r.tokenId}#${n}`;
	});
}
