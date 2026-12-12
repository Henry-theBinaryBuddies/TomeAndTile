import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
	Role,
	RollMode,
	SetHitPointsIntentSchema,
	TokenSchema,
	UndoIntentSchema,
	UseAbilityIntentSchema
} from '@tomeandtile/contracts';
import {
	MAX_TEMP_HP,
	REROLL_UNKNOWN,
	buildSetHitPointsKind,
	buildUndoKind,
	buildUseAgainKind,
	halvePrefill,
	hpPrefill,
	noteAfterUndone,
	parseHp,
	rememberUse,
	rememberedUse,
	rerollBlockedReason,
	rerollNext,
	showOverrides,
	UNDO_WAITING_NOTE,
	undoQuestion,
	undoSeq
} from './overrides';

const token = (over: Parameters<typeof create<typeof TokenSchema>>[1] = {}) =>
	create(TokenSchema, { tokenId: 't1', name: 'Goblin', ...over });

describe('who sees the buttons', () => {
	it('the GM sees them on a live card, nobody else does, and not on an undone card', () => {
		expect(showOverrides(Role.GM, false)).toBe(true);
		expect(showOverrides(Role.GM, true)).toBe(false);
		expect(showOverrides(Role.PLAYER, false)).toBe(false);
		expect(showOverrides(Role.UNSPECIFIED, false)).toBe(false);
	});
});

describe('undo', () => {
	it('undoes the first event of the use: the lowest seq on the card', () => {
		expect(undoSeq([12n, 10n, 11n])).toBe(10n);
		const kind = buildUndoKind([12n, 10n, 11n])!;
		expect(kind.case).toBe('undo');
		expect(kind.value).toEqual(create(UndoIntentSchema, { eventSeq: 10n }));
	});

	it('sends nothing for a card with no seq', () => {
		expect(undoSeq([])).toBeNull();
		expect(buildUndoKind([])).toBeNull();
	});

	it('names the ability, the source and each target once', () => {
		expect(undoQuestion('Longsword', 'Brannoch', ['Goblin', 'Orc', 'Goblin'])).toBe(
			'Undo Longsword by Brannoch on Goblin, Orc?'
		);
		expect(undoQuestion('Shield', 'Aria', [])).toBe('Undo Shield by Aria?');
	});
});

describe('set hit points', () => {
	it('sends current and temporary hit points for the token', () => {
		const kind = buildSetHitPointsKind('t1', 7, 2);
		expect(kind.case).toBe('setHitPoints');
		expect(kind.value).toEqual(create(SetHitPointsIntentSchema, { tokenId: 't1', hpCurrent: 7, hpTemp: 2 }));
	});

	it('accepts whole numbers from 0, with spaces', () => {
		expect(parseHp('7', '0')).toEqual({ ok: true, current: 7, temp: 0 });
		expect(parseHp(' 12 ', ' 3 ')).toEqual({ ok: true, current: 12, temp: 3 });
	});

	it('never accepts empty, non-numeric, negative or fractional input', () => {
		for (const bad of ['', ' ', 'x', '-1', '1.5', '1e2', '+3', '9999999']) {
			expect(parseHp(bad, '0').ok, `current ${bad}`).toBe(false);
		}
		// Temporary HP is only blank-is-zero when blank; anything else must be a number.
		for (const bad of ['x', '-1', '1.5', '1e2', '+3', '9999999']) {
			expect(parseHp('5', bad).ok, `temp ${bad}`).toBe(false);
		}
		expect(parseHp('', '0')).toMatchObject({ ok: false, reason: expect.stringMatching(/^Current HP/) });
		expect(parseHp('5', 'x')).toMatchObject({ ok: false, reason: expect.stringMatching(/^Temporary HP/) });
	});

	it('reads a blank temporary box as 0, so Set HP works without typing a 0', () => {
		expect(parseHp('7', '')).toEqual({ ok: true, current: 7, temp: 0 });
		expect(parseHp('7', '   ')).toEqual({ ok: true, current: 7, temp: 0 });
	});

	it('applies the server limits: temporary HP to 999, current HP to the maximum', () => {
		expect(MAX_TEMP_HP).toBe(999);
		expect(parseHp('5', '999')).toEqual({ ok: true, current: 5, temp: 999 });
		const tooMuchTemp = parseHp('5', '1000');
		expect(tooMuchTemp).toEqual({ ok: false, reason: 'Temporary HP: enter a whole number from 0 to 999.' });
		expect(parseHp('20', '0', 20)).toEqual({ ok: true, current: 20, temp: 0 });
		expect(parseHp('21', '0', 20)).toEqual({
			ok: false,
			reason: 'Current HP: enter a whole number from 0 to 20.'
		});
		// Without a known maximum the page cannot check it; the server does.
		expect(parseHp('500', '0').ok).toBe(true);
	});

	it('starts from the token numbers where the GM has them, and blank where not', () => {
		expect(hpPrefill(token({ hpCurrent: 4, hpTemp: 1 }))).toEqual({ current: '4', temp: '1' });
		expect(hpPrefill(token({ hpCurrent: 4 }))).toEqual({ current: '4', temp: '' });
		expect(hpPrefill(token())).toEqual({ current: '', temp: '' });
		expect(hpPrefill(undefined)).toEqual({ current: '', temp: '' });
	});
});

