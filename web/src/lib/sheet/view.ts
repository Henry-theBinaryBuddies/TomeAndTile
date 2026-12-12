// What the character sheet shows, built from the server's `Creature`. The UI never
// computes a modifier, a total or a bonus (ADR 0005, ADR 0006): every number here is
// exactly what the server sent, laid out for reading. Where the contract cannot say a
// value was left out (a plain number has no "unset"), zero is shown as unknown only for
// values that can never really be zero: armor class, maximum hit points, proficiency
// bonus and ability scores.
import {
	AbilityScore,
	ActionCost,
	DamageType,
	Role,
	TargetShape,
	type Ability,
	type Creature,
	type EffectStep,
	type Token
} from '@tomeandtile/contracts';
import { healthView, type HealthInfo } from '../health';

const UNKNOWN = 'Unknown';

export function signed(n: number): string {
	return n < 0 ? `-${Math.abs(n)}` : `+${n}`;
}

function title(word: string): string {
	return word.charAt(0).toUpperCase() + word.slice(1).toLowerCase();
}

function damageTypeWord(type: DamageType): string {
	return type === DamageType.UNSPECIFIED ? '' : (DamageType[type] ?? '').toLowerCase();
}

function abilityScoreWord(score: AbilityScore): string {
	return score === AbilityScore.UNSPECIFIED ? UNKNOWN : title(AbilityScore[score] ?? UNKNOWN);
}

// ---- who the sheet belongs to ----

export interface ActingToken {
	tokenId: string;
	name: string;
}

export interface SheetChoice {
	creatureId: string;
	name: string;
	/**
	 * The tokens on the active map that could act for this creature: the ones the viewer
	 * controls if there are any, otherwise the ones linked to it. Usually one.
	 */
	tokens: ActingToken[];
	/** The token that acts for this creature when there is exactly one; null if none or several. */
	sourceTokenId: string | null;
}

/** The token that acts: the only one, or the one the person chose from several. Never a guess. */
export function actingTokenId(choice: SheetChoice, chosenTokenId: string): string | null {
	if (choice.tokens.length === 1) return choice.tokens[0].tokenId;
	return choice.tokens.find((t) => t.tokenId === chosenTokenId)?.tokenId ?? null;
}

/**
 * The creatures this viewer can use: the ones they own, the ones with a token they control,
 * and for the GM every creature the server sent. Which sheets reach the viewer at all is the
 * server's decision; this only picks among them.
 */
export function sheetChoices(state: {
	userId: string;
	role: Role;
	/** The scene on the map now; '' if unknown, which counts every token. */
	activeSceneId?: string;
	creatures: Readonly<Record<string, Creature>>;
	tokens: Readonly<Record<string, Token>>;
}): SheetChoice[] {
	const active = state.activeSceneId ?? '';
	const tokens = Object.values(state.tokens);
	const choices: SheetChoice[] = [];
	for (const creature of Object.values(state.creatures)) {
		const allLinked = tokens.filter((t) => t.creatureId === creature.creatureId);
		const controlledAnywhere = allLinked.filter((t) => t.controllerUserIds.includes(state.userId));
		const mine =
			(state.userId !== '' && creature.ownerUserId === state.userId) ||
			controlledAnywhere.length > 0 ||
			state.role === Role.GM;
		if (!mine) continue;
		// Only tokens on the map being shown can act now.
		const onMap = (t: Token) => active === '' || t.sceneId === active;
		const linked = allLinked.filter(onMap);
		const controlled = linked.filter((t) => t.controllerUserIds.includes(state.userId));
		const candidates = controlled.length > 0 ? controlled : linked;
		const acting = candidates.map((t) => ({ tokenId: t.tokenId, name: t.name.trim() || UNKNOWN }));
		choices.push({
			creatureId: creature.creatureId,
			name: creature.name.trim() || UNKNOWN,
			tokens: acting,
			sourceTokenId: acting.length === 1 ? acting[0].tokenId : null
		});
	}
	return choices;
}

