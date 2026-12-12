import { create } from '@bufbuild/protobuf';
import { describe, expect, it } from 'vitest';
import {
	ActionCost,
	HealthState,
	ResourceSchema,
	Role,
	TargetShape,
	TokenResourceSchema,
	TokenSchema,
	type Token
} from '@tomeandtile/contracts';
import { applySnapshot } from '../net/state';
import { CHARACTER_FILES, loadAnvilCharacter, loadCharacter, loadPregenTable } from './fixtures';
import {
	abilityGroups,
	abilityView,
	actingTokenId,
	liveState,
	ordinal,
	parseSlotKey,
	sheetChoices,
	signed,
	spellSlotsView,
	statBlockView,
	targetLimit,
	type LiveState
} from './view';

// Every case starts from a parsed fixture (contracts/fixtures) and changes only the field it
// is about, so the tests use the same shapes the server sends.
const brannoch = () => loadCharacter('brannoch-vale-fighter');
const ilvaren = () => loadCharacter('ilvaren-quillfeather-wizard');
const ability = (c: ReturnType<typeof brannoch>, id: string) =>
	abilityView(c.abilities.find((a) => a.abilityId === id)!, c);
const live = (pools: [string, string, number, number][], spent: string[] = []): LiveState => ({
	resources: pools.map(([key, label, current, max]) => create(TokenResourceSchema, { key, label, current, max })),
	rechargeSpentIds: spent
});
const stat = (c: ReturnType<typeof brannoch>, label: string) =>
	statBlockView(c).stats.find((x) => x.label === label)?.value;

describe('fixtures', () => {
	it('all five pregens parse and show a stat block and abilities', () => {
		expect(CHARACTER_FILES).toHaveLength(5);
		for (const file of CHARACTER_FILES) {
			const c = loadCharacter(file);
			const block = statBlockView(c);
			expect(block.name).not.toBe('Unknown');
			expect(block.scores).toHaveLength(6);
			expect(abilityGroups(c).flatMap((g) => g.abilities)).toHaveLength(c.abilities.length);
		}
	});
});

describe('statBlockView', () => {
	it('shows the numbers exactly as sent, with no modifiers worked out', () => {
		const b = statBlockView(brannoch());
		expect(b.name).toBe('Brannoch Vale');
		expect(b.stats).toContainEqual({ label: 'Hit points', value: '28 of 28' });
		expect(b.stats).toContainEqual({ label: 'Armor class', value: '19' });
		expect(b.stats).toContainEqual({ label: 'Speed', value: '30 ft' });
		expect(b.stats).toContainEqual({ label: 'Initiative', value: '+2' });
		expect(b.stats).toContainEqual({ label: 'Proficiency', value: '+2' });
		expect(b.scores).toEqual([
			{ label: 'STR', value: '17' },
			{ label: 'DEX', value: '14' },
			{ label: 'CON', value: '14' },
			{ label: 'INT', value: '10' },
			{ label: 'WIS', value: '12' },
			{ label: 'CHA', value: '8' }
		]);
		expect(b.lists).toContainEqual({ label: 'Saving throws', value: 'Strength, Constitution' });
	});

	it('shows passive Perception as sent, and unknown when it was not stated', () => {
		expect(stat(brannoch(), 'Passive Perception')).toBe('13');
		const c = brannoch();
		c.passivePerception = 0;
		expect(stat(c, 'Passive Perception')).toBe('Unknown');
	});

	it('shows temporary hit points when there are some', () => {
		const c = brannoch();
		c.hpTemp = 3;
		expect(stat(c, 'Hit points')).toBe('28 of 28 (+3 temporary)');
	});

	it('shows unknown, never zero, for each value the server did not send', () => {
		const hp = brannoch();
		hp.hpMax = 0;
		expect(stat(hp, 'Hit points')).toBe('Unknown');
		const ac = brannoch();
		ac.armorClass = 0;
		expect(stat(ac, 'Armor class')).toBe('Unknown');
		const prof = brannoch();
		prof.proficiencyBonus = 0;
		expect(stat(prof, 'Proficiency')).toBe('Unknown');
		const name = brannoch();
		name.name = '  ';
		expect(statBlockView(name).name).toBe('Unknown');
		const none = brannoch();
		none.scores = undefined;
		expect(statBlockView(none).scores).toBeNull();
	});

	it('shows an ability score of zero as unknown', () => {
		const c = brannoch();
		c.scores!.dexterity = 0;
		const scores = statBlockView(c).scores!;
		expect(scores[0].value).toBe('17');
		expect(scores[1].value).toBe('Unknown');
	});

	it('lists the live pools as current of max when it has them', () => {
		const block = statBlockView(brannoch(), undefined, live([['second_wind', 'Second Wind', 1, 2]]));
		expect(block.resources).toContainEqual({ label: 'Second Wind', value: '1 of 2' });
		expect(block.resourcesLive).toBe(true);
	});

	it('shows only the stat block maximums, never a live-looking count, without live pools', () => {
		const block = statBlockView(brannoch());
		expect(block.resources).toContainEqual({ label: 'Second Wind', value: 'up to 2' });
		expect(block.resourcesLive).toBe(false);
		expect(JSON.stringify(block.resources)).not.toMatch(/ of /);
	});

	it('keeps text from the server as plain text', () => {
		const c = brannoch();
		c.name = '<img src=x onerror=alert(1)>';
		c.summary = '<b>hi</b>';
		const b = statBlockView(c);
		expect(b.name).toBe('<img src=x onerror=alert(1)>');
		expect(b.summary).toBe('<b>hi</b>');
	});

	it('signs numbers', () => {
		expect(signed(3)).toBe('+3');
		expect(signed(0)).toBe('+0');
		expect(signed(-1)).toBe('-1');
	});
});

