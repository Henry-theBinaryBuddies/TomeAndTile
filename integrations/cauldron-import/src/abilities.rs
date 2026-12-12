//! Traits, actions, bonus actions, reactions, legendary actions and spellcasting, mapped to
//! `Creature.abilities`/`Creature.resources` (issue #106). Everything the contract cannot
//! express -- a condition stated only as prose, a structured multiattack step, a spell's actual
//! mechanical effect -- is reported, never guessed; see `MAPPING.md`'s "Traits, actions, and the
//! hybrid action model" and "Spellcasting" sections.
//!
//! Creature Cauldron's export schema has no structured field for "this attack also applies a
//! condition" -- only the free-text `effects_text`, which none of the five samples sets. So this
//! module never produces an `ApplyEffectStep`: there is nothing in the schema to read a
//! condition from as data. If that turns out to be wrong, it needs a real export that proves it,
//! not a guess (see the PR description).
//!
//! A schema-shaped file can still describe a `Creature` the server would refuse, or abilities
//! that could never be used. ADR 0015 keeps `tt-rules` out of this crate, so the checks below are
//! small, local ones -- not a rules re-implementation -- that catch exactly the gaps Henry's
//! review found by feeding `import_monster` crafted JSON and running the result through the
//! server's own `validate_import`.

use std::collections::HashSet;

use serde_json::Value;
use tt_contracts::v1::{
    effect_step, Ability, ActionCost, AttackStep, DamagePart, Provenance, Recharge, Resource,
    SaveStep, TargetShape, Targeting,
};

use crate::{
    damage_type, optional_bool, optional_f32, optional_i32, optional_str, ReportEntry,
    SIX_ABILITIES,
};

/// The server refuses more than 200 abilities on one creature.
const MAX_ABILITIES: usize = 200;
/// The server refuses more than 50 resources on one creature.
const MAX_RESOURCES: usize = 50;
/// The server's own `MAX_DAMAGE_PARTS_PER_STEP`: more than this on one attack or save step gets
/// the whole file rejected.
const MAX_DAMAGE_PARTS_PER_STEP: usize = 16;
/// Largest number of dice a roll may specify. A critical hit doubles the dice, and the rules
/// engine refuses more than 100, so the importer stops at half that.
const MAX_DICE_COUNT: u32 = 50;
/// The only die sizes the rules engine accepts.
const VALID_DICE_SIDES: [u32; 9] = [2, 3, 4, 6, 8, 10, 12, 20, 100];
/// Largest magnitude allowed for a to-hit or damage bonus.
const MAX_BONUS_MAGNITUDE: i32 = 100_000;
/// Largest distance (a reach, a range, an area size or width) the server accepts.
const MAX_DISTANCE_FEET: f32 = 100_000.0;

