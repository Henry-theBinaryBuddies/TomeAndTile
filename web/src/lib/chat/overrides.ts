// What the GM's buttons on a result card send, and when they are on. Nothing here changes a
// card, a token or a condition: every button sends an intent, and the screen changes when the
// server's event arrives (ADR 0005, ADR 0006). The server checks the role again.
import { create } from '@bufbuild/protobuf';
import {
	Role,
	RollMode,
	SetHitPointsIntentSchema,
	UndoIntentSchema,
	UseAbilityIntentSchema,
	type Token
} from '@tomeandtile/contracts';
import type { IntentKind } from '../net';

/** The GM's buttons are for the GM only, and not on a card that was already undone. */
export function showOverrides(role: Role, undone: boolean): boolean {
	return role === Role.GM && !undone;
}

// ---- undo ----

/**
 * The seq to undo for one ability use: the first event of its group, which is the lowest seq of
 * the card (its ResolutionUpdated). Naming any later seq is refused with `not_first_event`.
 */
export function undoSeq(seqs: readonly bigint[]): bigint | null {
	if (seqs.length === 0) return null;
	return seqs.reduce((lowest, s) => (s < lowest ? s : lowest));
}

export function buildUndoKind(seqs: readonly bigint[]): IntentKind | null {
	const eventSeq = undoSeq(seqs);
	return eventSeq === null
		? null
		: { case: 'undo', value: create(UndoIntentSchema, { eventSeq }) };
}

/** "Undo Longsword by Brannoch on Goblin, Orc?" Names the ability and the targets. */
export function undoQuestion(abilityName: string, sourceName: string, targetNames: readonly string[]): string {
	const on = targetNames.length > 0 ? ` on ${[...new Set(targetNames)].join(', ')}` : '';
	return `Undo ${abilityName} by ${sourceName}${on}?`;
}

// ---- set hit points ----

export type HpInput =
	| { ok: true; current: number; temp: number }
	| { ok: false; reason: string };

function wholeNumber(text: string): number | null {
	const t = text.trim();
	if (!/^\d{1,6}$/.test(t)) return null;
	return Number(t);
}

/** The server's limit for temporary HP (`MAX_TEMP_HP` in crates/server). It checks again. */
export const MAX_TEMP_HP = 999;

/**
 * Two whole numbers, or nothing is sent. The server's limits are applied here too, so the GM
 * hears about a number that is too big before sending it: current HP from 0 up to the token's
 * maximum (when this page knows it), temporary HP from 0 to 999. A blank temporary box means 0:
 * the intent always carries both numbers, and 0 is how temporary HP is cleared. The server
 * checks the limits again.
 */
export function parseHp(currentText: string, tempText: string, maxHp?: number): HpInput {
	const current = wholeNumber(currentText);
	const currentRange = maxHp !== undefined && maxHp >= 0 ? `from 0 to ${maxHp}` : '0 or more';
	if (current === null || (maxHp !== undefined && maxHp >= 0 && current > maxHp))
		return { ok: false, reason: `Current HP: enter a whole number ${currentRange}.` };
	const temp = tempText.trim() === '' ? 0 : wholeNumber(tempText);
	if (temp === null || temp > MAX_TEMP_HP)
		return { ok: false, reason: `Temporary HP: enter a whole number from 0 to ${MAX_TEMP_HP}.` };
	return { ok: true, current, temp };
}

export function buildSetHitPointsKind(tokenId: string, current: number, temp: number): IntentKind {
	return {
		case: 'setHitPoints',
		value: create(SetHitPointsIntentSchema, { tokenId, hpCurrent: current, hpTemp: temp })
	};
}

/** What the HP form starts with: the token's numbers where the GM has them, else blank. */
export function hpPrefill(
	token: Pick<Token, 'hpCurrent' | 'hpTemp'> | undefined
): { current: string; temp: string } {
	return {
		current: token?.hpCurrent !== undefined ? String(token.hpCurrent) : '',
		temp: token?.hpTemp !== undefined ? String(token.hpTemp) : ''
	};
}

// ---- halve ----

export type HalvePrefill =
	| {
			ok: true;
			/** The figure for the form, or null when this page does not know the current HP. */
			current: number | null;
			temp: string;
			giveBack: number;
			total: number;
			note: string;
	  }
	| { ok: false; reason: string };

/**
 * A starting figure for the HP form after "Halve": the token's current HP plus the damage that
 * would not have been dealt (total applied damage minus half of it, rounded down), but never
 * above the token's maximum HP.
 *
 * This arithmetic only fills in a form. The GM reads it, confirms or edits it, and the server
 * sets the HP and works out everything that follows from it (ADR 0005). It is never shown as a
 * result and never sent without that confirmation.
 */