describe('abilities', () => {
	it('are grouped by action cost in a fixed order, keeping the server order inside a group', () => {
		const groups = abilityGroups(brannoch());
		expect(groups.map((g) => g.label)).toEqual(expect.arrayContaining(['Actions', 'Bonus actions']));
		const actions = groups.find((g) => g.cost === ActionCost.ACTION)!;
		expect(actions.abilities.map((a) => a.abilityId).slice(0, 2)).toEqual(['longsword', 'longbow']);
		const order = groups.map((g) => g.cost);
		expect(order).toEqual([...order].sort((a, b) => (a || 99) - (b || 99)));
	});

	it('show range, the step lines as sent, and a usable kind for an attack', () => {
		const c = brannoch();
		const sword = ability(c, 'longsword');
		expect(sword.kind).toBe('usable');
		expect(sword.rangeText).toBe('5 ft');
		expect(sword.stepLines).toEqual(['Attack +5 to hit, damage 1d8+3 slashing']);
		expect(sword.attackSteps).toBe(1);
		expect(sword.maxTargets).toBe(1);
		expect(ability(c, 'longbow').rangeText).toBe('150/600 ft');
	});

	it('show how many targets an ability takes', () => {
		const c = brannoch();
		expect(ability(c, 'longsword').targetText).toBe('Up to 1 target');
		expect(ability(c, 'second-wind').targetText).toBe('');
		const sword = c.abilities.find((a) => a.abilityId === 'longsword')!;
		sword.targeting!.maxTargets = 3;
		expect(abilityView(sword, c).targetText).toBe('Up to 3 targets');
		sword.targeting!.maxTargets = 0;
		expect(abilityView(sword, c).targetText).toBe('');
	});

	it('show a multi-attack as one target per attack', () => {
		const c = brannoch();
		const sword = c.abilities.find((a) => a.abilityId === 'longsword')!;
		sword.steps = [sword.steps[0], sword.steps[0]];
		const v = abilityView(sword, c);
		expect(v.attackSteps).toBe(2);
		expect(v.targetText).toBe('2 attacks, one target each');
	});

	it('show the resource and what is left on the token', () => {
		const c = brannoch();
		const l = live([['second_wind', 'Second Wind', 1, 2]]);
		expect(abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l).resourceText).toBe(
			'Uses 1 Second Wind (1 of 2 left)'
		);
		expect(ability(c, 'second-wind').rangeText).toBe('Self');
		expect(ability(c, 'longsword').resourceText).toBe('');
	});

	it('call the stat block count a maximum, not what is left, without live pools', () => {
		expect(ability(brannoch(), 'second-wind').resourceText).toBe('Uses 1 Second Wind (stat block maximum 2)');
	});

	it('say the amount left is unknown when the named resource is not on the sheet', () => {
		const c = brannoch();
		c.resources = c.resources.filter((r) => r.key !== 'second_wind');
		expect(c.abilities.find((a) => a.abilityId === 'second-wind')!.resourceKey).not.toBe('');
		expect(ability(c, 'second-wind').resourceText).toMatch(/^Uses 1 \(amount left unknown\)$/);
	});

	it('treat a passive ability and one with no steps as plain text, not clickable', () => {
		const c = brannoch();
		c.abilities.find((a) => a.abilityId === 'longsword')!.cost = ActionCost.PASSIVE;
		c.abilities.find((a) => a.abilityId === 'longbow')!.steps = [];
		expect(ability(c, 'longsword').kind).toBe('passive');
		expect(ability(c, 'longbow').kind).toBe('no_steps');
	});

	it('show an area ability disabled, with a note that areas come later', () => {
		const c = ilvaren();
		const v = ability(c, 'burning-hands');
		expect(v.kind).toBe('area');
		expect(v.note).toBe('Area abilities come later.');
		expect(v.rangeText).toBe('15 ft cone');
		expect(v.stepLines[0]).toContain('3d6 fire');
	});

	it('include the range of an area ability when the server sends one', () => {
		const c = ilvaren();
		const spell = c.abilities.find((a) => a.abilityId === 'burning-hands')!;
		spell.targeting!.shape = TargetShape.SPHERE;
		spell.targeting!.rangeFeet = 150;
		spell.targeting!.sizeFeet = 20;
		expect(abilityView(spell, c).rangeText).toBe('150 ft, 20 ft sphere');
		spell.targeting!.sizeFeet = 0;
		expect(abilityView(spell, c).rangeText).toBe('150 ft, sphere');
	});
});