// ---- live pools and recharge ----

/**
 * The numbers that change in play, taken from the token (scene.proto): each token keeps its own
 * pools and recharge marks, so two goblins of one creature can differ. The creature only holds
 * the template, which is never changed in play, so it is never shown as a live count.
 */
export interface LiveState {
	/** The token's pools, or undefined when the creature has pools but the token has none filled yet. */
	resources: readonly { key: string; label: string; current: number; max: number }[] | undefined;
	/** Ids of this token's recharge abilities that are spent and waiting to recharge. */
	rechargeSpentIds: readonly string[];
}

/**
 * The token's live state for this viewer, or undefined when this viewer may not see it. The server
 * sends the pools and recharge marks to the GM and the token's controllers only (ADR 0016), and an
 * empty list cannot say "hidden from you" apart from "none", so the sheet checks who is looking.
 * That rule is copied from the server: if it changes there, change it here.
 *
 * The pools and the recharge marks are separate. A token that has none of its pools filled yet
 * (the creature has pools, the token sent none) is not known to be at its maximum, so `resources`
 * is undefined and the sheet shows the stat block's maximums for them. The recharge marks are
 * still the token's, and still shown.
 */
export function liveState(
	token: Pick<Token, 'resources' | 'rechargeSpentAbilityIds' | 'controllerUserIds'> | undefined,
	creature: Pick<Creature, 'resources'>,
	viewer: { userId: string; isGm: boolean }
): LiveState | undefined {
	if (!token) return undefined;
	const sees = viewer.isGm || (viewer.userId !== '' && token.controllerUserIds.includes(viewer.userId));
	if (!sees) return undefined;
	const poolsFilled = creature.resources.length === 0 || token.resources.length > 0;
	return {
		resources: poolsFilled ? token.resources : undefined,
		rechargeSpentIds: token.rechargeSpentAbilityIds
	};
}

// ---- spell slots ----

/**
 * Spell slots are found by their key, never by their label: the labels differ from one source to
 * the next ("1st-level slots", "Pact Magic (2nd level)", "Level 1 Slots"). `spell_slot_N` and
 * `pact_slot_N` with N from 1 to 9 are slots; any other key is some other pool and is left to the
 * "Resources" line.
 */
export interface SlotKey {
	level: number;
	/** Pact magic: the slots come back on a short rest and are all of one level. */
	pact: boolean;
}

export function parseSlotKey(key: string): SlotKey | null {
	const m = /^(spell|pact)_slot_([1-9])$/.exec(key);
	return m ? { level: Number(m[2]), pact: m[1] === 'pact' } : null;
}

/** 1 -> "1st", 2 -> "2nd", 3 -> "3rd", 4 -> "4th", 11 -> "11th". */
export function ordinal(n: number): string {
	const last = n % 10;
	const teen = n % 100 >= 11 && n % 100 <= 13;
	const suffix = teen ? 'th' : last === 1 ? 'st' : last === 2 ? 'nd' : last === 3 ? 'rd' : 'th';
	return `${n}${suffix}`;
}

/** "1st-level slot", "2nd-level pact slot", and the plural for an amount above one. */
function slotNoun(slot: SlotKey, plural = false): string {
	return `${ordinal(slot.level)}-level ${slot.pact ? 'pact ' : ''}slot${plural ? 's' : ''}`;
}

/** "a 1st-level slot", "an 8th-level slot", or "2 1st-level slots" for an amount above one. */
function slotPhrase(slot: SlotKey, amount: number): string {
	if (amount > 1) return `${amount} ${slotNoun(slot, true)}`;
	return `${slot.level === 8 ? 'an' : 'a'} ${slotNoun(slot)}`;
}

/** One level of slots, as the Spell slots row shows it. */
export interface SlotChip {
	key: string;
	level: number;
	pact: boolean;
	/** Short name on the chip: "1st", or "2nd, pact". */
	name: string;
	/** True when the numbers are the token's own (see `liveState`); false for the stat block's. */
	live: boolean;
	/** Slots left. Only meaningful when `live`. */
	current: number;
	max: number;
	/** Pips to draw, filled first. Empty when the numbers are not live, or when there are too many. */
	pips: boolean[];
	/** What the chip says in words, for the chip as a whole and for a screen reader. */
	text: string;
}

