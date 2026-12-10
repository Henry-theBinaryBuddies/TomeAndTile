//! `UseAbilityIntent`: attack, save, flat and apply-effect steps, applied to
//! the target tokens in a simplified way. See the README for what is skipped.

use std::collections::HashMap;

use tt_contracts::v1::{
    effect_step, event, Ability, AbilityScore, AbilityScores, Creature, DamageApplied, DamagePart,
    HitOutcome, Modifier, Resolution, ResolutionState, ResolutionUpdated, RollMode, RollPurpose,
    RollResult, TargetOutcome, TargetShape, Token, TokenResource, TokenUpserted, UseAbilityIntent,
    Warning,
};

use crate::dice::{self, Notation};

/// Most target ids in one `UseAbilityIntent` (the real server's `MAX_TARGETS`).
const MAX_TARGETS: usize = 64;
use crate::tokens::{apply_damage, apply_healing, has_hp, refresh_health};
use crate::{warning, Before, Game, Group, Outcome, Rejection, UndoRecord};

/// One damage part: its type and its dice.
type Parts = Vec<(i32, Notation)>;

/// One step with its dice parsed ahead of any die thrown.
enum Step {
    Attack {
        index: u32,
        attack: Notation,
        /// Each part as written, and with its dice doubled for a critical hit.
        damage: Vec<(i32, Notation, Notation)>,
    },
    Save {
        index: u32,
        ability: AbilityScore,
        dc: i32,
        damage: Parts,
        half_on_success: bool,
    },
    Flat {
        index: u32,
        damage: Parts,
        healing: Option<Notation>,
    },
    Apply {
        index: u32,
        effect_id: String,
        only_on_failure: bool,
    },
}

/// A resolved target: what the steps need to know about its creature.
struct Target {
    token_id: String,
    creature_id: String,
    armor_class: i32,
    scores: AbilityScores,
    proficiency_bonus: i32,
    save_proficiencies: Vec<i32>,
}

impl Target {
    fn new(token_id: &str, c: &Creature) -> Self {
        Self {
            token_id: token_id.to_string(),
            creature_id: c.creature_id.clone(),
            armor_class: c.armor_class,
            scores: c.scores.unwrap_or_default(),
            proficiency_bonus: c.proficiency_bonus,
            save_proficiencies: c.save_proficiencies.clone(),
        }
    }

    /// The ability modifier and the proficiency bonus (0 if not proficient)
    /// that go on this target's save. A missing `scores` counts as 10s.
    fn save_bonus(&self, ability: AbilityScore) -> (i32, i32) {
        let s = &self.scores;
        let score = match ability {
            AbilityScore::Strength => s.strength,
            AbilityScore::Dexterity => s.dexterity,
            AbilityScore::Constitution => s.constitution,
            AbilityScore::Intelligence => s.intelligence,
            AbilityScore::Wisdom => s.wisdom,
            AbilityScore::Charisma => s.charisma,
            AbilityScore::Unspecified => return (0, 0),
        };
        let proficient = self.save_proficiencies.contains(&(ability as i32));
        (
            (score - 10).div_euclid(2),
            if proficient {
                self.proficiency_bonus
            } else {
                0
            },
        )
    }
}

/// The ability's name as the real server writes it on a save roll.
fn ability_name(ability: AbilityScore) -> &'static str {
    match ability {
        AbilityScore::Strength => "Strength",
        AbilityScore::Dexterity => "Dexterity",
        AbilityScore::Constitution => "Constitution",
        AbilityScore::Intelligence => "Intelligence",
        AbilityScore::Wisdom => "Wisdom",
        AbilityScore::Charisma => "Charisma",
        AbilityScore::Unspecified => "Unspecified",
    }
}

fn not_implemented(message: &str) -> Rejection {
    ("not_implemented", message.to_string())
}

fn bad_dice(e: dice::ParseError) -> Rejection {
    // As in the real server: bad dice in the ability's own data is not the
    // client's fault, so it is `not_implemented`, not a `dice_*` code.
    ("not_implemented", format!("ability dice: {}", e.message()))
}