describe('sheetChoices', () => {
	const table = () => applySnapshot(loadPregenTable());
	const asPlayer = () => ({ ...table(), userId: 'mock-player', role: Role.PLAYER });
	const copyOf = (t: Token, over: Partial<Token>): Token => ({ ...t, ...over });

	it('gives mock-player all five pregens, each with its token', () => {
		const choices = sheetChoices(asPlayer());
		expect(choices).toHaveLength(5);
		expect(choices.map((c) => c.name)).toContain('Brannoch Vale');
		const b = choices.find((c) => c.creatureId === 'creature-brannoch')!;
		expect(b.sourceTokenId).toBe('token-brannoch');
		expect(b.tokens).toEqual([{ tokenId: 'token-brannoch', name: expect.any(String) }]);
	});

	it('gives a player nothing they neither own nor control', () => {
		expect(sheetChoices({ ...table(), userId: 'someone-else', role: Role.PLAYER })).toEqual([]);
	});

	it('gives the GM every creature the server sent', () => {
		expect(sheetChoices({ ...table(), userId: 'mock-gm', role: Role.GM }).length).toBeGreaterThanOrEqual(6);
	});

	it('includes an owned creature that has no token yet, with no source token', () => {
		const state = asPlayer();
		const mine = state.creatures['creature-brannoch'];
		mine.ownerUserId = 'mock-player';
		const choice = sheetChoices({ ...state, tokens: {} }).find((c) => c.creatureId === mine.creatureId)!;
		expect(choice.tokens).toEqual([]);
		expect(choice.sourceTokenId).toBeNull();
	});

	it('uses only tokens on the active map', () => {
		const state = asPlayer();
		const original = state.tokens['token-brannoch'];
		const elsewhere = copyOf(original, { tokenId: 'token-brannoch-elsewhere', sceneId: 'scene-other' });
		const tokens = { ...state.tokens, [elsewhere.tokenId]: elsewhere };
		const choice = sheetChoices({ ...state, tokens }).find((c) => c.creatureId === 'creature-brannoch')!;
		expect(choice.tokens.map((t) => t.tokenId)).toEqual(['token-brannoch']);
		expect(choice.sourceTokenId).toBe('token-brannoch');
	});

	it('has no acting token when the only one is on another map', () => {
		const state = asPlayer();
		const moved = copyOf(state.tokens['token-brannoch'], { sceneId: 'scene-other' });
		const choice = sheetChoices({ ...state, tokens: { ...state.tokens, 'token-brannoch': moved } }).find(
			(c) => c.creatureId === 'creature-brannoch'
		)!;
		expect(choice.tokens).toEqual([]);
		expect(choice.sourceTokenId).toBeNull();
	});

	it('prefers the tokens the viewer controls over ones that are only linked', () => {
		const state = asPlayer();
		const linkedOnly = copyOf(state.tokens['token-brannoch'], { tokenId: 'token-brannoch-npc', controllerUserIds: [] });
		const tokens = { ...state.tokens, [linkedOnly.tokenId]: linkedOnly };
		const choice = sheetChoices({ ...state, tokens }).find((c) => c.creatureId === 'creature-brannoch')!;
		expect(choice.tokens.map((t) => t.tokenId)).toEqual(['token-brannoch']);
	});

	it('does not pick one when several tokens could act; the person chooses', () => {
		const state = asPlayer();
		const second = copyOf(state.tokens['token-brannoch'], { tokenId: 'token-brannoch-2', name: 'Brannoch (2)' });
		const tokens = { ...state.tokens, [second.tokenId]: second };
		const choice = sheetChoices({ ...state, tokens }).find((c) => c.creatureId === 'creature-brannoch')!;
		expect(choice.tokens).toHaveLength(2);
		expect(choice.sourceTokenId).toBeNull();
		expect(actingTokenId(choice, '')).toBeNull();
		expect(actingTokenId(choice, 'token-brannoch-2')).toBe('token-brannoch-2');
		expect(actingTokenId(choice, 'not-a-token')).toBeNull();
	});

	it('acts with the only token without being asked', () => {
		const choice = sheetChoices(asPlayer()).find((c) => c.creatureId === 'creature-brannoch')!;
		expect(actingTokenId(choice, '')).toBe('token-brannoch');
	});
});