/** More pips than this are not drawn; the count says it. */
const MAX_PIPS = 12;

/**
 * The Spell slots row: one chip per level, lowest level first (a spell level before a pact level of
 * the same number). The numbers are the token's pools when this viewer may see them, never worked
 * out here: the sheet does not spend a slot, the server's update does. Without live pools only the
 * stat block's maximums are known, so the chip says "up to N" and draws no pips that could look live.
 * A level whose maximum is zero is not a slot level at all and is left out; a level that is spent
 * (0 left) stays, all hollow.
 */
export function spellSlotsView(creature: Pick<Creature, 'resources'>, live?: LiveState): SlotChip[] {
	const pools = live?.resources ?? creature.resources;
	const chips: SlotChip[] = [];
	for (const pool of pools) {
		const slot = parseSlotKey(pool.key);
		if (!slot || pool.max <= 0) continue;
		const isLive = live?.resources !== undefined;
		const max = pool.max;
		// A count outside 0..max is not something to draw; clamp it rather than draw nonsense.
		const current = isLive ? Math.min(Math.max((pool as { current: number }).current, 0), max) : 0;
		const noun = slotNoun(slot, true);
		chips.push({
			key: pool.key,
			level: slot.level,
			pact: slot.pact,
			name: `${ordinal(slot.level)}${slot.pact ? ', pact' : ''}`,
			live: isLive,
			current,
			max,
			pips:
				isLive && max <= MAX_PIPS
					? Array.from({ length: max }, (_, i) => i < current)
					: [],
			text: isLive ? `${noun}: ${current} of ${max} left` : `${noun}: up to ${max}`
		});
	}
	return chips.sort((a, b) => a.level - b.level || Number(a.pact) - Number(b.pact));
}

// ---- the stat block ----

export interface Labelled {
	label: string;
	value: string;
}

export interface StatBlockView {
	name: string;
	summary: string;
	stats: Labelled[];
	/** Null when the server did not send ability scores. */
	scores: Labelled[] | null;
	lists: Labelled[];
	/** The live pools ("1 of 2") when `resourcesLive`, else the stat block's maximums ("up to 2"). */
	resources: Labelled[];
	resourcesLive: boolean;
}

function score(n: number): string {
	return n > 0 ? String(n) : UNKNOWN;
}

function words(list: readonly DamageType[]): string {
	const text = list.map(damageTypeWord).filter(Boolean).join(', ');
	return text;
}

/**
 * `token` is the viewer's token for this creature, if there is one. Hit points are live on the
 * token, not on the creature, so when there is a token it decides both the numbers and the
 * health state, even if the creature says something different (scene.proto: several tokens can
 * share one creature). Without a token the creature's own numbers are shown and the health
 * state is unknown. Pools are the same: `live` (the token's own, see `liveState`) decides them;
 * without it only the stat block's maximums are shown, never a count that looks live.
 */