/// Builds `Creature.abilities` and `Creature.resources` from one monster payload, in file order:
/// traits, then actions, bonus actions, reactions, legendary actions and spellcasting.
pub(crate) fn build(
    monster: &Value,
    report: &mut Vec<ReportEntry>,
) -> (Vec<Ability>, Vec<Resource>) {
    let mut ids: HashSet<String> = HashSet::new();
    let mut abilities = Vec::new();
    let mut resources = Vec::new();

    for (array_key, cost) in [
        ("traits", ActionCost::Passive),
        ("actions", ActionCost::Action),
        ("bonus_actions", ActionCost::BonusAction),
        ("reactions", ActionCost::Reaction),
    ] {
        for entry in array(monster, array_key) {
            if let Some(a) = action_ability(entry, cost, &mut ids, report, array_key) {
                abilities.push(a);
            }
        }
    }

    if let Some(legendary) = monster.get("legendary_actions").filter(|v| !v.is_null()) {
        legendary_actions(legendary, &mut ids, report, &mut abilities, &mut resources);
    }
    if let Some(spellcasting) = monster.get("spellcasting").filter(|v| !v.is_null()) {
        spellcasting_abilities(
            spellcasting,
            &mut ids,
            report,
            &mut abilities,
            &mut resources,
        );
    }

    // A later resource with a key already seen is dropped and reported rather than kept: two
    // "slots" entries at the same level, or two spells that slug to the same per-day key, would
    // otherwise create a second live pool that `spend_resource` can never reach (it uses the
    // first match), silently stranding whatever ability points at the dropped one.
    let mut seen_resource_keys = HashSet::new();
    resources.retain(|r| {
        if seen_resource_keys.insert(r.key.clone()) {
            true
        } else {
            report.push(ReportEntry {
                field: format!("resources.{}", r.key),
                reason: "duplicate resource key; later entry dropped".to_string(),
            });
            false
        }
    });

    if resources.len() > MAX_RESOURCES {
        let dropped = resources.len() - MAX_RESOURCES;
        resources.truncate(MAX_RESOURCES);
        report.push(ReportEntry {
            field: "resources".to_string(),
            reason: format!("{dropped} resources beyond the {MAX_RESOURCES} cap were dropped"),
        });
    }

    // Now that `resources` is final (deduped and capped), drop any ability whose resource_key
    // no longer resolves to one -- otherwise it would always fail server-side with
    // not_enough_resource, with nothing in the report to say why.
    let valid_keys: HashSet<&str> = resources.iter().map(|r| r.key.as_str()).collect();
    abilities.retain(|a| {
        if a.resource_key.is_empty() || valid_keys.contains(a.resource_key.as_str()) {
            true
        } else {
            report.push(ReportEntry {
                field: a.name.clone(),
                reason: format!(
                    "its resource \"{}\" was dropped; ability skipped",
                    a.resource_key
                ),
            });
            false
        }
    });

    if abilities.len() > MAX_ABILITIES {
        let dropped = abilities.len() - MAX_ABILITIES;
        abilities.truncate(MAX_ABILITIES);
        report.push(ReportEntry {
            field: "abilities".to_string(),
            reason: format!("{dropped} abilities beyond the {MAX_ABILITIES} cap were dropped"),
        });
    }

    (abilities, resources)
}