/// How a levelled spell is cast (ADR 0020), mirroring the real server's
/// `tt_rules::ability::plan_cast`.
struct Cast {
    slot_key: String,
    amount: i32,
}

/// The level N of a `spell_slot_N` or `pact_slot_N` key, and whether it is a
/// pact slot.
fn slot_key_level(key: &str) -> Option<(u32, bool)> {
    let (rest, pact) = if let Some(r) = key.strip_prefix("spell_slot_") {
        (r, false)
    } else if let Some(r) = key.strip_prefix("pact_slot_") {
        (r, true)
    } else {
        return None;
    };
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok().map(|n| (n, pact))
}

/// As in the real server (ADR 0020): `None` for an ability with
/// `spell_level` 0 and `slot_level` 0 (it keeps the warnings). Otherwise
/// `bad_slot_level` for `slot_level` on a non-spell, a cast level (slot_level,
/// else the `resource_key` slot's level, else `spell_level`) below
/// `spell_level` or above 9, or no `spell_slot_<n>` / `pact_slot_<n>` of that
/// level on the token with `resource_amount` (at least 1) uses left; then
/// `over_target_limit` past `max_targets + extra_targets_per_slot_level x
/// (cast level - spell_level)` (CREATURES or UNSPECIFIED, not a multiattack,
/// `max_targets` above 0). The family `resource_key` names pays first.
fn plan_cast(
    ability: &Ability,
    pools: &[TokenResource],
    slot_level: u32,
    listed: usize,
    attacks: usize,
) -> Result<Option<Cast>, Rejection> {
    if ability.spell_level == 0 {
        if slot_level == 0 {
            return Ok(None);
        }
        return Err((
            "bad_slot_level",
            "slot_level is only for a levelled spell".to_string(),
        ));
    }
    let own = slot_key_level(&ability.resource_key);
    let level = if slot_level != 0 {
        slot_level
    } else {
        own.map_or(ability.spell_level, |(n, _)| n)
    };
    if level < ability.spell_level || level > 9 {
        return Err((
            "bad_slot_level",
            format!(
                "cannot cast a level {} spell at slot level {level}",
                ability.spell_level
            ),
        ));
    }
    let amount = ability.resource_amount.max(1);
    let spell_key = format!("spell_slot_{level}");
    let pact_key = format!("pact_slot_{level}");
    let order = if own.is_some_and(|(_, pact)| pact) {
        [pact_key, spell_key]
    } else {
        [spell_key, pact_key]
    };
    let Some(slot_key) = order
        .into_iter()
        .find(|key| pools.iter().any(|r| &r.key == key && r.current >= amount))
    else {
        return Err((
            "bad_slot_level",
            format!("no level {level} spell slot or pact slot with {amount} use(s) left"),
        ));
    };
    if let Some(t) = ability.targeting.as_ref() {
        let shape = TargetShape::try_from(t.shape).unwrap_or(TargetShape::Unspecified);
        let checked = matches!(shape, TargetShape::Creatures | TargetShape::Unspecified);
        if checked && t.max_targets > 0 && attacks <= 1 {
            let extra = u64::from(t.extra_targets_per_slot_level)
                .saturating_mul(u64::from(level - ability.spell_level));
            let limit = u64::from(t.max_targets).saturating_add(extra);
            if u64::try_from(listed).unwrap_or(u64::MAX) > limit {
                return Err((
                    "over_target_limit",
                    format!(
                        "{listed} targets listed; at slot level {level} the spell allows {limit}"
                    ),
                ));
            }
        }
    }
    Ok(Some(Cast { slot_key, amount }))
}