export function statBlockView(c: Creature, token?: HealthInfo, live?: LiveState): StatBlockView {
	const health = healthView(token);
	const creatureHp =
		c.hpMax > 0
			? `${c.hpCurrent} of ${c.hpMax}${c.hpTemp > 0 ? ` (+${c.hpTemp} temporary)` : ''}`
			: UNKNOWN;
	const tokenHp = health.hp ? `${health.hp}${health.temp ? ` (${health.temp})` : ''}` : null;
	const hp = token ? (tokenHp ?? UNKNOWN) : creatureHp;
	const stats: Labelled[] = [
		{ label: 'Hit points', value: hp },
		{ label: 'Health', value: health.stateText },
		{ label: 'Armor class', value: c.armorClass > 0 ? String(c.armorClass) : UNKNOWN },
		{ label: 'Speed', value: `${c.speedFeet} ft` },
		{ label: 'Initiative', value: signed(c.initiativeBonus) },
		{ label: 'Proficiency', value: c.proficiencyBonus > 0 ? signed(c.proficiencyBonus) : UNKNOWN },
		// A plain number cannot say "not stated", and a real passive Perception is never 0.
		{ label: 'Passive Perception', value: c.passivePerception > 0 ? String(c.passivePerception) : UNKNOWN }
	];
	const lists: Labelled[] = [
		{ label: 'Saving throws', value: c.saveProficiencies.map(abilityScoreWord).join(', ') },
		{ label: 'Skills', value: c.skills.map((s) => `${title(s.skill.replaceAll('_', ' '))} ${signed(s.bonus)}`).join(', ') },
		{ label: 'Resistances', value: words(c.resistances) },
		{ label: 'Immunities', value: words(c.immunities) },
		{ label: 'Vulnerabilities', value: words(c.vulnerabilities) }
	].filter((l) => l.value !== '');
	return {
		name: c.name.trim() || UNKNOWN,
		summary: c.summary.trim(),
		stats,
		scores: c.scores
			? [
					{ label: 'STR', value: score(c.scores.strength) },
					{ label: 'DEX', value: score(c.scores.dexterity) },
					{ label: 'CON', value: score(c.scores.constitution) },
					{ label: 'INT', value: score(c.scores.intelligence) },
					{ label: 'WIS', value: score(c.scores.wisdom) },
					{ label: 'CHA', value: score(c.scores.charisma) }
				]
			: null,
		lists,
		// Spell slots have their own row (spellSlotsView), so they are not listed here again.
		resources: live?.resources
			? live.resources
					.filter((r) => parseSlotKey(r.key) === null)
					.map((r) => ({
						label: r.label.trim() || UNKNOWN,
						value: `${r.current} of ${r.max}`
					}))
			: c.resources
					.filter((r) => parseSlotKey(r.key) === null)
					.map((r) => ({ label: r.label.trim() || UNKNOWN, value: `up to ${r.max}` })),
		resourcesLive: live?.resources !== undefined
	};
}

// ---- abilities ----

export type AbilityKind = 'usable' | 'passive' | 'no_steps' | 'area' | 'unsupported';

export interface AbilityView {
	abilityId: string;
	name: string;
	description: string;
	cost: ActionCost;
	kind: AbilityKind;
	/** Why it cannot be clicked, when it cannot. */
	note: string;
	rangeText: string;
	/** For example "Up to 2 targets" or "2 attacks, one target each". Empty if not stated. */
	targetText: string;
	/** For example "Uses 1 Second Wind (2 of 2 left)". Empty if it uses nothing. */
	resourceText: string;
	/** For example "Spends a 2nd-level pact slot (1 of 2 left)." Empty if it spends no spell slot. */
	spendText: string;
	/** One line per step: to-hit and damage as the server sent them. */
	stepLines: string[];
	shape: TargetShape;
	/** Number of attack steps, which decides how many targets are picked in order. */
	attackSteps: number;
	/**
	 * `Targeting.max_targets`: the most targets, at `spellLevel` for a levelled spell; 0 if the
	 * server did not say. See `targetLimit` for the limit at the level it is cast at.
	 */
	maxTargets: number;
	/** The spell's level, 1 to 9; 0 for anything that is not a levelled spell (ADR 0020). */
	spellLevel: number;
	/** How many more creatures for each slot level above `spellLevel` it is cast at. */
	extraTargetsPerSlotLevel: number;
	/**
	 * The level it is cast at unless the person chooses another, as the server reads it: the N of
	 * its own `spell_slot_N` or `pact_slot_N`, else `spellLevel`. 0 for anything that is not a
	 * levelled spell.
	 */
	ownLevel: number;
	/**
	 * The slot levels this token can cast it at now, lowest first: a `spell_slot_N` or `pact_slot_N`
	 * with uses left and N at least `spellLevel`. Empty for anything that is not a levelled spell,
	 * and when this viewer cannot see the token's pools (see `liveState`).
	 */
	castLevels: number[];
	/**
	 * What "Cast at level" offers, lowest first, each with what it spends; empty when the choice is
	 * not shown. It is shown only when more than one level can be cast and a higher level adds
	 * targets: up-cast dice are not modelled, so a level that adds nothing would only cost a dearer
	 * slot. The ability's own level is always one of the choices.
	 */
	levelChoices: LevelChoice[];
	/** True while this token's recharge ability is spent. False when the viewer cannot see it. */
	recharging: boolean;
}

