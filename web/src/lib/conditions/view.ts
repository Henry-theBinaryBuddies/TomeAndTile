// What the sheet, the initiative bar and the GM editor show about conditions. The UI never
// applies, removes or expires a condition (ADR 0005): it shows the server's list, and the editor
// only asks the server to add or remove ids.
import { create } from '@bufbuild/protobuf';
import {
	Role,
	SetConditionsIntentSchema,
	type ConditionTimer,
	type Creature,
	type Token
} from '@tomeandtile/contracts';
import type { IntentKind } from '../net';
import { SRD_CONDITIONS, conditionName, type ConditionName } from './names';

export const CONDITIONS_UNKNOWN = 'Conditions unknown';

/** A condition on the list. `timer` is set only when the server sent an end for it. */
export interface ConditionItem extends ConditionName {
	timer?: { short: string; long: string };
}

export interface ConditionList {
	/** False only when there is neither a token nor a creature to read the list from. */
	known: boolean;
	items: ConditionItem[];
	/** "Prone, Poisoned", "None", or "Conditions unknown". */
	text: string;
}

/** An id the server repeated is shown once: the lists are keyed by id. */
function unique(ids: readonly string[]): string[] {
	return [...new Set(ids)];
}

type TokenNames = Readonly<Record<string, Pick<Token, 'name'>>>;

/** The round the encounter holding this token is in now, or undefined when there is none. */
export function roundOf(
	encounters: readonly { round: number; combatants: readonly { tokenId: string }[] }[],
	tokenId: string
): number | undefined {
	return encounters.find((e) => e.combatants.some((c) => c.tokenId === tokenId))?.round;
}

const rounds = (n: number): string => `${n} round${n === 1 ? '' : 's'}`;

/**
 * When the server says a timed condition ends. The UI only words the server's numbers: it never
 * expires anything. With the encounter's current round it also says how many rounds are left
 * (the server's `ends_round` minus the server's round, for display only). A timer carries the id
 * of the condition it ends (`effect_id`). The source token's name comes from `tokens`; without
 * it the text says so.
 */
export function timerText(
	timers: readonly ConditionTimer[],
	tokens: TokenNames = {},
	currentRound?: number
): { short: string; long: string } | undefined {
	if (timers.length === 0) return undefined;
	const shorts: string[] = [];
	const longs: string[] = [];
	for (const t of timers) {
		const who = tokens[t.sourceTokenId]?.name.trim();
		const when = t.atEndOfTurn ? 'end' : 'start';
		const left = currentRound === undefined ? undefined : t.endsRound - currentRound;
		const known = left !== undefined && left >= 0;
		shorts.push(known ? (left === 0 ? 'ends this round' : `${rounds(left)} left`) : `ends round ${t.endsRound}`);
		const tail = known ? (left === 0 ? ' That is this round.' : ` That is ${rounds(left)} from now.`) : '';
		longs.push(
			`Ends at the ${when} of ${who ? `${who}'s` : "its source's"} turn in round ${t.endsRound}.${tail}`
		);
	}
	return { short: shorts.join(', '), long: longs.join(' ') };
}

/** "Poisoned (2 rounds left)": the name, plus the server's end when it sent one. */
export function conditionLabel(item: ConditionItem): string {
	return item.timer ? `${item.name} (${item.timer.short})` : item.name;
}

function listOf(
	ids: readonly string[],
	timers: readonly ConditionTimer[] = [],
	tokens: TokenNames = {},
	currentRound?: number
): ConditionList {
	const items: ConditionItem[] = unique(ids).map((id) => {
		const timer = timerText(
			timers.filter((t) => t.effectId === id),
			tokens,
			currentRound
		);
		return timer ? { ...conditionName(id), timer } : conditionName(id);
	});
	return {
		known: true,
		items,
		text: items.length ? items.map(conditionLabel).join(', ') : 'None'
	};
}

/**
 * The viewer's token decides. A token sent without conditions has none. With no token the
 * creature's own list is used; with neither, the list is unknown, not empty.
 */