fn parse_parts(parts: &[DamagePart]) -> Result<Parts, Rejection> {
    parts
        .iter()
        .map(|p| Ok((p.r#type, dice::parse_notation(&p.dice).map_err(bad_dice)?)))
        .collect()
}

/// Parse every step, in order, before anything is rolled; the first problem
/// is the answer. A plugin or empty step, a save step with no ability and a
/// save or flat step in a multiattack are `not_implemented`, as are dice that
/// do not parse (the real server's rule).
fn prepare(ability: &Ability, multi: bool) -> Result<Vec<Step>, Rejection> {
    let mut out = Vec::with_capacity(ability.steps.len());
    for (i, step) in ability.steps.iter().enumerate() {
        let index = u32::try_from(i).unwrap_or(u32::MAX);
        out.push(match &step.step {
            Some(effect_step::Step::Attack(a)) => {
                let mut damage = Vec::with_capacity(a.damage.len());
                for part in &a.damage {
                    let normal = dice::parse_notation(&part.dice).map_err(bad_dice)?;
                    let doubled = normal
                        .doubled_dice()
                        .ok_or_else(|| bad_dice(dice::ParseError::TooManyDice))?;
                    damage.push((part.r#type, normal, doubled));
                }
                Step::Attack {
                    index,
                    attack: Notation::attack(a.to_hit_bonus),
                    damage,
                }
            }
            Some(effect_step::Step::Save(s)) => {
                if multi {
                    return Err(not_implemented(
                        "an ability with several attack steps and a save step is not implemented",
                    ));
                }
                let ability = AbilityScore::try_from(s.ability)
                    .ok()
                    .filter(|a| *a != AbilityScore::Unspecified)
                    .ok_or_else(|| not_implemented("a save step needs an ability"))?;
                Step::Save {
                    index,
                    ability,
                    dc: s.dc,
                    damage: parse_parts(&s.damage)?,
                    half_on_success: s.half_on_success,
                }
            }
            Some(effect_step::Step::Flat(f)) => {
                if multi {
                    return Err(not_implemented(
                        "an ability with several attack steps and a flat step is not implemented",
                    ));
                }
                Step::Flat {
                    index,
                    damage: parse_parts(&f.damage)?,
                    healing: if f.healing_dice.is_empty() {
                        None
                    } else {
                        Some(dice::parse_notation(&f.healing_dice).map_err(bad_dice)?)
                    },
                }
            }
            Some(effect_step::Step::ApplyEffect(a)) => Step::Apply {
                index,
                effect_id: a.effect_id.clone(),
                only_on_failure: a.only_on_failure,
            },
            Some(effect_step::Step::Plugin(_)) | None => {
                return Err(not_implemented(
                    "the ability has a step that is not implemented yet",
                ))
            }
        });
    }
    Ok(out)
}

/// A target token as it was and as the resolution is changing it. Nothing is
/// written to the game until every roll has succeeded.
struct Work {
    /// Position in `Game::tokens`.
    index: usize,
    before: Token,
    token: Token,
}

/// The state of one resolution while it is being rolled.
struct Run {
    /// Resolution number; roll ids are `roll-<n>-<k>`.
    n: u64,
    roll_k: u32,
    user_id: String,
    source_creature_id: String,
    ability_name: String,
    mode: RollMode,
    outcomes: Vec<TargetOutcome>,
    /// `step_index` of the nearest earlier attack or save step that rolled,
    /// which an apply-effect step attaches to (a flat step does not count).
    last_rolled: Option<u32>,
    /// Distinct target tokens in first-listed order.
    work: Vec<Work>,
    /// Tokens already warned about for `no_hit_points`.
    no_hp_warned: Vec<String>,
    warnings: Vec<Warning>,
}

impl Run {
    fn work_mut(&mut self, token_id: &str) -> &mut Work {
        let i = self
            .work
            .iter()
            .position(|w| w.token.token_id == token_id)
            .expect("every target has a working copy");
        &mut self.work[i]
    }

    /// Take damage off the target, or warn once that it has no hit points.
    /// Returns true if it dropped to 0.
    fn damage(&mut self, token_id: &str, amount: i32) -> bool {
        if has_hp(&self.work_mut(token_id).token) {
            return apply_damage(&mut self.work_mut(token_id).token, amount);
        }
        self.warn_no_hp(token_id);
        false
    }

    /// Heal the target; the hit points restored. A target with no hit points
    /// restores 0 and gets one `no_hit_points` warning, as in the real
    /// server: the rolled amount is still on the outcome's healing roll.
    fn heal(&mut self, token_id: &str, amount: i32) -> i32 {
        if has_hp(&self.work_mut(token_id).token) {
            return apply_healing(&mut self.work_mut(token_id).token, amount);
        }
        self.warn_no_hp(token_id);
        0
    }

    fn warn_no_hp(&mut self, token_id: &str) {
        if !self.no_hp_warned.iter().any(|t| t == token_id) {
            self.no_hp_warned.push(token_id.to_string());
            self.warnings.push(warning(
                "no_hit_points",
                format!("token {token_id:?} has no hit points; the result is shown, not applied"),
            ));
        }
    }
}

fn damage_applied(rolls: &[(i32, RollResult)], halve: bool) -> Vec<DamageApplied> {
    rolls
        .iter()
        .map(|(ty, roll)| {
            let rolled = roll.total.max(0);
            DamageApplied {
                r#type: *ty,
                rolled,
                applied: if halve { rolled / 2 } else { rolled },
            }
        })
        .collect()
}

impl Game {
    /// One roll inside resolution `run.n`, id `roll-<n>-<k>` (the freeform ids
    /// are `roll-<seq>`, so the two never collide).
    fn roll(
        &mut self,
        run: &mut Run,
        notation: &Notation,
        mode: RollMode,
        purpose: RollPurpose,
        creature_id: &str,
        label: String,
    ) -> RollResult {
        run.roll_k += 1;
        let mut roll = dice::roll(
            self.rng.as_mut(),
            notation,
            mode,
            format!("roll-{}-{}", run.n, run.roll_k),
            &run.user_id,
            label,
        );
        roll.purpose = purpose as i32;
        roll.roller_creature_id = creature_id.to_string();
        roll
    }

    /// Roll each damage part once.
    fn roll_parts(
        &mut self,
        run: &mut Run,
        parts: &Parts,
        creature_id: &str,
    ) -> Vec<(i32, RollResult)> {
        let mut rolls = Vec::with_capacity(parts.len());
        for (ty, notation) in parts {
            let label = format!("{} damage", run.ability_name);
            let roll = self.roll(
                run,
                notation,
                RollMode::Normal,
                RollPurpose::Damage,
                creature_id,
                label,
            );
            rolls.push((*ty, roll));
        }
        rolls
    }

    fn run_attack(
        &mut self,
        run: &mut Run,
        step: (u32, &Notation, &[(i32, Notation, Notation)]),
        t: &Target,
    ) {
        let (index, attack, damage) = step;
        let source = run.source_creature_id.clone();
        let label = format!("{} attack", run.ability_name);
        let mode = run.mode;
        let roll = self.roll(run, attack, mode, RollPurpose::Attack, &source, label);
        let outcome = if roll.critical {
            HitOutcome::CriticalHit
        } else if roll.fumble || roll.total < t.armor_class {
            HitOutcome::Miss
        } else {
            HitOutcome::Hit
        };
        let mut rolls = Vec::new();
        if outcome != HitOutcome::Miss {
            for (ty, normal, doubled) in damage {
                let notation = if outcome == HitOutcome::CriticalHit {
                    doubled
                } else {
                    normal
                };
                let label = format!("{} damage", run.ability_name);
                let r = self.roll(
                    run,
                    notation,
                    RollMode::Normal,
                    RollPurpose::Damage,
                    &source,
                    label,
                );
                rolls.push((*ty, r));
            }
        }
        let applied = damage_applied(&rolls, false);
        let dropped =
            !rolls.is_empty() && run.damage(&t.token_id, applied.iter().map(|d| d.applied).sum());
        run.outcomes.push(TargetOutcome {
            token_id: t.token_id.clone(),
            outcome: outcome as i32,
            roll: Some(roll),
            damage_rolls: rolls.into_iter().map(|(_, r)| r).collect(),
            damage: applied,
            healing: 0,
            effects_applied: Vec::new(),
            dropped_to_zero: dropped,
            step_index: index,
            healing_rolls: Vec::new(),
        });
    }

    /// Every target saves, then the damage is rolled once for all of them
    /// (even if every save succeeds and none halves) and listed on every
    /// outcome, as the real server does.
    fn run_save(
        &mut self,
        run: &mut Run,
        step: (u32, AbilityScore, i32, &Parts, bool),
        targets: &[Target],
    ) {
        let (index, ability, dc, damage, half) = step;
        let mut saves = Vec::with_capacity(targets.len());
        for t in targets {
            let (modifier, proficiency) = t.save_bonus(ability);
            let label = format!("{} save", ability_name(ability));
            let mut roll = self.roll(
                run,
                &Notation::attack(modifier + proficiency),
                RollMode::Normal,
                RollPurpose::Save,
                &t.creature_id,
                label,
            );
            roll.modifiers = vec![Modifier {
                source: ability_name(ability).to_string(),
                value: modifier,
            }];
            if proficiency != 0 {
                roll.modifiers.push(Modifier {
                    source: "proficiency".to_string(),
                    value: proficiency,
                });
            }
            // A save has no critical or fumble.
            roll.critical = false;
            roll.fumble = false;
            let failed = roll.total < dc;
            saves.push((t, roll, failed));
        }
        let source = run.source_creature_id.clone();
        let rolls = self.roll_parts(run, damage, &source);
        for (t, roll, failed) in saves {
            let takes = failed || half;
            let applied = if takes {
                damage_applied(&rolls, !failed)
            } else {
                Vec::new()
            };
            let dropped = takes
                && !rolls.is_empty()
                && run.damage(&t.token_id, applied.iter().map(|d| d.applied).sum());
            run.outcomes.push(TargetOutcome {
                token_id: t.token_id.clone(),
                outcome: if failed {
                    HitOutcome::SaveFailed
                } else {
                    HitOutcome::SaveSucceeded
                } as i32,
                roll: Some(roll),
                damage_rolls: rolls.iter().map(|(_, r)| r.clone()).collect(),
                damage: applied,
                healing: 0,
                effects_applied: Vec::new(),
                dropped_to_zero: dropped,
                step_index: index,
                healing_rolls: Vec::new(),
            });
        }
    }

    /// Damage and healing are rolled once and given to every target. The
    /// healing roll goes in `healing_rolls`, never in `damage_rolls` (#135).
    fn run_flat(
        &mut self,
        run: &mut Run,
        step: (u32, &Parts, &Option<Notation>),
        targets: &[Target],
    ) {
        let (index, damage, healing) = step;
        let source = run.source_creature_id.clone();
        let rolls = self.roll_parts(run, damage, &source);
        let heal_roll = healing.as_ref().map(|notation| {
            let label = format!("{} healing", run.ability_name);
            self.roll(
                run,
                notation,
                RollMode::Normal,
                RollPurpose::Healing,
                &source,
                label,
            )
        });
        for t in targets {
            let applied = damage_applied(&rolls, false);
            let dropped = !rolls.is_empty()
                && run.damage(&t.token_id, applied.iter().map(|d| d.applied).sum());
            let healed = match &heal_roll {
                Some(r) => run.heal(&t.token_id, r.total),
                None => 0,
            };
            run.outcomes.push(TargetOutcome {
                token_id: t.token_id.clone(),
                outcome: HitOutcome::Automatic as i32,
                roll: None,
                damage_rolls: rolls.iter().map(|(_, r)| r.clone()).collect(),
                damage: applied,
                healing: healed,
                effects_applied: Vec::new(),
                dropped_to_zero: dropped,
                step_index: index,
                healing_rolls: heal_roll.iter().cloned().collect(),
            });
        }
    }

    /// Add the effect to the token of each chosen outcome. With an earlier
    /// attack or save step that is every outcome of its latest one (only those
    /// that hit or failed their save when `only_on_failure`), and the effect
    /// rides on that outcome; with none, each target gets a new `AUTOMATIC`
    /// outcome that carries it. An empty effect id does nothing.
    fn run_apply(run: &mut Run, step: (u32, &str, bool), targets: &[Target]) {
        let (index, effect_id, only_on_failure) = step;
        if effect_id.is_empty() {
            return;
        }
        let chosen: Vec<usize> = match run.last_rolled {
            Some(s) => (0..run.outcomes.len())
                .filter(|&i| run.outcomes[i].step_index == s)
                .filter(|&i| {
                    !only_on_failure
                        || matches!(
                            HitOutcome::try_from(run.outcomes[i].outcome),
                            Ok(HitOutcome::Hit | HitOutcome::CriticalHit | HitOutcome::SaveFailed)
                        )
                })
                .collect(),
            None => targets
                .iter()
                .map(|t| {
                    run.outcomes.push(TargetOutcome {
                        token_id: t.token_id.clone(),
                        outcome: HitOutcome::Automatic as i32,
                        step_index: index,
                        ..Default::default()
                    });
                    run.outcomes.len() - 1
                })
                .collect(),
        };
        for i in chosen {
            let token_id = run.outcomes[i].token_id.clone();
            let conditions = &mut run.work_mut(&token_id).token.conditions;
            if !conditions.iter().any(|c| c == effect_id) {
                conditions.push(effect_id.to_string());
            }
            run.outcomes[i].effects_applied.push(effect_id.to_string());
        }
    }

    /// Resolve an ability and apply it to the target tokens. See the README
    /// for what is skipped.
    pub(crate) fn use_ability(
        &mut self,
        user_id: &str,
        u: &UseAbilityIntent,
    ) -> Result<Group, Rejection> {
        let source_index = self.controlled_token(user_id, &u.source_token_id)?;
        let source_token = self.tokens[source_index].clone();
        let source = self
            .template
            .creatures
            .iter()
            .find(|c| {
                !source_token.creature_id.is_empty() && c.creature_id == source_token.creature_id
            })
            .cloned()
            .ok_or((
                "no_creature",
                "the source token has no creature".to_string(),
            ))?;
        let ability = source
            .abilities
            .iter()
            .find(|a| a.ability_id == u.ability_id)
            .cloned()
            .ok_or((
                "unknown_ability",
                format!("the creature has no ability {:?}", u.ability_id),
            ))?;
        // As in the real server: the count first, then repeats (allowed once
        // per attack step, so only a multiattack may repeat an id).
        if u.target_token_ids.len() > MAX_TARGETS {
            return Err((
                "too_many_targets",
                format!("an ability may list at most {MAX_TARGETS} targets"),
            ));
        }
        let attacks = ability
            .steps
            .iter()
            .filter(|s| matches!(s.step, Some(effect_step::Step::Attack(_))))
            .count();
        let multi = attacks > 1;
        let mut copies: HashMap<&str, usize> = HashMap::new();
        for id in &u.target_token_ids {
            let n = copies.entry(id.as_str()).or_insert(0);
            *n += 1;
            if *n > attacks.max(1) {
                return Err((
                    "duplicate_target",
                    format!(
                        "token {id:?} is listed more than {} time(s)",
                        attacks.max(1)
                    ),
                ));
            }
        }
        // A levelled spell (ADR 0020), as in the real server: the slot level,
        // a slot of it on the token, then the target limit, before any
        // target lookup or roll. The GM is not exempt.
        let cast = plan_cast(
            &ability,
            &source_token.resources,
            u.slot_level,
            u.target_token_ids.len(),
            attacks,
        )?;
        // Every listed id is checked first, whatever the shape (a SELF
        // ability still refuses a missing target), as in the real server.
        let is_gm = user_id == crate::GM_USER;
        let mut listed: Vec<Target> = Vec::with_capacity(u.target_token_ids.len());
        for id in &u.target_token_ids {
            let creature = self
                .tokens
                .iter()
                .find(|t| &t.token_id == id && (is_gm || !t.hidden))
                .filter(|t| !t.creature_id.is_empty())
                .and_then(|t| {
                    self.template
                        .creatures
                        .iter()
                        .find(|c| c.creature_id == t.creature_id)
                });
            let Some(creature) = creature else {
                return Err((
                    "unknown_target",
                    format!("token {id:?} does not exist or has no creature"),
                ));
            };
            listed.push(Target::new(id, creature));
        }
        let shape = ability
            .targeting
            .as_ref()
            .map(|t| TargetShape::try_from(t.shape).unwrap_or(TargetShape::Unspecified));
        if shape == Some(TargetShape::Creatures) && listed.is_empty() {
            return Err((
                "no_targets",
                "the ability needs at least one target".to_string(),
            ));
        }
        let steps = prepare(&ability, multi)?;
        // A SELF ability, or one with no targeting, that has no attack step
        // affects the source token and ignores the listed ids; with an attack
        // step it attacks the listed tokens.
        let self_targeted = matches!(shape, Some(TargetShape::Self_) | None) && attacks == 0;
        let listed_count = listed.len();
        let targets: Vec<Target> = if self_targeted {
            vec![Target::new(&source_token.token_id, &source)]
        } else {
            listed
        };
        let area = matches!(
            shape,
            Some(TargetShape::Sphere | TargetShape::Cone | TargetShape::Line | TargetShape::Cube)
        );

        // Warnings in the real server's order: recharge, resource, area,
        // target count, then (at the end) `no_hit_points`. The use is paid by
        // the SOURCE TOKEN (#134): its own pool and its own recharge mark.
        // The creature is the template and never changes.
        let mut warnings = Vec::new();
        let mut paid = source_token.clone();
        if ability.recharge.is_some() {
            if paid
                .recharge_spent_ability_ids
                .contains(&ability.ability_id)
            {
                warnings.push(warning(
                    "ability_recharging",
                    format!("{} has not recharged yet", ability.name),
                ));
            } else {
                paid.recharge_spent_ability_ids
                    .push(ability.ability_id.clone());
            }
        }
        if let Some(c) = &cast {
            // plan_cast found the slot with enough uses left; it is spent
            // instead of resource_key, with no not_enough_resource.
            if let Some(r) = paid.resources.iter_mut().find(|r| r.key == c.slot_key) {
                r.current = r.current.saturating_sub(c.amount).max(0);
            }
        } else if !ability.resource_key.is_empty() {
            let amount = ability.resource_amount.max(0);
            match paid
                .resources
                .iter_mut()
                .find(|r| r.key == ability.resource_key)
            {
                Some(r) => {
                    if r.current < amount {
                        warnings.push(warning(
                            "not_enough_resource",
                            format!(
                                "{} needs {} {} but only {} left",
                                ability.name, amount, ability.resource_key, r.current
                            ),
                        ));
                    }
                    r.current = r.current.saturating_sub(amount).max(0);
                }
                None => warnings.push(warning(
                    "not_enough_resource",
                    format!(
                        "{} needs {} {} but the creature has none",
                        ability.name, amount, ability.resource_key
                    ),
                )),
            }
        }
        if area {
            warnings.push(warning(
                "area_not_checked",
                "no template was placed; the listed tokens are the targets".to_string(),
            ));
        }
        if multi {
            if listed_count > attacks {
                warnings.push(warning(
                    "extra_targets_ignored",
                    format!(
                        "{listed_count} targets listed for {attacks} attack steps; the extra are ignored"
                    ),
                ));
            }
        } else if !steps.is_empty()
            && cast.is_none()
            && matches!(
                shape,
                Some(TargetShape::Creatures | TargetShape::Unspecified)
            )
        {
            // Any ability that is not a multiattack or a levelled spell (whose
            // limit plan_cast enforced), whatever its steps; not for area
            // shapes, SELF or no targeting.
            let max = ability.targeting.as_ref().map_or(0, |t| t.max_targets);
            if max > 0 && listed_count > max as usize {
                warnings.push(warning(
                    "too_many_targets",
                    format!(
                        "{} lists {listed_count} targets but allows {max}",
                        ability.name
                    ),
                ));
            }
        }

        self.resolutions += 1;
        let mut work: Vec<Work> = Vec::new();
        for t in &targets {
            if work.iter().all(|w| w.token.token_id != t.token_id) {
                if let Some(index) = self.tokens.iter().position(|k| k.token_id == t.token_id) {
                    let token = self.tokens[index].clone();
                    work.push(Work {
                        index,
                        before: token.clone(),
                        token,
                    });
                }
            }
        }
        let mut run = Run {
            n: self.resolutions,
            roll_k: 0,
            user_id: user_id.to_string(),
            source_creature_id: source.creature_id.clone(),
            ability_name: ability.name.clone(),
            mode: RollMode::try_from(u.mode).unwrap_or(RollMode::Unspecified),
            outcomes: Vec::new(),
            last_rolled: None,
            work,
            no_hp_warned: Vec::new(),
            warnings: Vec::new(),
        };

        // Targets per step: an attack step takes every target, or, with
        // several attack steps, attack `n` takes target `n` (steps past the
        // last target are not rolled); every other step takes every target,
        // and a save or flat step with nobody to affect rolls nothing.
        let paired = if multi {
            attacks.min(targets.len())
        } else {
            targets.len()
        };
        let mut attack_ordinal = 0;
        for step in &steps {
            if targets.is_empty() && matches!(step, Step::Save { .. } | Step::Flat { .. }) {
                continue;
            }
            match step {
                Step::Attack {
                    index,
                    attack,
                    damage,
                } => {
                    let range = if multi {
                        let n = attack_ordinal;
                        attack_ordinal += 1;
                        n..(n + 1).min(paired)
                    } else {
                        0..paired
                    };
                    for n in range {
                        self.run_attack(&mut run, (*index, attack, damage), &targets[n]);
                    }
                    run.last_rolled = Some(*index);
                }
                Step::Save {
                    index,
                    ability,
                    dc,
                    damage,
                    half_on_success,
                } => {
                    self.run_save(
                        &mut run,
                        (*index, *ability, *dc, damage, *half_on_success),
                        &targets,
                    );
                    run.last_rolled = Some(*index);
                }
                Step::Flat {
                    index,
                    damage,
                    healing,
                } => self.run_flat(&mut run, (*index, damage, healing), &targets),
                Step::Apply {
                    index,
                    effect_id,
                    only_on_failure,
                } => Self::run_apply(&mut run, (*index, effect_id, *only_on_failure), &targets),
            }
        }

        warnings.append(&mut run.warnings);
        let resolution = Resolution {
            resolution_id: format!("res-{}", run.n),
            source_token_id: source_token.token_id,
            ability_id: ability.ability_id,
            ability_name: ability.name,
            state: ResolutionState::Done as i32,
            outcomes: run.outcomes,
            warnings: warnings.clone(),
        };
        let mut events: Vec<Outcome> = vec![(
            event::Kind::ResolutionUpdated(ResolutionUpdated {
                resolution: Some(resolution),
            }),
            warnings,
        )];
        // Commit, and send one upsert per changed target in target order.
        let mut before = Vec::new();
        for w in run.work {
            let mut token = w.token;
            refresh_health(&mut token);
            if token != w.before {
                events.push((
                    event::Kind::TokenUpserted(TokenUpserted {
                        token: Some(token.clone()),
                    }),
                    Vec::new(),
                ));
                before.push(Before {
                    token_id: token.token_id.clone(),
                    token: Some(w.before),
                });
                self.tokens[w.index] = token;
            }
        }
        // The source token last, if its pools or spent list changed; it
        // may also have been a target, so start from the committed token.
        let current = self.tokens[source_index].clone();
        let mut updated = current.clone();
        updated.resources = paid.resources;
        updated.recharge_spent_ability_ids = paid.recharge_spent_ability_ids;
        if updated != current {
            events.push((
                event::Kind::TokenUpserted(TokenUpserted {
                    token: Some(updated.clone()),
                }),
                Vec::new(),
            ));
            if before
                .iter()
                .all(|b: &Before| b.token_id != current.token_id)
            {
                before.push(Before {
                    token_id: current.token_id.clone(),
                    token: Some(current),
                });
            }
            self.tokens[source_index] = updated;
        }
        Ok(Group {
            events,
            undo: Some(UndoRecord {
                moved: false,
                before,
            }),
        })
    }
}