export interface LevelChoice {
	level: number;
	/** "Spends a 2nd-level slot (1 of 2 left)." for this level. */
	spendText: string;
}

const AREA_SHAPES = [
	TargetShape.SPHERE,
	TargetShape.CONE,
	TargetShape.LINE,
	TargetShape.CUBE
] as const;

function damageText(parts: readonly { dice: string; type: DamageType }[]): string {
	return parts
		.map((p) => [p.dice, damageTypeWord(p.type)].filter(Boolean).join(' '))
		.filter(Boolean)
		.join(' + ');
}

function stepLine(step: EffectStep): string {
	const s = step.step;
	switch (s.case) {
		case 'attack': {
			const dmg = damageText(s.value.damage);
			return `Attack ${signed(s.value.toHitBonus)} to hit${dmg ? `, damage ${dmg}` : ''}`;
		}
		case 'save': {
			const dmg = damageText(s.value.damage);
			return (
				`${abilityScoreWord(s.value.ability)} save, DC ${s.value.dc}` +
				(dmg ? `, damage ${dmg}` : '') +
				(s.value.halfOnSuccess ? ', half on a success' : '')
			);
		}
		case 'flat': {
			const dmg = damageText(s.value.damage);
			const heal = s.value.healingDice ? `heals ${s.value.healingDice}` : '';
			return [dmg ? `Damage ${dmg}` : '', heal ? title(heal) : ''].filter(Boolean).join(', ') || 'Effect';
		}
		case 'applyEffect':
			return `Applies ${s.value.effectId || 'an effect'}`;
		case 'plugin':
			return 'Special effect';
		default:
			return 'Effect';
	}
}

function rangeText(a: Ability): string {
	const t = a.targeting;
	if (!t) return UNKNOWN;
	switch (t.shape) {
		case TargetShape.SELF:
			return 'Self';
		case TargetShape.CREATURES:
			if (t.rangeFeet <= 0) return 'Touch';
			return t.longRangeFeet > 0 ? `${t.rangeFeet}/${t.longRangeFeet} ft` : `${t.rangeFeet} ft`;
		case TargetShape.UNSPECIFIED:
			return UNKNOWN;
		default: {
			const shape = (TargetShape[t.shape] ?? 'area').toLowerCase();
			const size = t.sizeFeet > 0 ? `${t.sizeFeet} ft ${shape}` : shape;
			return t.rangeFeet > 0 ? `${t.rangeFeet} ft, ${size}` : size;
		}
	}
}

/**
 * How many targets the ability takes, in words, at its own level. Empty when the server did not
 * say.
 */
function targetText(shape: TargetShape, attackSteps: number, limit: number): string {
	if (shape !== TargetShape.CREATURES) return '';
	if (attackSteps > 1) return `${attackSteps} attacks, one target each`;
	if (limit > 0) return `Up to ${limit} ${limit === 1 ? 'target' : 'targets'}`;
	return '';
}

/**
 * The most targets when cast at `castLevel`, worked out the same way as the server (ADR 0020), for
 * display and for capping picks only; the server checks it again. `max_targets +
 * extra_targets_per_slot_level x (cast level - spell_level)` for a levelled spell, `max_targets`
 * for anything else. 0 (no limit known) for a multiattack (its picks follow its attack steps), for
 * an area or self shape, and when `max_targets` is 0.
 */