describe('halve', () => {
	it('gives back the damage that would not have been dealt', () => {
		// 14 damage dealt, 7 would have been dealt, so 7 comes back: 3 + 7 = 10.
		const h = halvePrefill(token({ hpCurrent: 3, hpMax: 20, hpTemp: 0 }), 14);
		expect(h).toMatchObject({ ok: true, current: 10, giveBack: 7, total: 14, temp: '0' });
		expect(h.ok && h.note).toBe('Gives back 7 of 14 damage. Check it and change it if needed.');
	});

	it('rounds the half down, so an odd total gives back the larger part', () => {
		// 7 damage: half is 3, so 4 comes back.
		expect(halvePrefill(token({ hpCurrent: 5, hpMax: 30 }), 7)).toMatchObject({ ok: true, current: 9, giveBack: 4 });
	});

	it('never goes above the maximum, and says what it really gives back', () => {
		const h = halvePrefill(token({ hpCurrent: 18, hpMax: 20 }), 14);
		expect(h).toMatchObject({ ok: true, current: 20, giveBack: 2, total: 14 });
	});

	it('still works when the maximum is known but the current HP is not', () => {
		// 9 damage: half is 4, so 5 comes back. The page cannot add it to a number it lacks.
		const h = halvePrefill(token({ hpMax: 20 }), 9);
		expect(h).toMatchObject({ ok: true, current: null, giveBack: 5, total: 9 });
		expect(h.ok && h.note).toContain('does not know the current HP: add 5 to it');
	});

	it('warns that the figure may be too high when the token is at 0 or has temporary HP', () => {
		const atZero = halvePrefill(token({ hpCurrent: 0, hpMax: 20 }), 14);
		expect(atZero.ok && atZero.note).toMatch(/at 0 HP.*may be too high/);
		const withTemp = halvePrefill(token({ hpCurrent: 5, hpMax: 20, hpTemp: 4 }), 14);
		expect(withTemp.ok && withTemp.note).toMatch(/temporary HP.*may be too high/);
		const both = halvePrefill(token({ hpCurrent: 0, hpMax: 20, hpTemp: 4 }), 14);
		expect(both.ok && both.note).toMatch(/at 0 HP/);
		expect(both.ok && both.note).toMatch(/temporary HP/);
		// A plain case has no warning, and the plain note stays exactly as it was.
		const plain = halvePrefill(token({ hpCurrent: 3, hpMax: 20, hpTemp: 0 }), 14);
		expect(plain.ok && plain.note).toBe('Gives back 7 of 14 damage. Check it and change it if needed.');
	});

	it('is off when the page does not know the token hit points', () => {
		for (const t of [undefined, token(), token({ hpCurrent: 3 }), token({ hpCurrent: 3, hpMax: 0 })]) {
			const h = halvePrefill(t, 10);
			expect(h.ok).toBe(false);
			expect(!h.ok && h.reason).toMatch(/needs this token/);
		}
	});

	it('is off when there is no damage to halve', () => {
		expect(halvePrefill(token({ hpCurrent: 3, hpMax: 20 }), null).ok).toBe(false);
		expect(halvePrefill(token({ hpCurrent: 3, hpMax: 20 }), 0).ok).toBe(false);
	});
});

describe('re-roll', () => {
	const use = { sourceTokenId: 't-src', abilityId: 'longsword', targetTokenIds: ['a', 'b'], mode: RollMode.ADVANTAGE };

	it('is off for a use this page did not send', () => {
		expect(rerollBlockedReason('never-sent')).toBe(REROLL_UNKNOWN);
		expect(rerollBlockedReason('')).toBe(REROLL_UNKNOWN);
		expect(rememberedUse('never-sent')).toBeNull();
	});

	it('remembers the source, ability, targets and mode of a use it sent', () => {
		rememberUse('i-1', use);
		expect(rerollBlockedReason('i-1')).toBe('');
		const again = buildUseAgainKind(rememberedUse('i-1')!);
		expect(again.case).toBe('useAbility');
		expect(again.value).toEqual(
			create(UseAbilityIntentSchema, {
				sourceTokenId: 't-src',
				abilityId: 'longsword',
				targetTokenIds: ['a', 'b'],
				mode: RollMode.ADVANTAGE
			})
		);
	});

	it('sends the same cast level again, so a re-roll spends the same slot (#210)', () => {
		rememberUse('i-3', { ...use, slotLevel: 2 });
		const again = buildUseAgainKind(rememberedUse('i-3')!);
		expect(again.case === 'useAbility' && again.value.slotLevel).toBe(2);
		rememberUse('i-4', use);
		const own = buildUseAgainKind(rememberedUse('i-4')!);
		expect(own.case === 'useAbility' && own.value.slotLevel).toBe(0);
	});

	it('keeps its own copy, so later changes to the list do not change it', () => {
		const targets = ['a'];
		rememberUse('i-2', { ...use, targetTokenIds: targets });
		targets.push('z');
		expect(rememberedUse('i-2')?.targetTokenIds).toEqual(['a']);
	});

	it('does not remember a use that was not sent', () => {
		rememberUse(null, use);
		expect(rememberedUse('null')).toBeNull();
	});

	it('sends nothing more when the undo was refused', () => {
		expect(rerollNext(true, false)).toBe('stop');
		expect(rerollNext(true, true)).toBe('stop');
	});

	it('waits until the server says the card is undone, then sends the use again', () => {
		expect(rerollNext(false, false)).toBe('wait');
		expect(rerollNext(false, true)).toBe('send_again');
	});
});

describe('the waiting note after an Undo', () => {
	it('goes away once the server has undone the card', () => {
		expect(noteAfterUndone(UNDO_WAITING_NOTE, true, false)).toBe('');
	});

	it('stays until the server answers, and during a Re-roll', () => {
		expect(noteAfterUndone(UNDO_WAITING_NOTE, false, false)).toBe(UNDO_WAITING_NOTE);
		expect(noteAfterUndone(UNDO_WAITING_NOTE, true, true)).toBe(UNDO_WAITING_NOTE);
	});

	it('leaves any other note alone', () => {
		const again = 'Rolled again. The new result is below.';
		expect(noteAfterUndone(again, true, false)).toBe(again);
	});
});