describe('statBlockView hit points and health from the token', () => {
	const stat = (b: ReturnType<typeof statBlockView>, label: string) =>
		b.stats.find((x) => x.label === label)?.value;

	it('shows the token numbers and state, and the token wins over the creature', () => {
		const c = brannoch();
		const t = { healthState: HealthState.BLOODIED, hpCurrent: 3, hpMax: 20, hpTemp: 2 };
		const b = statBlockView(c, t);
		expect(stat(b, 'Hit points')).toBe('3 of 20 (+2 temporary)');
		expect(stat(b, 'Health')).toBe('Bloodied');
	});

	it('shows Unknown, not 0, when the token has a state but no numbers', () => {
		const b = statBlockView(brannoch(), { healthState: HealthState.HEALTHY });
		expect(stat(b, 'Hit points')).toBe('Unknown');
		expect(stat(b, 'Health')).toBe('Healthy');
	});

	it('shows the creature numbers and unknown health when there is no token', () => {
		const b = statBlockView(brannoch());
		expect(stat(b, 'Hit points')).not.toBe('Unknown');
		expect(stat(b, 'Health')).toBe('Health unknown');
	});
});

describe('live pools and recharge from the token', () => {
	const gm = { userId: 'gm1', isGm: true };
	const tokenWith = (over: Parameters<typeof create<typeof TokenSchema>>[1] = {}) =>
		create(TokenSchema, {
			tokenId: 'g1',
			controllerUserIds: [],
			resources: [create(TokenResourceSchema, { key: 'second_wind', label: 'Second Wind', current: 0, max: 2 })],
			rechargeSpentAbilityIds: ['second-wind'],
			...over
		});

	it('shows a count that differs from the template, because the token is what changes in play', () => {
		const c = brannoch();
		const l = liveState(tokenWith(), c, gm)!;
		expect(statBlockView(c, undefined, l).resources).toContainEqual({ label: 'Second Wind', value: '0 of 2' });
		expect(abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l).resourceText).toBe(
			'Uses 1 Second Wind (0 of 2 left)'
		);
	});

	it('shows two tokens of one creature with their own pools and recharge', () => {
		const c = brannoch();
		const first = liveState(tokenWith(), c, gm)!;
		const second = liveState(
			tokenWith({
				tokenId: 'g2',
				resources: [create(TokenResourceSchema, { key: 'second_wind', label: 'Second Wind', current: 2, max: 2 })],
				rechargeSpentAbilityIds: []
			}),
			c,
			gm
		)!;
		const sw = (l: LiveState) => abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l);
		expect(sw(first).resourceText).toContain('0 of 2');
		expect(sw(second).resourceText).toContain('2 of 2');
		expect(sw(first).recharging).toBe(true);
		expect(sw(second).recharging).toBe(false);
	});

	it('takes "recharging" from the token, not from the creature template', () => {
		const c = brannoch();
		c.abilities.find((a) => a.abilityId === 'second-wind')!.rechargeSpent = true;
		expect(ability(c, 'second-wind').recharging).toBe(false);
		const l = liveState(tokenWith({ rechargeSpentAbilityIds: [] }), c, gm)!;
		expect(abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l).recharging).toBe(false);
	});

	it('shows only the spent abilities of this token as recharging', () => {
		const c = brannoch();
		const l = liveState(tokenWith({ rechargeSpentAbilityIds: ['longsword'] }), c, gm)!;
		expect(abilityView(c.abilities.find((a) => a.abilityId === 'longsword')!, c, l).recharging).toBe(true);
		expect(abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l).recharging).toBe(false);
	});

	it('is live for a controller of the token and for the GM', () => {
		const c = brannoch();
		expect(liveState(tokenWith({ controllerUserIds: ['u1'] }), c, { userId: 'u1', isGm: false })).toBeDefined();
		expect(liveState(tokenWith(), c, gm)).toBeDefined();
	});

	it('is not live for a viewer who does not control the token', () => {
		const c = brannoch();
		expect(liveState(tokenWith({ controllerUserIds: ['u1'] }), c, { userId: 'u2', isGm: false })).toBeUndefined();
		expect(liveState(tokenWith(), c, { userId: '', isGm: false })).toBeUndefined();
	});

	it('is not live without a token', () => {
		expect(liveState(undefined, brannoch(), gm)).toBeUndefined();
	});

	it('shows no pools but still the recharge marks when the creature has pools and the token sent none', () => {
		const c = brannoch();
		const l = liveState(tokenWith({ resources: [] }), c, gm)!;
		expect(l.resources).toBeUndefined();
		expect(l.rechargeSpentIds).toEqual(['second-wind']);
		const block = statBlockView(c, undefined, l);
		expect(block.resourcesLive).toBe(false);
		expect(block.resources).toContainEqual({ label: 'Second Wind', value: 'up to 2' });
		const sw = abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l);
		expect(sw.resourceText).toBe('Uses 1 Second Wind (stat block maximum 2)');
		expect(sw.recharging).toBe(true);
	});

	it('is live with no pools at all when the creature has none (recharge still shows)', () => {
		const c = brannoch();
		c.resources = [];
		const l = liveState(tokenWith({ resources: [] }), c, gm);
		expect(l).toBeDefined();
		expect(l!.rechargeSpentIds).toEqual(['second-wind']);
		expect(l!.resources).toEqual([]);
	});

	it('says the amount is unknown when the token lacks a pool the ability names', () => {
		const c = brannoch();
		const l = liveState(tokenWith({ resources: [create(TokenResourceSchema, { key: 'other', label: 'Other', current: 1, max: 1 })] }), c, gm)!;
		expect(abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l).resourceText).toBe(
			'Uses 1 Second Wind (amount left unknown)'
		);
	});

	it('hides recharging from a viewer who cannot see the token state', () => {
		const c = brannoch();
		expect(ability(c, 'second-wind').recharging).toBe(false);
	});
});