export function targetLimit(
	a: Pick<AbilityView, 'shape' | 'attackSteps' | 'maxTargets' | 'spellLevel' | 'extraTargetsPerSlotLevel'>,
	castLevel: number
): number {
	if (a.shape !== TargetShape.CREATURES && a.shape !== TargetShape.UNSPECIFIED) return 0;
	if (a.attackSteps > 1 || a.maxTargets <= 0) return 0;
	if (a.spellLevel === 0 || castLevel <= a.spellLevel) return a.maxTargets;
	return a.maxTargets + a.extraTargetsPerSlotLevel * (castLevel - a.spellLevel);
}

/** The level a levelled spell is cast at when no level is chosen: the server's rule. */
function ownLevel(a: Ability): number {
	if (a.spellLevel === 0) return 0;
	return parseSlotKey(a.resourceKey)?.level ?? a.spellLevel;
}

/** Slots one cast takes: an amount that was not stated is one slot, as on the server. */
function slotsPerCast(a: Ability): number {
	return Math.max(a.resourceAmount, 1);
}

/** The token's slot levels this levelled spell can be cast at now (see `AbilityView.castLevels`). */
function castLevels(a: Ability, live: LiveState | undefined): number[] {
	if (a.spellLevel === 0 || !live?.resources) return [];
	const levels = new Set<number>();
	for (const pool of live.resources) {
		const slot = parseSlotKey(pool.key);
		if (slot && slot.level >= a.spellLevel && pool.current >= slotsPerCast(a)) levels.add(slot.level);
	}
	return [...levels].sort((x, y) => x - y);
}

/**
 * The pool the server spends for a cast at `level`: the ability's own family first (pact if its
 * key is a pact slot, else spell), then the other, the first with enough uses left.
 */
function slotPoolAt(a: Ability, level: number, live: LiveState | undefined) {
	const pact = parseSlotKey(a.resourceKey)?.pact ?? false;
	const keys = pact ? [`pact_slot_${level}`, `spell_slot_${level}`] : [`spell_slot_${level}`, `pact_slot_${level}`];
	for (const key of keys) {
		const pool = live?.resources?.find((r) => r.key === key && r.current >= slotsPerCast(a));
		if (pool) return pool;
	}
	return undefined;
}

function resourceText(a: Ability, creature: Creature, live: LiveState | undefined): string {
	if (a.resourceKey === '') return '';
	const slot = parseSlotKey(a.resourceKey);
	if (slot) return slotUseText(a, slot, 'Uses', creature, live, true);
	const uses = a.resourceAmount > 0 ? `Uses ${a.resourceAmount}` : 'Uses';
	const template = creature.resources.find((r) => r.key === a.resourceKey);
	if (live?.resources) {
		const resource = live.resources.find((r) => r.key === a.resourceKey);
		if (!resource) {
			const name = template?.label.trim();
			return `${uses}${name ? ` ${name}` : ''} (amount left unknown)`;
		}
		const label = resource.label.trim() || template?.label.trim() || 'a resource';
		return `${uses} ${label} (${resource.current} of ${resource.max} left)`;
	}
	if (!template) return `${uses} (amount left unknown)`;
	const label = template.label.trim() || 'a resource';
	return `${uses} ${label} (stat block maximum ${template.max})`;
}

/**
 * "Uses a 1st-level slot (3 of 4 left)" on the ability's info line, and "Spends a 2nd-level pact slot
 * (1 of 2 left)." in the targeting box. The words come from the key, not from the label. What is left
 * is the token's own count when this viewer may see it; otherwise the stat block's maximum (info
 * line) or nothing (targeting box), so no count looks live when it is not.
 */