export function conditionList(
	token: { conditions: readonly string[]; conditionTimers?: readonly ConditionTimer[] } | undefined,
	creature?: Pick<Creature, 'conditions'>,
	tokens: TokenNames = {},
	currentRound?: number
): ConditionList {
	if (token) return listOf(token.conditions, token.conditionTimers, tokens, currentRound);
	if (creature) return listOf(creature.conditions);
	return { known: false, items: [], text: CONDITIONS_UNKNOWN };
}

/** Condition immunities, listed apart from the active ones. Empty when none are stated. */
export function immunityList(creature: Pick<Creature, 'conditionImmunities'> | undefined): ConditionName[] {
	return (creature?.conditionImmunities ?? []).map(conditionName);
}

export interface ShortList {
	shown: ConditionItem[];
	hidden: number;
	/** Every name, for screen readers and for the tooltip and focus text. */
	full: string;
}

/** A row on the initiative bar has little room: show the first few and count the rest. */
export function shortList(items: readonly ConditionItem[], max = 2): ShortList {
	return {
		shown: items.slice(0, max),
		hidden: Math.max(items.length - max, 0),
		full: items.map(conditionLabel).join(', ')
	};
}

// ---- announcements ----

/** Sentences for conditions that were added or removed between two states of the same tokens. */
export function conditionChanges(
	before: Readonly<Record<string, Pick<Token, 'name' | 'conditions'>>>,
	after: Readonly<Record<string, Pick<Token, 'name' | 'conditions'>>>
): string[] {
	const out: string[] = [];
	for (const [id, token] of Object.entries(after)) {
		const was = before[id];
		if (!was) continue;
		const who = token.name.trim() || 'Unknown';
		for (const c of token.conditions)
			if (!was.conditions.includes(c)) out.push(`${who} is now ${conditionName(c).name}`);
		for (const c of was.conditions)
			if (!token.conditions.includes(c)) out.push(`${who} is no longer ${conditionName(c).name}`);
	}
	return out;
}

// ---- the GM editor ----

/** Every id the editor offers: the SRD ones, then any other id the token has (so it can be removed). */
export function editorOptions(current: readonly string[]): ConditionName[] {
	const extra = unique(current).filter((c) => !(SRD_CONDITIONS as readonly string[]).includes(c));
	return [...SRD_CONDITIONS, ...extra].map(conditionName);
}

export function toggleCondition(selected: readonly string[], id: string): string[] {
	return selected.includes(id) ? selected.filter((s) => s !== id) : [...selected, id];
}

export interface ConditionDiff {
	add: string[];
	remove: string[];
}

export function conditionDiff(current: readonly string[], selected: readonly string[]): ConditionDiff {
	const have = unique(current);
	const want = unique(selected);
	return {
		add: want.filter((s) => !have.includes(s)),
		remove: have.filter((c) => !want.includes(c))
	};
}

/** One intent with the ids to add and to remove, or null when nothing changed (nothing to send). */
export function buildSetConditionsKind(
	tokenId: string,
	current: readonly string[],
	selected: readonly string[]
): IntentKind | null {
	const { add, remove } = conditionDiff(current, selected);
	if (add.length === 0 && remove.length === 0) return null;
	return { case: 'setConditions', value: create(SetConditionsIntentSchema, { tokenId, add, remove }) };
}

/**
 * Shown beside a condition the creature is immune to. It stays selectable: the server decides
 * and answers with a warning (condition_immune) if it was added anyway.
 */
export function immuneNote(id: string, creature: Pick<Creature, 'conditionImmunities'> | undefined): string {
	return creature?.conditionImmunities.includes(id)
		? 'This creature is immune. The server decides.'
		: '';
}

/** The editor is for the GM only. The server also refuses anyone else (not_permitted). */
export function canEditConditions(role: Role): boolean {
	return role === Role.GM;
}

/** Esc closes the editor without sending, except while an input method is composing text. */
export function closesEditor(e: { key: string; isComposing?: boolean }): boolean {
	return e.key === 'Escape' && !e.isComposing;
}