describe('spell slots (#211)', () => {
	const pool = (key: string, label: string, max: number, current = max) =>
		create(ResourceSchema, { key, label, current, max });
	const pools = (...p: [string, string, number, number?][]) => p.map(([k, l, m, c]) => pool(k, l, m, c));
	const names = (chips: ReturnType<typeof spellSlotsView>) => chips.map((c) => c.name);

	it('reads a slot from its key, and nothing else', () => {
		expect(parseSlotKey('spell_slot_1')).toEqual({ level: 1, pact: false });
		expect(parseSlotKey('spell_slot_9')).toEqual({ level: 9, pact: false });
		expect(parseSlotKey('pact_slot_2')).toEqual({ level: 2, pact: true });
		for (const key of ['second_wind', 'spell_slot_0', 'spell_slot_10', 'spell_slot_', 'xspell_slot_1', 'spell_slot_1x', 'Spell_Slot_1', 'pact_slot', 'rage', '']) {
			expect(parseSlotKey(key)).toBeNull();
		}
	});

	it('names levels the way people say them', () => {
		expect([1, 2, 3, 4, 8, 9, 11, 12, 13, 21, 22].map(ordinal)).toEqual([
			'1st', '2nd', '3rd', '4th', '8th', '9th', '11th', '12th', '13th', '21st', '22nd'
		]);
	});

	it("shows Ilvaren's slots live, lowest level first, with pips filled first", () => {
		const c = ilvaren();
		const l = live([
			['spell_slot_2', '2nd-level spell slots', 1, 2],
			['spell_slot_1', '1st-level spell slots', 3, 4]
		]);
		const chips = spellSlotsView(c, l);
		expect(names(chips)).toEqual(['1st', '2nd']);
		expect(chips[0]).toMatchObject({ live: true, current: 3, max: 4, text: '1st-level slots: 3 of 4 left' });
		expect(chips[0].pips).toEqual([true, true, true, false]);
		expect(chips[1].pips).toEqual([true, false]);
	});

	it('goes by the key, not the label: three different labels for the same levels', () => {
		const labels = [
			['spell_slot_1', '1st-level slots'],
			['spell_slot_1', 'Level 1 Slots'],
			['spell_slot_1', 'Whatever the importer wrote']
		] as const;
		for (const [key, label] of labels) {
			const chips = spellSlotsView({ resources: [] }, live([[key, label, 4, 4]]));
			expect(names(chips)).toEqual(['1st']);
			expect(chips[0].text).toBe('1st-level slots: 4 of 4 left');
		}
		// A label that says "slots" on a key that is not a slot is not a slot.
		expect(spellSlotsView({ resources: [] }, live([['rage', 'Spell slots', 3, 3]]))).toEqual([]);
	});

	it('marks pact slots, and puts a spell level before a pact level of the same number', () => {
		const chips = spellSlotsView(
			ilvaren(),
			live([
				['pact_slot_2', 'Pact Magic (2nd level)', 1, 2],
				['spell_slot_2', '2nd-level spell slots', 2, 2],
				['spell_slot_1', '1st-level spell slots', 4, 4]
			])
		);
		expect(names(chips)).toEqual(['1st', '2nd', '2nd, pact']);
		expect(chips[2]).toMatchObject({ pact: true, current: 1, max: 2, text: '2nd-level pact slots: 1 of 2 left' });
	});

	it('shows no row for a character without slots, and ignores other pools', () => {
		const c = brannoch();
		expect(spellSlotsView(c)).toEqual([]);
		expect(spellSlotsView(c, live([['second_wind', 'Second Wind', 1, 2], ['action_surge', 'Action Surge', 1, 1]]))).toEqual([]);
		expect(spellSlotsView({ resources: [] }, live([]))).toEqual([]);
	});

	it('keeps a level with none left, all hollow, and leaves out a level with no slots at all', () => {
		const chips = spellSlotsView(
			ilvaren(),
			live([
				['spell_slot_1', '1st', 0, 4],
				['spell_slot_2', '2nd', 0, 0]
			])
		);
		expect(names(chips)).toEqual(['1st']);
		expect(chips[0]).toMatchObject({ current: 0, max: 4, text: '1st-level slots: 0 of 4 left' });
		expect(chips[0].pips).toEqual([false, false, false, false]);
	});

	it('does not draw a count outside 0..max, or an endless row of pips', () => {
		const chips = spellSlotsView(
			ilvaren(),
			live([
				['spell_slot_1', '1st', 9, 4],
				['spell_slot_2', '2nd', -3, 2],
				['spell_slot_3', '3rd', 1, 40]
			])
		);
		expect(chips.map((c) => c.current)).toEqual([4, 0, 1]);
		expect(chips[2].pips).toEqual([]);
		expect(chips[2].text).toBe('3rd-level slots: 1 of 40 left');
	});

	it('shows only "up to" the stat block maximum, and no pips, without live pools', () => {
		const chips = spellSlotsView(ilvaren());
		expect(names(chips)).toEqual(['1st', '2nd']);
		for (const chip of chips) {
			expect(chip.live).toBe(false);
			expect(chip.pips).toEqual([]);
		}
		expect(chips[0].text).toBe('1st-level slots: up to 4');
	});

	it('uses the token pools when they are there, not the stat block', () => {
		const c = ilvaren();
		const liveChips = spellSlotsView(c, live([['spell_slot_1', '1st', 1, 4]]));
		expect(names(liveChips)).toEqual(['1st']);
		expect(liveChips[0].current).toBe(1);
	});

	it('takes the slots out of the Resources line, and keeps the other pools', () => {
		const c = ilvaren();
		c.resources = [...c.resources, pool('arcane_recovery', 'Arcane Recovery', 1)];
		const l = live([
			['spell_slot_1', '1st-level spell slots', 3, 4],
			['arcane_recovery', 'Arcane Recovery', 1, 1]
		]);
		expect(statBlockView(c, undefined, l).resources).toEqual([{ label: 'Arcane Recovery', value: '1 of 1' }]);
		expect(statBlockView(c).resources).toEqual([{ label: 'Arcane Recovery', value: 'up to 1' }]);
		const noOther = ilvaren();
		expect(statBlockView(noOther).resources).toEqual([]);
	});

	it('writes the info line from the key: "Uses a 1st-level slot (3 of 4 left)"', () => {
		const c = ilvaren();
		const l = live([['spell_slot_1', '1st-level spell slots', 3, 4], ['spell_slot_2', '2nd-level spell slots', 1, 2]]);
		const view = (id: string, lv?: LiveState) => abilityView(c.abilities.find((a) => a.abilityId === id)!, c, lv);
		expect(view('magic-missile', l).resourceText).toBe('Uses a 1st-level slot (3 of 4 left)');
		expect(view('scorching-ray', l).resourceText).toBe('Uses a 2nd-level slot (1 of 2 left)');
		expect(view('magic-missile').resourceText).toBe('Uses a 1st-level slot (stat block maximum 4)');
	});

	it('says the amount is unknown when the token has no pool for the slot', () => {
		const c = ilvaren();
		const l = live([['spell_slot_2', '2nd', 1, 2]]);
		const v = abilityView(c.abilities.find((a) => a.abilityId === 'magic-missile')!, c, l);
		expect(v.resourceText).toBe('Uses a 1st-level slot (amount left unknown)');
		expect(v.spendText).toBe('Spends a 1st-level slot.');
	});

	it('says "a pact slot", "an 8th-level slot" and "2 slots" correctly', () => {
		const c = ilvaren();
		const ab = c.abilities.find((a) => a.abilityId === 'scorching-ray')!;
		const asking = (key: string, amount: number, pools: [string, string, number, number][]) => {
			ab.resourceKey = key;
			ab.resourceAmount = amount;
			return abilityView(ab, c, live(pools));
		};
		expect(asking('pact_slot_2', 1, [['pact_slot_2', 'Pact', 1, 2]]).resourceText).toBe('Uses a 2nd-level pact slot (1 of 2 left)');
		expect(asking('spell_slot_8', 1, [['spell_slot_8', '8th', 1, 1]]).resourceText).toBe('Uses an 8th-level slot (1 of 1 left)');
		expect(asking('spell_slot_2', 2, [['spell_slot_2', '2nd', 2, 2]]).resourceText).toBe('Uses 2 2nd-level slots (2 of 2 left)');
		// An amount that was not stated is one slot.
		expect(asking('spell_slot_2', 0, [['spell_slot_2', '2nd', 2, 2]]).resourceText).toBe('Uses a 2nd-level slot (2 of 2 left)');
	});

	it('tells the targeting box what the spell spends and what is left', () => {
		const c = ilvaren();
		const l = live([['spell_slot_1', '1st', 3, 4], ['spell_slot_2', '2nd', 1, 2]]);
		const view = (id: string, lv?: LiveState) => abilityView(c.abilities.find((a) => a.abilityId === id)!, c, lv);
		expect(view('magic-missile', l).spendText).toBe('Spends a 1st-level slot (3 of 4 left).');
		// Without live pools the count is not known, so none is given.
		expect(view('magic-missile').spendText).toBe('Spends a 1st-level slot.');
		// A spell that costs no slot says nothing.
		const wizard = ilvaren();
		const cantrip = wizard.abilities.find((a) => a.resourceKey === '');
		if (cantrip) expect(abilityView(cantrip, wizard, l).spendText).toBe('');
	});

	it('says nothing about slots for a pool that is not a slot', () => {
		const c = brannoch();
		const l = live([['second_wind', 'Second Wind', 1, 2]]);
		const v = abilityView(c.abilities.find((a) => a.abilityId === 'second-wind')!, c, l);
		expect(v.spendText).toBe('');
		expect(v.resourceText).toBe('Uses 1 Second Wind (1 of 2 left)');
	});

	it('does not show live slots to a viewer who may not see the token state', () => {
		const c = ilvaren();
		const token = create(TokenSchema, {
			tokenId: 't',
			creatureId: 'c',
			controllerUserIds: ['someone-else'],
			resources: [create(TokenResourceSchema, { key: 'spell_slot_1', label: '1st', current: 1, max: 4 })]
		});
		const stranger = liveState(token, c, { userId: 'me', isGm: false });
		expect(stranger).toBeUndefined();
		const chips = spellSlotsView(c, stranger);
		expect(chips.every((x) => !x.live && x.pips.length === 0)).toBe(true);
		const owner = liveState(token, c, { userId: 'someone-else', isGm: false });
		expect(spellSlotsView(c, owner)[0]).toMatchObject({ live: true, current: 1, max: 4 });
	});
});