function slotUseText(
	a: Ability,
	slot: SlotKey,
	verb: 'Uses' | 'Spends',
	creature: Pick<Creature, 'resources'>,
	live: LiveState | undefined,
	infoLine: boolean
): string {
	const what = `${verb} ${slotPhrase(slot, a.resourceAmount)}`;
	const stop = infoLine ? '' : '.';
	if (live?.resources) {
		const pool = live.resources.find((r) => r.key === a.resourceKey);
		if (!pool) return infoLine ? `${what} (amount left unknown)` : `${what}.`;
		return `${what} (${pool.current} of ${pool.max} left)${stop}`;
	}
	if (!infoLine) return `${what}.`;
	const template = creature.resources.find((r) => r.key === a.resourceKey);
	return template ? `${what} (stat block maximum ${template.max})` : `${what} (amount left unknown)`;
}

export function abilityView(a: Ability, creature: Creature, live?: LiveState): AbilityView {
	const shape = a.targeting?.shape ?? TargetShape.UNSPECIFIED;
	const attackSteps = a.steps.filter((s) => s.step.case === 'attack').length;
	let kind: AbilityKind = 'usable';
	let note = '';
	if (a.cost === ActionCost.PASSIVE) {
		kind = 'passive';
	} else if (a.steps.length === 0) {
		kind = 'no_steps';
	} else if ((AREA_SHAPES as readonly TargetShape[]).includes(shape)) {
		kind = 'area';
		note = 'Area abilities come later.';
	} else if (shape === TargetShape.UNSPECIFIED) {
		kind = 'unsupported';
		note = 'This ability has no target type yet.';
	}
	const limits = {
		shape,
		attackSteps,
		maxTargets: a.targeting?.maxTargets ?? 0,
		spellLevel: a.spellLevel,
		extraTargetsPerSlotLevel: a.targeting?.extraTargetsPerSlotLevel ?? 0
	};
	const own = ownLevel(a);
	const levels = castLevels(a, live);
	const spendText = parseSlotKey(a.resourceKey)
		? slotUseText(a, parseSlotKey(a.resourceKey)!, 'Spends', creature, live, false)
		: '';
	const offered =
		levels.length > 1 && limits.extraTargetsPerSlotLevel > 0 && targetLimit(limits, own) > 0
			? [...new Set([own, ...levels])].sort((x, y) => x - y)
			: [];
	const levelChoices = offered.map((level): LevelChoice => {
		if (level === own) return { level, spendText };
		const pool = slotPoolAt(a, level, live);
		const slot = pool ? parseSlotKey(pool.key) : null;
		return {
			level,
			spendText:
				pool && slot ? `Spends ${slotPhrase(slot, a.resourceAmount)} (${pool.current} of ${pool.max} left).` : ''
		};
	});
	return {
		abilityId: a.abilityId,
		name: a.name.trim() || UNKNOWN,
		description: a.description.trim(),
		cost: a.cost,
		kind,
		note,
		rangeText: rangeText(a),
		targetText: targetText(shape, attackSteps, targetLimit(limits, own)),
		resourceText: resourceText(a, creature, live),
		spendText,
		stepLines: a.steps.map(stepLine),
		...limits,
		ownLevel: own,
		castLevels: levels,
		levelChoices,
		recharging: live?.rechargeSpentIds.includes(a.abilityId) ?? false
	};
}

export interface AbilityGroup {
	cost: ActionCost;
	label: string;
	abilities: AbilityView[];
}

const GROUPS: [ActionCost, string][] = [
	[ActionCost.ACTION, 'Actions'],
	[ActionCost.BONUS_ACTION, 'Bonus actions'],
	[ActionCost.REACTION, 'Reactions'],
	[ActionCost.FREE, 'Free'],
	[ActionCost.LEGENDARY, 'Legendary actions'],
	[ActionCost.PASSIVE, 'Passive'],
	[ActionCost.UNSPECIFIED, 'Other']
];

/** Abilities grouped by action cost, in the server's order within each group. Empty groups are left out. */
export function abilityGroups(creature: Creature, live?: LiveState): AbilityGroup[] {
	return GROUPS.map(([cost, label]) => ({
		cost,
		label,
		abilities: creature.abilities.filter((a) => a.cost === cost).map((a) => abilityView(a, creature, live))
	})).filter((g) => g.abilities.length > 0);
}