export function halvePrefill(
	token: Pick<Token, 'hpCurrent' | 'hpMax' | 'hpTemp'> | undefined,
	appliedTotal: number | null
): HalvePrefill {
	if (token?.hpMax === undefined || token.hpMax <= 0)
		return { ok: false, reason: 'Halve needs this token’s hit points, and this page does not have them.' };
	if (appliedTotal === null || appliedTotal <= 0)
		return { ok: false, reason: 'There is no damage to halve.' };
	const back = appliedTotal - Math.floor(appliedTotal / 2);
	const temp = token.hpTemp !== undefined ? String(token.hpTemp) : '';

	// Damage past 0 is not taken, and temporary HP takes damage first, so the figure can be too
	// high. The page cannot tell how much (the server did that), so it says so.
	const cautions: string[] = [];
	if (token.hpCurrent === 0)
		cautions.push('This token is at 0 HP, and damage past 0 is not taken, so the figure may be too high.');
	if (token.hpTemp !== undefined && token.hpTemp > 0)
		cautions.push('This token has temporary HP, which may have taken some of the damage, so the figure may be too high.');

	if (token.hpCurrent === undefined) {
		// The maximum is known but the current HP is not: give the GM the damage to add back.
		return {
			ok: true,
			current: null,
			temp,
			giveBack: back,
			total: appliedTotal,
			note: [
				`Gives back ${back} of ${appliedTotal} damage. This page does not know the current HP: add ${back} to it.`,
				...cautions,
				'Check it and change it if needed.'
			].join(' ')
		};
	}
	const current = Math.min(token.hpCurrent + back, token.hpMax);
	const giveBack = current - token.hpCurrent;
	return {
		ok: true,
		current,
		temp,
		giveBack,
		total: appliedTotal,
		note: [`Gives back ${giveBack} of ${appliedTotal} damage.`, ...cautions, 'Check it and change it if needed.'].join(' ')
	};
}

// ---- re-roll ----

/** What was sent to use the ability, remembered by the intent id so a re-roll can send it again. */
export interface UseRecord {
	sourceTokenId: string;
	abilityId: string;
	targetTokenIds: string[];
	mode: RollMode;
	/** The `slot_level` that was sent (ADR 0020); 0 or left out means the ability's own level. */
	slotLevel?: number;
}

const sentUses = new Map<string, UseRecord>();
const MAX_REMEMBERED = 200;

export function rememberUse(clientIntentId: string | null, use: UseRecord): void {
	if (!clientIntentId) return;
	sentUses.set(clientIntentId, { ...use, targetTokenIds: [...use.targetTokenIds] });
	// Keep the page light: forget the oldest.
	while (sentUses.size > MAX_REMEMBERED) sentUses.delete(sentUses.keys().next().value as string);
}

export function rememberedUse(clientIntentId: string): UseRecord | null {
	return clientIntentId ? (sentUses.get(clientIntentId) ?? null) : null;
}

export const REROLL_UNKNOWN =
	'Re-roll needs the original targets and roll mode, and this page did not send that use.';

/** Why Re-roll is off, or "" when it can be pressed. */
export function rerollBlockedReason(clientIntentId: string): string {
	return rememberedUse(clientIntentId) ? '' : REROLL_UNKNOWN;
}

export function buildUseAgainKind(use: UseRecord): IntentKind {
	return {
		case: 'useAbility',
		value: create(UseAbilityIntentSchema, {
			sourceTokenId: use.sourceTokenId,
			abilityId: use.abilityId,
			targetTokenIds: use.targetTokenIds,
			mode: use.mode,
			slotLevel: use.slotLevel ?? 0
		})
	};
}

export type RerollNext = 'wait' | 'send_again' | 'stop';

/**
 * Re-roll is undo, then use again. After the undo is sent: if the server refused it, stop and send
 * nothing; once the server says the card is undone, send the use again; until then wait.
 */
export function rerollNext(undoRefused: boolean, cardUndone: boolean): RerollNext {
	if (undoRefused) return 'stop';
	return cardUndone ? 'send_again' : 'wait';
}

/** What the GM's card says while its Undo is on the way to the server. */
export const UNDO_WAITING_NOTE = 'Waiting for the server…';

/**
 * The note to keep once the card is undone. A plain Undo's waiting note has nothing left to say
 * (the card itself says "Undone"); a Re-roll writes its own note, so it is left alone.
 */
export function noteAfterUndone(note: string, cardUndone: boolean, rerolling: boolean): string {
	return cardUndone && !rerolling && note === UNDO_WAITING_NOTE ? '' : note;
}