describe('target limits and cast levels (#210, ADR 0020)', () => {
	// Mordecai's Anvil export, with the spell levels the data PR of #210 adds.
	const mordecai = () => {
		const c = loadAnvilCharacter('mordecai-ash-warlock-3');
		const set = (id: string, spellLevel: number, extra: number) => {
			const a = c.abilities.find((x) => x.abilityId === id)!;
			a.spellLevel = spellLevel;
			a.targeting!.extraTargetsPerSlotLevel = extra;
		};
		set('spell-hold-person', 2, 1);
		set('spell-charm-person', 1, 1);
		return c;
	};
	const pact = live([['pact_slot_2', 'Pact Magic (2nd level)', 2, 2]]);
	const view = (c: ReturnType<typeof mordecai>, id: string, lv?: LiveState) =>
		abilityView(c.abilities.find((a) => a.abilityId === id)!, c, lv);

	it('reads the spell level, the extra targets per level and the own level', () => {
		const v = view(mordecai(), 'spell-hold-person', pact);
		expect(v).toMatchObject({ spellLevel: 2, extraTargetsPerSlotLevel: 1, ownLevel: 2, maxTargets: 1 });
		expect(v.castLevels).toEqual([2]);
		expect(targetLimit(v, v.ownLevel)).toBe(1);
		expect(v.targetText).toBe('Up to 1 target');
	});

	it('Charm Person cast from pact_slot_2 allows 2 targets', () => {
		const v = view(mordecai(), 'spell-charm-person', pact);
		expect(v.ownLevel).toBe(2);
		expect(targetLimit(v, v.ownLevel)).toBe(2);
		expect(v.targetText).toBe('Up to 2 targets');
		// Only 2nd-level slots: one usable level, so no choice.
		expect(v.castLevels).toEqual([2]);
		expect(v.levelChoices).toEqual([]);
	});

	it('works the limit out as the server does', () => {
		const base = { shape: TargetShape.CREATURES, attackSteps: 1, maxTargets: 1, spellLevel: 1, extraTargetsPerSlotLevel: 1 };
		expect(targetLimit(base, 1)).toBe(1);
		expect(targetLimit(base, 3)).toBe(3);
		expect(targetLimit({ ...base, extraTargetsPerSlotLevel: 0 }, 3)).toBe(1);
		expect(targetLimit({ ...base, shape: TargetShape.UNSPECIFIED }, 2)).toBe(2);
		// Not a levelled spell: max_targets, whatever the level.
		expect(targetLimit({ ...base, spellLevel: 0 }, 0)).toBe(1);
		// A multiattack, an area, a self ability or no max_targets: no limit known.
		expect(targetLimit({ ...base, attackSteps: 3 }, 2)).toBe(0);
		expect(targetLimit({ ...base, shape: TargetShape.SPHERE }, 2)).toBe(0);
		expect(targetLimit({ ...base, shape: TargetShape.SELF }, 2)).toBe(0);
		expect(targetLimit({ ...base, maxTargets: 0 }, 2)).toBe(0);
	});

	describe('a 1st-level spell with +1 target per level, on a token with 1st- and 2nd-level slots', () => {
		const wizard = () => {
			const c = ilvaren();
			const a = c.abilities.find((x) => x.abilityId === 'magic-missile')!;
			a.spellLevel = 1;
			a.targeting!.maxTargets = 1;
			a.targeting!.extraTargetsPerSlotLevel = 1;
			return { c, a };
		};
		const slots = live([['spell_slot_1', '1st', 3, 4], ['spell_slot_2', '2nd', 1, 2], ['spell_slot_3', '3rd', 0, 2]]);

		it('can be cast at 1st or 2nd level (a spent level is left out), starting at 1st', () => {
			const { c, a } = wizard();
			const v = abilityView(a, c, slots);
			expect(v.ownLevel).toBe(1);
			expect(v.castLevels).toEqual([1, 2]);
			expect(v.levelChoices).toEqual([
				{ level: 1, spendText: 'Spends a 1st-level slot (3 of 4 left).' },
				{ level: 2, spendText: 'Spends a 2nd-level slot (1 of 2 left).' }
			]);
			expect(targetLimit(v, 2)).toBe(2);
		});

		it('offers no choice when a higher level adds no targets', () => {
			const { c, a } = wizard();
			a.targeting!.extraTargetsPerSlotLevel = 0;
			const v = abilityView(a, c, slots);
			expect(v.castLevels).toEqual([1, 2]);
			expect(v.levelChoices).toEqual([]);
		});

		it('offers no choice for a spell below the usable levels, or without live pools', () => {
			const { c, a } = wizard();
			a.spellLevel = 2;
			a.resourceKey = 'spell_slot_2';
			expect(abilityView(a, c, slots).castLevels).toEqual([2]);
			expect(abilityView(a, c, slots).levelChoices).toEqual([]);
			const w = wizard();
			expect(abilityView(w.a, w.c).castLevels).toEqual([]);
			expect(abilityView(w.a, w.c).levelChoices).toEqual([]);
		});

		it('spends the pact slot of a level when there is no spell slot of it', () => {
			const { c, a } = wizard();
			const v = abilityView(a, c, live([['spell_slot_1', '1st', 1, 4], ['pact_slot_2', 'Pact', 2, 2]]));
			expect(v.levelChoices.map((x) => x.spendText)).toEqual([
				'Spends a 1st-level slot (1 of 4 left).',
				'Spends a 2nd-level pact slot (2 of 2 left).'
			]);
		});

		it('leaves a spell with no spell level alone (Magic Missile as shipped)', () => {
			const c = ilvaren();
			const v = abilityView(c.abilities.find((x) => x.abilityId === 'magic-missile')!, c, slots);
			expect(v.spellLevel).toBe(0);
			expect(v.ownLevel).toBe(0);
			expect(v.castLevels).toEqual([]);
			expect(v.levelChoices).toEqual([]);
		});
	});
});