fn array<'a>(monster: &'a Value, key: &str) -> &'a [Value] {
    monster
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// A slug of `name`: lower case, with every run of non-alphanumeric characters collapsed to one
/// `-` (leading/trailing dashes trimmed). Matches the convention already used in
/// `contracts/fixtures/characters/` ("Second Wind" -> "second-wind", "Fighting Style: Defense" ->
/// "fighting-style-defense").
fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// A spell name to a resource key fragment: lower case, runs of other characters collapsed to a
/// single `_` (MAPPING.md: `"Mage Hand"` -> `"mage_hand"`). Distinct from [`slug`]'s dashes,
/// which are for `ability_id` only -- a resource key is `spell_slot_1`/`legendary_actions`
/// shaped, underscore throughout.
fn resource_slug(name: &str) -> String {
    let mut out = String::new();
    let mut prev_underscore = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore && !out.is_empty() {
            out.push('_');
            prev_underscore = true;
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

/// `ability_id`, unique within the creature: a second "Claw" gets `claw-2`, a third `claw-3`. An
/// empty slug (a name with no alphanumeric characters at all, like `"!!!"`) gets the base
/// `"ability"` instead of an empty string, so it is never confused with "no id set".
///
/// Tracks every id actually *issued* (not a per-base counter): counting per base alone lets two
/// different source names collide on the same formatted id -- `["Claw", "Claw", "Claw 2"]` would
/// count `"claw"` to 2 and format `"claw-2"`, which is also exactly what `"Claw 2"` slugs to on
/// its own, producing the same id twice. Checking the real set of issued ids and bumping the
/// suffix until one is free closes that gap for any combination of names, not just this one.
fn unique_id(ids: &mut HashSet<String>, name: &str) -> String {
    let mut base = slug(name);
    if base.is_empty() {
        base = "ability".to_string();
    }
    if ids.insert(base.clone()) {
        return base;
    }
    let mut suffix = 2;
    loop {
        let candidate = format!("{base}-{suffix}");
        if ids.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}

fn provenance() -> Provenance {
    Provenance {
        source: "creature-cauldron".to_string(),
        ..Default::default()
    }
}

fn required_name<'a>(
    entry: &'a Value,
    report: &mut Vec<ReportEntry>,
    array_key: &str,
) -> Option<&'a str> {
    match optional_str(entry, "name") {
        Some(n) => Some(n),
        None => {
            report.push(ReportEntry {
                field: format!("{array_key}[]"),
                reason: "entry has no name; skipped".to_string(),
            });
            None
        }
    }
}

/// `value.get(key)` as an `i32`, distinguishing "the key is absent" from "the key is present but
/// not a whole number the server can use" (the wrong JSON type, a decimal, or a number outside
/// `i32`'s range) -- `optional_i32` alone collapses both into `None`, which previously produced
/// the misleading report "missing to_hit" for a `to_hit` that was very much present, just
/// malformed.
enum IntField {
    Missing,
    Invalid,
    Value(i32),
}

fn int_field(value: &Value, key: &str) -> IntField {
    match value.get(key) {
        None | Some(Value::Null) => IntField::Missing,
        Some(_) => match optional_i32(value, key) {
            Some(n) => IntField::Value(n),
            None => IntField::Invalid,
        },
    }
}

/// `recharge.min`, bounded to 2..=6 (a die roll of 1 would never trigger, and nothing recharges
/// above a 6). Out-of-range values are clamped and reported rather than kept as-is.
fn recharge(entry: &Value, name: &str, report: &mut Vec<ReportEntry>) -> Option<Recharge> {
    let min = entry.get("recharge").and_then(|r| optional_i32(r, "min"))?;
    let clamped = min.clamp(2, 6);
    if clamped != min {
        report.push(ReportEntry {
            field: format!("{name}.recharge.min"),
            reason: format!("{min} is outside 2 to 6; clamped to {clamped}"),
        });
    }
    Some(Recharge {
        min_roll: clamped as u32,
    })
}

/// Prose in `effects_text`, when present, is never parsed into a condition: it is appended to
/// the ability's description and reported as not imported.
fn effects_text_description(entry: &Value, name: &str, report: &mut Vec<ReportEntry>) -> String {
    match optional_str(entry, "effects_text") {
        Some(text) if !text.is_empty() => {
            report.push(ReportEntry {
                field: format!("{name}.effects_text"),
                reason: "effect not imported".to_string(),
            });
            text.to_string()
        }
        _ => String::new(),
    }
}

/// `{dice}+{bonus}` / `{dice}{bonus}` / `{dice}`, per MAPPING.md: a positive bonus gets a `+`
/// sign, a negative one keeps its own `-`, and a zero bonus adds no suffix at all.
fn dice_string(dice: &str, bonus: i32) -> String {
    match bonus.cmp(&0) {
        std::cmp::Ordering::Greater => format!("{dice}+{bonus}"),
        std::cmp::Ordering::Less => format!("{dice}{bonus}"),
        std::cmp::Ordering::Equal => dice.to_string(),
    }
}

/// Whether `dice` is a plain `NdS` expression the rules engine can actually roll: `N` from 1 to
/// [`MAX_DICE_COUNT`], `S` one of [`VALID_DICE_SIDES`], both written as plain ASCII digits only
/// -- `u32::parse` alone would also accept a leading `+` (`"+1d6"`, `"1d+6"`), which the server
/// can't parse as a die roll, so every character on each side is checked by hand first. No regex
/// or string slicing beyond a single `split_once` -- a non-ASCII name elsewhere in the file still
/// can't make this panic.
fn is_valid_dice(dice: &str) -> bool {
    let Some((count, sides)) = dice.split_once(['d', 'D']) else {
        return false;
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(count) || !all_digits(sides) {
        return false;
    }
    let Ok(count) = count.parse::<u32>() else {
        return false;
    };
    let Ok(sides) = sides.parse::<u32>() else {
        return false;
    };
    (1..=MAX_DICE_COUNT).contains(&count) && VALID_DICE_SIDES.contains(&sides)
}

fn valid_bonus(n: i32) -> bool {
    n.unsigned_abs() <= MAX_BONUS_MAGNITUDE as u32
}

/// A list of damage rolls. `None` means the whole ability must be skipped: a roll with no dice,
/// an unrollable dice expression, a bonus outside [`MAX_BONUS_MAGNITUDE`], more than
/// [`MAX_DAMAGE_PARTS_PER_STEP`] rolls, or a `damage`/`on_fail` value that is present but not a
/// list at all, would otherwise let a crafted file produce a `Creature` the server rejects
/// outright, with nothing in the report to say why. An unknown damage *type* is different --
/// that roll alone is reported and dropped, since the rest of the ability is still usable
/// without it.
fn damage_parts(
    value: Option<&Value>,
    name: &str,
    report: &mut Vec<ReportEntry>,
) -> Option<Vec<DamagePart>> {
    let list = match value {
        None | Some(Value::Null) => return Some(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => {
            report.push(ReportEntry {
                field: format!("{name}.damage"),
                reason: "is not a list; ability skipped".to_string(),
            });
            return None;
        }
    };
    let mut parts = Vec::with_capacity(list.len());
    for roll in list {
        let Some(dice) = roll.get("dice").and_then(Value::as_str) else {
            report.push(ReportEntry {
                field: format!("{name}.damage"),
                reason: "a damage roll has no dice; ability skipped".to_string(),
            });
            return None;
        };
        if !is_valid_dice(dice) {
            report.push(ReportEntry {
                field: format!("{name}.damage"),
                reason: format!("\"{dice}\" is not a rollable dice expression; ability skipped"),
            });
            return None;
        }
        let bonus = match int_field(roll, "bonus") {
            IntField::Missing => 0,
            IntField::Value(n) => n,
            IntField::Invalid => {
                report.push(ReportEntry {
                    field: format!("{name}.damage"),
                    reason: "bonus is not a whole number; using 0".to_string(),
                });
                0
            }
        };
        if !valid_bonus(bonus) {
            report.push(ReportEntry {
                field: format!("{name}.damage"),
                reason: format!("bonus {bonus} is too large; ability skipped"),
            });
            return None;
        }
        let type_name = roll.get("type").and_then(Value::as_str).unwrap_or("");
        match damage_type(type_name) {
            Some(d) => parts.push(DamagePart {
                dice: dice_string(dice, bonus),
                r#type: d as i32,
            }),
            None => {
                report.push(ReportEntry {
                    field: format!("{name}.damage"),
                    reason: format!("{type_name} is not a known damage type"),
                });
            }
        }
    }
    if parts.len() > MAX_DAMAGE_PARTS_PER_STEP {
        report.push(ReportEntry {
            field: format!("{name}.damage"),
            reason: format!("more than {MAX_DAMAGE_PARTS_PER_STEP} damage rolls; ability skipped"),
        });
        return None;
    }
    Some(parts)
}

/// A finite distance in feet, 0 to `max`. `1e39` (parses but overflows `f32` to infinity), `-30`
/// and anything past the server's own limit are all rejected the same way `bounded_speed` rejects
/// a bad movement speed, since nothing here is meant to express "no limit" or "behind you".
fn finite_distance(raw: f32, max: f32, field: String, report: &mut Vec<ReportEntry>) -> f32 {
    if raw.is_finite() && (0.0..=max).contains(&raw) {
        raw
    } else {
        report.push(ReportEntry {
            field,
            reason: format!("{raw} is not a finite distance of 0 to {max}; using 0"),
        });
        0.0
    }
}

/// `Targeting` for an attack action: always `TARGET_SHAPE_CREATURES`. `max_targets` is 1 only
/// when Cauldron's wording is exactly "one target"; any other wording is reported and left
/// unset (0) rather than guessed at.
fn attack_targeting(attack: &Value, name: &str, report: &mut Vec<ReportEntry>) -> Targeting {
    let raw_range = optional_f32(attack, "reach")
        .or_else(|| attack.get("range").and_then(|r| optional_f32(r, "normal")))
        .unwrap_or(0.0);
    let range_feet = finite_distance(
        raw_range,
        MAX_DISTANCE_FEET,
        format!("{name}.attack.range"),
        report,
    );
    let raw_long = attack
        .get("range")
        .and_then(|r| optional_f32(r, "long"))
        .unwrap_or(0.0);
    let long_range_feet = finite_distance(
        raw_long,
        MAX_DISTANCE_FEET,
        format!("{name}.attack.range.long"),
        report,
    );
    let targets = optional_str(attack, "targets").unwrap_or("");
    let max_targets = if targets == "one target" {
        1
    } else {
        report.push(ReportEntry {
            field: format!("{name}.attack.targets"),
            reason: format!(
                "targets wording \"{targets}\" is not \"one target\"; max_targets left unset"
            ),
        });
        0
    };
    Targeting {
        shape: TargetShape::Creatures as i32,
        range_feet,
        long_range_feet,
        max_targets,
        ..Default::default()
    }
}

/// `Targeting` for a save action's `area` (cone/line/cube/sphere; Cauldron's "radius" is a
/// sphere, confirmed with @Henry-theBinaryBuddies in MAPPING.md). No sample has a save ability
/// with no `area` at all; absent, this falls back to a single-creature target rather than
/// guessing a shape, and is reported since that fallback is itself a guess.
fn save_targeting(area: Option<&Value>, name: &str, report: &mut Vec<ReportEntry>) -> Targeting {
    let Some(area) = area else {
        report.push(ReportEntry {
            field: format!("{name}.area"),
            reason: "no area; defaulted to a single target".to_string(),
        });
        return Targeting {
            shape: TargetShape::Creatures as i32,
            max_targets: 1,
            ..Default::default()
        };
    };
    let shape_str = optional_str(area, "shape").unwrap_or("");
    let shape = match shape_str {
        "cone" => Some(TargetShape::Cone),
        "line" => Some(TargetShape::Line),
        "cube" => Some(TargetShape::Cube),
        "radius" | "sphere" => Some(TargetShape::Sphere),
        _ => None,
    };
    let size_feet = finite_distance(
        optional_f32(area, "size").unwrap_or(0.0),
        MAX_DISTANCE_FEET,
        format!("{name}.area.size"),
        report,
    );
    let width_feet = finite_distance(
        optional_f32(area, "width").unwrap_or(0.0),
        MAX_DISTANCE_FEET,
        format!("{name}.area.width"),
        report,
    );
    match shape {
        Some(shape) => Targeting {
            shape: shape as i32,
            size_feet,
            width_feet,
            ..Default::default()
        },
        None => {
            report.push(ReportEntry {
                field: format!("{name}.area.shape"),
                reason: format!("\"{shape_str}\" is not a known area shape"),
            });
            Targeting::default()
        }
    }
}

type AbilityFields = (String, Vec<tt_contracts::v1::EffectStep>, Option<Targeting>);

fn attack_fields(
    entry: &Value,
    name: &str,
    report: &mut Vec<ReportEntry>,
) -> Option<AbilityFields> {
    let Some(attack) = entry.get("attack") else {
        report.push(ReportEntry {
            field: name.to_string(),
            reason: "attack action has no \"attack\" object; skipped".to_string(),
        });
        return None;
    };
    let to_hit = match int_field(attack, "to_hit") {
        IntField::Value(n) => n,
        IntField::Missing => {
            report.push(ReportEntry {
                field: format!("{name}.attack.to_hit"),
                reason: "missing to_hit; ability skipped".to_string(),
            });
            return None;
        }
        IntField::Invalid => {
            report.push(ReportEntry {
                field: format!("{name}.attack.to_hit"),
                reason: "to_hit is not a whole number; ability skipped".to_string(),
            });
            return None;
        }
    };
    if !valid_bonus(to_hit) {
        report.push(ReportEntry {
            field: format!("{name}.attack.to_hit"),
            reason: format!("to_hit {to_hit} is too large; ability skipped"),
        });
        return None;
    }
    let damage = damage_parts(entry.get("damage"), name, report)?;
    let targeting = attack_targeting(attack, name, report);
    let description = effects_text_description(entry, name, report);
    let step = tt_contracts::v1::EffectStep {
        step: Some(effect_step::Step::Attack(AttackStep {
            to_hit_bonus: to_hit,
            damage,
        })),
    };
    Some((description, vec![step], Some(targeting)))
}

fn save_fields(entry: &Value, name: &str, report: &mut Vec<ReportEntry>) -> Option<AbilityFields> {
    let Some(save) = entry.get("save") else {
        report.push(ReportEntry {
            field: name.to_string(),
            reason: "save action has no \"save\" object; skipped".to_string(),
        });
        return None;
    };
    let ability_str = optional_str(save, "ability").unwrap_or("");
    let Some((_, _, ability_score)) = SIX_ABILITIES.iter().find(|(k, _, _)| *k == ability_str)
    else {
        report.push(ReportEntry {
            field: format!("{name}.save.ability"),
            reason: format!("\"{ability_str}\" is not a known ability; ability skipped"),
        });
        return None;
    };
    let Some(dc) = optional_i32(save, "dc") else {
        report.push(ReportEntry {
            field: format!("{name}.save.dc"),
            reason: "missing dc; ability skipped".to_string(),
        });
        return None;
    };
    let damage = damage_parts(entry.get("on_fail"), name, report)?;
    let on_success = optional_str(entry, "on_success");
    let half_on_success = on_success == Some("half");
    if let Some(value) = on_success {
        if value != "half" && value != "none" {
            report.push(ReportEntry {
                field: format!("{name}.on_success"),
                reason: format!(
                    "\"{value}\" is neither \"half\" nor \"none\"; treated as no reduction"
                ),
            });
        }
    }
    let targeting = save_targeting(entry.get("area"), name, report);
    let description = effects_text_description(entry, name, report);
    let step = tt_contracts::v1::EffectStep {
        step: Some(effect_step::Step::Save(SaveStep {
            ability: *ability_score as i32,
            dc,
            damage,
            half_on_success,
        })),
    };
    Some((description, vec![step], Some(targeting)))
}

fn count_phrase(count: i32) -> String {
    match count {
        1 => "once".to_string(),
        2 => "twice".to_string(),
        n => format!("{n} times"),
    }
}

/// No `EffectStep` can express "use these other abilities, this many times each" (MAPPING.md gap
/// 5): a plain description built from `sequence`, always reported as resolved by hand. A `count`
/// of zero or less is nonsensical ("0 times") and is reported and treated as 1 rather than kept
/// as-is. An entry with no `action` is reported and dropped rather than silently skipped. `text`,
/// when the export sets it alongside `sequence`, has nowhere to go and is reported as dropped
/// rather than silently ignored.
fn multiattack_fields(entry: &Value, name: &str, report: &mut Vec<ReportEntry>) -> AbilityFields {
    let sequence = entry.get("sequence").and_then(Value::as_array);
    let mut parts = Vec::new();
    for s in sequence.into_iter().flatten() {
        let Some(action) = optional_str(s, "action") else {
            report.push(ReportEntry {
                field: format!("{name}.sequence"),
                reason: "an entry has no action; skipped".to_string(),
            });
            continue;
        };
        let count = optional_i32(s, "count").unwrap_or(1);
        let count = if count <= 0 {
            report.push(ReportEntry {
                field: format!("{name}.sequence.count"),
                reason: format!("{count} is not a valid count; using 1"),
            });
            1
        } else {
            count
        };
        parts.push(format!("{action} {}", count_phrase(count)));
    }
    report.push(ReportEntry {
        field: name.to_string(),
        reason: "multiattack resolved by hand".to_string(),
    });
    if let Some(text) = optional_str(entry, "text") {
        if !text.is_empty() {
            report.push(ReportEntry {
                field: format!("{name}.text"),
                reason: "multiattack text not imported".to_string(),
            });
        }
    }
    (parts.join(", then "), Vec::new(), None)
}

fn text_fields(entry: &Value) -> AbilityFields {
    (
        optional_str(entry, "text").unwrap_or("").to_string(),
        Vec::new(),
        None,
    )
}

/// One entry from `traits`, `actions`, `bonus_actions` or `reactions` -- traits are always
/// `kind: "text"`, the others are the hybrid action union (MAPPING.md). `None` means the entry
/// was reported and skipped; the rest of the file still imports. `ability_id` is minted only
/// once an entry has passed every check below, so a skipped entry never uses up a name a later,
/// valid entry of the same name could otherwise have claimed.
fn action_ability(
    entry: &Value,
    cost: ActionCost,
    ids: &mut HashSet<String>,
    report: &mut Vec<ReportEntry>,
    array_key: &str,
) -> Option<Ability> {
    let name = required_name(entry, report, array_key)?;
    let kind = optional_str(entry, "kind").unwrap_or("");
    let (description, steps, targeting) = match kind {
        "attack" => attack_fields(entry, name, report)?,
        "save" => save_fields(entry, name, report)?,
        "multiattack" => multiattack_fields(entry, name, report),
        "text" => text_fields(entry),
        other => {
            report.push(ReportEntry {
                field: name.to_string(),
                reason: format!("unknown action kind \"{other}\"; skipped"),
            });
            return None;
        }
    };
    let ability_id = unique_id(ids, name);
    Some(Ability {
        ability_id,
        name: name.to_string(),
        description,
        cost: cost as i32,
        resource_key: String::new(),
        resource_amount: 0,
        targeting,
        steps,
        provenance: Some(provenance()),
        recharge: recharge(entry, name, report),
        recharge_spent: false,
        spell_level: 0,
    })
}

fn legendary_actions(
    legendary: &Value,
    ids: &mut HashSet<String>,
    report: &mut Vec<ReportEntry>,
    abilities: &mut Vec<Ability>,
    resources: &mut Vec<Resource>,
) {
    let raw_per_round = optional_i32(legendary, "per_round").unwrap_or(0);
    let per_round = if raw_per_round < 0 {
        report.push(ReportEntry {
            field: "legendary_actions.per_round".to_string(),
            reason: format!("{raw_per_round} is negative; using 0"),
        });
        0
    } else {
        raw_per_round
    };
    resources.push(Resource {
        key: "legendary_actions".to_string(),
        label: "Legendary Actions".to_string(),
        current: per_round,
        max: per_round,
    });
    for option in array(legendary, "options") {
        let Some(name) = required_name(option, report, "legendary_actions.options") else {
            continue;
        };
        let raw_cost = optional_i32(option, "cost");
        let cost = match raw_cost {
            Some(c) if c > 0 => c,
            other => {
                report.push(ReportEntry {
                    field: format!("{name}.cost"),
                    reason: match other {
                        Some(c) => format!("{c} is not a positive cost; using 1"),
                        None => "missing cost; using 1".to_string(),
                    },
                });
                1
            }
        };
        let ability_id = unique_id(ids, name);
        abilities.push(Ability {
            ability_id,
            name: name.to_string(),
            description: optional_str(option, "text").unwrap_or("").to_string(),
            cost: ActionCost::Legendary as i32,
            resource_key: "legendary_actions".to_string(),
            resource_amount: cost,
            targeting: None,
            steps: Vec::new(),
            provenance: Some(provenance()),
            recharge: None,
            recharge_spent: false,
            spell_level: 0,
        });
    }
}

/// One spell, with no `EffectStep`: the export gives only its name, never its mechanical effect
/// (MAPPING.md's "Spellcasting" section). Always reported, since this is a permanent gap in
/// Creature Cauldron's own export, not something this importer could fill in. A spell's `note`
/// has nowhere to go either, and is reported the same way rather than silently dropped.
fn spell_ability(
    spell: &Value,
    ids: &mut HashSet<String>,
    report: &mut Vec<ReportEntry>,
    abilities: &mut Vec<Ability>,
    resource_key: &str,
    resource_amount: i32,
    array_key: &str,
) {
    let Some(name) = required_name(spell, report, array_key) else {
        return;
    };
    report.push(ReportEntry {
        field: name.to_string(),
        reason: "spell effect not in the export".to_string(),
    });
    if let Some(note) = optional_str(spell, "note") {
        if !note.is_empty() {
            report.push(ReportEntry {
                field: format!("{name}.note"),
                reason: "spell note not imported".to_string(),
            });
        }
    }
    abilities.push(Ability {
        ability_id: unique_id(ids, name),
        name: name.to_string(),
        description: String::new(),
        cost: ActionCost::Action as i32,
        resource_key: resource_key.to_string(),
        resource_amount,
        targeting: None,
        steps: Vec::new(),
        provenance: Some(provenance()),
        recharge: None,
        recharge_spent: false,
        spell_level: 0,
    });
}

fn spellcasting_abilities(
    spellcasting: &Value,
    ids: &mut HashSet<String>,
    report: &mut Vec<ReportEntry>,
    abilities: &mut Vec<Ability>,
    resources: &mut Vec<Resource>,
) {
    let intro = optional_str(spellcasting, "intro").unwrap_or("");
    let footer = optional_str(spellcasting, "footer").unwrap_or("");
    let description = if footer.is_empty() {
        intro.to_string()
    } else {
        format!("{intro}\n\n{footer}")
    };
    if !description.is_empty() {
        abilities.push(Ability {
            ability_id: unique_id(ids, "Spellcasting"),
            name: "Spellcasting".to_string(),
            description,
            cost: ActionCost::Passive as i32,
            resource_key: String::new(),
            resource_amount: 0,
            targeting: None,
            steps: Vec::new(),
            provenance: Some(provenance()),
            recharge: None,
            recharge_spent: false,
            spell_level: 0,
        });
    }

    // `ability`/`dc`/`attack_bonus` describe a per-spell save DC and attack bonus that no spell
    // ability here has a step to carry (see the module doc comment) -- reported once, rather
    // than silently ignored, so their presence in the export isn't mistaken for "already used".
    for field in ["ability", "dc", "attack_bonus"] {
        if spellcasting.get(field).is_some_and(|v| !v.is_null()) {
            report.push(ReportEntry {
                field: format!("spellcasting.{field}"),
                reason: "no per-spell effect to attach this to; not imported".to_string(),
            });
        }
    }

    for spell in array(spellcasting, "cantrips") {
        spell_ability(
            spell,
            ids,
            report,
            abilities,
            "",
            0,
            "spellcasting.cantrips",
        );
    }
    for spell in array(spellcasting, "at_will") {
        spell_ability(spell, ids, report, abilities, "", 0, "spellcasting.at_will");
    }
    for level_entry in array(spellcasting, "slots") {
        let level = optional_i32(level_entry, "level").unwrap_or(0);
        if !(1..=9).contains(&level) {
            report.push(ReportEntry {
                field: "spellcasting.slots.level".to_string(),
                reason: format!("level {level} is outside 1 to 9; slot level skipped"),
            });
            continue;
        }
        let raw_slots = optional_i32(level_entry, "slots").unwrap_or(0);
        let slots = if raw_slots < 0 {
            report.push(ReportEntry {
                field: format!("spellcasting.slots.{level}"),
                reason: format!("{raw_slots} is negative; using 0"),
            });
            0
        } else {
            raw_slots
        };
        let key = format!("spell_slot_{level}");
        resources.push(Resource {
            key: key.clone(),
            label: format!("Level {level} Slots"),
            current: slots,
            max: slots,
        });
        for spell in array(level_entry, "spells") {
            spell_ability(
                spell,
                ids,
                report,
                abilities,
                &key,
                1,
                "spellcasting.slots.spells",
            );
        }
    }
    for per_day in array(spellcasting, "per_day") {
        let raw_uses = optional_i32(per_day, "uses").unwrap_or(0);
        let uses = if raw_uses < 0 {
            report.push(ReportEntry {
                field: "spellcasting.per_day.uses".to_string(),
                reason: format!("{raw_uses} is negative; using 0"),
            });
            0
        } else {
            raw_uses
        };
        let each = optional_bool(per_day, "each");
        let spells = array(per_day, "spells");
        if each {
            for spell in spells {
                let Some(spell_name) = optional_str(spell, "name") else {
                    report.push(ReportEntry {
                        field: "spellcasting.per_day.spells".to_string(),
                        reason: "a nameless spell was dropped".to_string(),
                    });
                    continue;
                };
                let key = format!("{}_per_day", resource_slug(spell_name));
                resources.push(Resource {
                    key: key.clone(),
                    label: spell_name.to_string(),
                    current: uses,
                    max: uses,
                });
                spell_ability(
                    spell,
                    ids,
                    report,
                    abilities,
                    &key,
                    1,
                    "spellcasting.per_day.spells",
                );
            }
        } else {
            let names: Vec<&str> = spells
                .iter()
                .filter_map(|s| optional_str(s, "name"))
                .collect();
            if names.is_empty() {
                continue;
            }
            let key = format!(
                "{}_per_day",
                names
                    .iter()
                    .map(|n| resource_slug(n))
                    .collect::<Vec<_>>()
                    .join("_")
            );
            resources.push(Resource {
                key: key.clone(),
                label: names.join(" / "),
                current: uses,
                max: uses,
            });
            for spell in spells {
                spell_ability(
                    spell,
                    ids,
                    report,
                    abilities,
                    &key,
                    1,
                    "spellcasting.per_day.spells",
                );
            }
        }
    }
}
