//! Per-viewer filtering. Pure. EVERY message that leaves the server goes
//! through [`Campaign::snapshot_for`] or [`Campaign::event_for`].
//!
//! Where the contract is silent the more restrictive choice is made; the list
//! is in the crate README.

use tt_contracts::v1::{
    event, Creature, Encounter, Event, Role, RollResult, RollVisibility, Snapshot, Token, Warning,
};

use crate::campaign::Campaign;

/// Most events in `Snapshot.history` (#126).
pub const HISTORY_LIMIT: usize = 200;

/// Who is looking: a campaign member and their role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Viewer {
    pub user_id: String,
    pub role: Role,
}

impl Viewer {
    fn is_gm(&self) -> bool {
        self.role == Role::Gm
    }

    /// Players (not spectators) listed on a token control it.
    fn controls(&self, token: &Token) -> bool {
        match self.role {
            Role::Gm => true,
            Role::Player => token.controller_user_ids.contains(&self.user_id),
            _ => false,
        }
    }
}

impl Campaign {
    /// A copy of `token` with the fields `viewer` may not see left unset.
    /// There is no reveal mechanism in the contract yet, so hp, resources
    /// and spent recharge abilities are for the GM and controllers only. Condition timers keep `ends_round` and
    /// `at_end_of_turn`; for a non-GM viewer `source_token_id` is blanked
    /// when that token is hidden or gone (#133), and `encounter_id` when
    /// the encounter is gone or every combatant is hidden from them (#207),
    /// so neither names a hidden combatant or an encounter they have no
    /// copy of.
    fn redact_token(&self, token: &Token, viewer: &Viewer) -> Token {
        let mut t = token.clone();
        if !viewer.controls(token) {
            t.hp_current = None;
            t.hp_max = None;
            t.hp_temp = None;
            // Live resources and spent recharge abilities follow hp (#134).
            t.resources.clear();
            t.recharge_spent_ability_ids.clear();
        }
        if !viewer.is_gm() {
            for timer in &mut t.condition_timers {
                if !self
                    .token_by_id(&timer.source_token_id)
                    .is_some_and(|s| !s.hidden)
                {
                    timer.source_token_id.clear();
                }
                if !self
                    .encounters
                    .iter()
                    .find(|e| e.encounter_id == timer.encounter_id)
                    .is_some_and(|e| self.encounter_visible(e, viewer))
                {
                    timer.encounter_id.clear();
                }
            }
        }
        t
    }

    /// May this viewer see the sheet of the creature behind `token_id`? A
    /// token that is unknown, or has no sheet, is not.
    fn token_sheet_visible(&self, token_id: &str, viewer: &Viewer) -> bool {
        self.token_by_id(token_id)
            .and_then(|t| {
                self.creatures
                    .iter()
                    .find(|c| c.creature_id == t.creature_id)
            })
            .is_some_and(|c| self.creature_visible(c, viewer))
    }

    /// Clear what a roll made by a creature whose sheet `viewer` may not see
    /// would show of that sheet: dice, modifiers and notation (the total plus
    /// the die would give the modifier away). Everything else stays.
    fn redact_roll(&self, roll: &mut RollResult, viewer: &Viewer) {
        if roll.roller_creature_id.is_empty() {
            return;
        }
        let visible = self
            .creatures
            .iter()
            .find(|c| c.creature_id == roll.roller_creature_id)
            .is_some_and(|c| self.creature_visible(c, viewer));
        if !visible {
            roll.dice.clear();
            roll.modifiers.clear();
            roll.notation.clear();
        }
    }

    /// The result-card rules of #133 for a non-GM viewer, applied to the
    /// resolution inside `out` and to `out.warnings`. See the crate README.
    fn redact_resolution_event(&self, out: &mut Event, viewer: &Viewer) {
        let Some(event::Kind::ResolutionUpdated(ru)) = out.kind.as_mut() else {
            return;
        };
        let Some(res) = ru.resolution.as_mut() else {
            return;
        };
        let source_visible = self.token_sheet_visible(&res.source_token_id, viewer);
        for outcome in &mut res.outcomes {
            for roll in outcome
                .roll
                .iter_mut()
                .chain(outcome.damage_rolls.iter_mut())
                .chain(outcome.healing_rolls.iter_mut())
            {
                self.redact_roll(roll, viewer);
            }
            // `applied` against `rolled` shows resistances and immunities;
            // a token with no sheet has none to show.
            let has_sheet = self
                .token_by_id(&outcome.token_id)
                .is_some_and(|t| !t.creature_id.is_empty());
            if has_sheet && !self.token_sheet_visible(&outcome.token_id, viewer) {
                outcome.damage.clear();
            }
        }
        // Warnings about the source's sheet need the source's sheet;
        // `condition_immune` names a target token and needs that target's.
        let outcomes = res.outcomes.clone();
        let keep = |w: &Warning| match w.code.as_str() {
            "not_enough_resource" | "too_many_targets" | "out_of_range" | "ability_recharging" => {
                source_visible
            }
            "condition_immune" => outcomes
                .iter()
                .find(|o| w.message.starts_with(&format!("token {} ", o.token_id)))
                .is_some_and(|o| self.token_sheet_visible(&o.token_id, viewer)),
            _ => true,
        };
        res.warnings.retain(keep);
        out.warnings.retain(keep);
    }

    fn token_by_id(&self, token_id: &str) -> Option<&Token> {
        self.tokens.iter().find(|t| t.token_id == token_id)
    }

    /// May this viewer receive the full sheet of `creature`? The GM; the
    /// owner; and controllers of a visible token linked to it. Spectators
    /// never.
    fn creature_visible(&self, creature: &Creature, viewer: &Viewer) -> bool {
        match viewer.role {
            Role::Gm => true,
            Role::Player => {
                (!creature.owner_user_id.is_empty() && creature.owner_user_id == viewer.user_id)
                    || self.tokens.iter().any(|t| {
                        !t.hidden
                            && t.creature_id == creature.creature_id
                            && !t.creature_id.is_empty()
                            && viewer.controls(t)
                    })
            }
            _ => false,
        }
    }

    /// Non-GM viewers see an encounter (their copy of it, see
    /// [`Self::encounter_for_players`]) if at least one of its combatants is
    /// a known, non-hidden token (#207, ADR 0019).
    pub(crate) fn encounter_visible(&self, encounter: &Encounter, viewer: &Viewer) -> bool {
        viewer.is_gm() || self.encounter_visible_to_players(encounter)
    }

    /// The non-GM answer of [`Self::encounter_visible`]; it does not depend
    /// on which player.
    pub(crate) fn encounter_visible_to_players(&self, encounter: &Encounter) -> bool {
        encounter
            .combatants
            .iter()
            .any(|c| self.combatant_visible_to_players(&c.token_id))
    }

    fn combatant_visible_to_players(&self, token_id: &str) -> bool {
        self.token_by_id(token_id).is_some_and(|t| !t.hidden)
    }

    /// The copy of `encounter` every non-GM viewer receives (#207, ADR 0019):
    /// only the combatants whose token exists and is not hidden, in the same
    /// order, with `order` renumbered to the new list index. `turn_index`
    /// points at the current combatant in the copy, or equals the copy's
    /// length while a combatant left out of it has the turn. `None` when no
    /// combatant is kept. It does not depend on which player.
    pub(crate) fn encounter_for_players(&self, encounter: &Encounter) -> Option<Encounter> {
        let cur = encounter.turn_index as usize;
        let mut turn_index = None;
        let mut kept = Vec::with_capacity(encounter.combatants.len());
        for (i, c) in encounter.combatants.iter().enumerate() {
            if !self.combatant_visible_to_players(&c.token_id) {
                continue;
            }
            if i == cur {
                turn_index = Some(kept.len());
            }
            let mut c = c.clone();
            c.order = u32::try_from(kept.len()).unwrap_or(u32::MAX);
            kept.push(c);
        }
        if kept.is_empty() {
            return None;
        }
        let turn_index = turn_index.unwrap_or(kept.len());
        Some(Encounter {
            turn_index: u32::try_from(turn_index).unwrap_or(u32::MAX),
            combatants: kept,
            ..encounter.clone()
        })
    }

    /// Whose turn it is in `encounter`, as `viewer` sees it: the one source
    /// of that answer for the turn rule (#208, ADR 0018). The GM sees the
    /// full order. A non-GM viewer sees the current combatant of their copy
    /// ([`Self::encounter_for_players`]), so this is `None` when they get no
    /// copy, and also while a combatant left out of it has the turn (ADR
    /// 0019: no one is marked for them then). A `turn_index` that points at
    /// nobody (a seed encounter is not validated) is `None` too.
    pub(crate) fn turn_token_for<'a>(
        &self,
        encounter: &'a Encounter,
        viewer: &Viewer,
    ) -> Option<&'a str> {
        // The same answer as reading the current combatant of
        // `encounter_for_players`, without building the copy: the full
        // order's current combatant is in the copy exactly when it is
        // visible, and then it is the copy's current one.
        // `turn_token_for_matches_the_players_copy` pins the two together.
        let current = encounter.combatants.get(encounter.turn_index as usize)?;
        (viewer.is_gm() || self.combatant_visible_to_players(&current.token_id))
            .then_some(current.token_id.as_str())
    }

    /// Everything `viewer` may see, as of the current `seq`.
    pub fn snapshot_for(&self, viewer: &Viewer) -> Snapshot {
        Snapshot {
            seq: self.seq,
            user_id: viewer.user_id.clone(),
            role: viewer.role as i32,
            members: self.members.clone(),
            scenes: self.scenes.clone(),
            tokens: self
                .tokens
                .iter()
                .filter(|t| viewer.is_gm() || !t.hidden)
                .map(|t| self.redact_token(t, viewer))
                .collect(),
            creatures: self
                .creatures
                .iter()
                .filter(|c| self.creature_visible(c, viewer))
                .cloned()
                .collect(),
            encounters: if viewer.is_gm() {
                self.encounters.clone()
            } else {
                self.encounters
                    .iter()
                    .filter_map(|e| self.encounter_for_players(e))
                    .collect()
            },
            active_scene_id: self.active_scene_id.clone(),
            // Set by the socket layer, which owns the instance id.
            server_instance: String::new(),
            history: self.history_for(viewer),
        }
    }

    /// The chat log as `viewer` would have received it live: the last
    /// [`HISTORY_LIMIT`] chat, dice, result and undo-of-those events, oldest
    /// first, each through [`Self::event_for`] (so withheld and redacted
    /// exactly like live events).
    pub fn history_for(&self, viewer: &Viewer) -> Vec<Event> {
        let mut out: Vec<Event> = self
            .log
            .iter()
            .rev()
            .filter(|e| self.is_chat_log_event(e))
            .filter_map(|e| self.event_for(e, viewer))
            .take(HISTORY_LIMIT)
            .collect();
        out.reverse();
        out
    }

    /// Does the web chat log render this event? `EventUndone` counts only
    /// when it undoes a chat, dice or result event that is in the log.
    fn is_chat_log_event(&self, e: &Event) -> bool {
        match e.kind.as_ref() {
            Some(
                event::Kind::ChatPosted(_)
                | event::Kind::DiceRolled(_)
                | event::Kind::ResolutionUpdated(_),
            ) => true,
            Some(event::Kind::EventUndone(u)) => self
                .log
                .binary_search_by_key(&u.undone_seq, |o| o.seq)
                .ok()
                .is_some_and(|i| {
                    matches!(
                        self.log[i].kind,
                        Some(
                            event::Kind::ChatPosted(_)
                                | event::Kind::DiceRolled(_)
                                | event::Kind::ResolutionUpdated(_)
                        )
                    )
                }),
            _ => false,
        }
    }

    /// The events a client at `last_seq` missed, filtered for `viewer`, or
    /// `None` when a resume is not possible and a Snapshot is needed:
    /// `last_seq` is 0 or ahead of `seq`, or the log no longer holds every
    /// event after `last_seq` (checked by count, so a future bounded log
    /// falls back correctly). Role, members and the other Snapshot fields
    /// that events do not carry cannot change within one server instance
    /// today (members and roles are fixed at start-up), so a resume loses
    /// nothing by skipping the Snapshot.
    pub fn replay_since(&self, last_seq: u64, viewer: &Viewer) -> Option<Vec<Event>> {
        if last_seq == 0 || last_seq > self.seq {
            return None;
        }
        let start = self.log.partition_point(|e| e.seq <= last_seq);
        let missed = &self.log[start..];
        if missed.len() as u64 != self.seq - last_seq {
            return None;
        }
        Some(
            missed
                .iter()
                .filter_map(|e| self.event_for(e, viewer))
                .collect(),
        )
    }

    /// May `viewer` receive `original`, an event that has been undone? As
    /// `event_for` with the current state, except a `TokenRemoved` whose token
    /// undo has put back: that is judged by the restored token, because the
    /// hidden flag kept for removed tokens is deleted on restore.
    fn undone_original_visible(&self, original: &Event, viewer: &Viewer) -> bool {
        if let Some(event::Kind::TokenRemoved(r)) = original.kind.as_ref() {
            if let Some(t) = self.token_by_id(&r.token_id) {
                return viewer.is_gm() || !t.hidden;
            }
        }
        self.event_for(original, viewer).is_some()
    }

    /// The version of `event` this viewer may receive, or `None`.
    pub fn event_for(&self, event: &Event, viewer: &Viewer) -> Option<Event> {
        let gm = viewer.is_gm();
        let allowed = match event.kind.as_ref()? {
            event::Kind::TokenUpserted(u) => {
                let token = u.token.as_ref()?;
                if token.hidden && !gm {
                    return None;
                }
                let mut out = event.clone();
                out.kind = Some(event::Kind::TokenUpserted(
                    tt_contracts::v1::TokenUpserted {
                        token: Some(self.redact_token(token, viewer)),
                    },
                ));
                // Warnings on a token event (`condition_immune`) describe the
                // creature's sheet: only for viewers who may see it.
                if !gm && !self.token_sheet_visible(&token.token_id, viewer) {
                    out.warnings.clear();
                }
                return Some(out);
            }
            // The token is gone, so the campaign kept whether it was hidden:
            // everyone for a visible token, the GM otherwise (also for an id
            // that was never removed through an intent).
            event::Kind::TokenRemoved(r) => {
                gm || self.removed_token_hidden.get(&r.token_id) == Some(&false)
            }
            // Unknown or hidden tokens: GM only.
            event::Kind::TokenMoved(m) => {
                gm || self.token_by_id(&m.token_id).is_some_and(|t| !t.hidden)
            }
            event::Kind::ChatPosted(_) => true,
            // Only an explicit PUBLIC roll is shared.
            event::Kind::DiceRolled(d) => {
                if gm {
                    true
                } else {
                    let r = d.roll.as_ref()?;
                    if r.visibility != RollVisibility::Public as i32 {
                        return None;
                    }
                    // A public roll of a creature the viewer cannot see (a
                    // monster's initiative) loses its dice and modifiers.
                    let mut out = event.clone();
                    if let Some(event::Kind::DiceRolled(dr)) = out.kind.as_mut() {
                        if let Some(roll) = dr.roll.as_mut() {
                            self.redact_roll(roll, viewer);
                        }
                    }
                    return Some(out);
                }
            }
            // A non-GM gets their copy (#207), or nothing when they have no
            // copy or the update left their copy unchanged (decided when the
            // event was applied, see `withheld_from_players`).
            event::Kind::EncounterUpdated(u) => {
                if gm {
                    true
                } else {
                    if self.withheld_from_players.contains(&event.seq) {
                        return None;
                    }
                    let copy = self.encounter_for_players(u.encounter.as_ref()?)?;
                    let mut out = event.clone();
                    out.kind = Some(event::Kind::EncounterUpdated(
                        tt_contracts::v1::EncounterUpdated {
                            encounter: Some(copy),
                        },
                    ));
                    return Some(out);
                }
            }
            // The campaign kept, when the encounter ended, whether players
            // had a copy of it (at least one visible combatant). Unknown
            // ids: GM only.
            event::Kind::EncounterEnded(e) => {
                gm || self.removed_encounter_visible.get(&e.encounter_id) == Some(&true)
            }
            // Player rolls are public (ADR 0006): everyone sees a resolution
            // unless its source or any target token is hidden (or unknown).
            event::Kind::ResolutionUpdated(u) => {
                if gm {
                    true
                } else {
                    let r = u.resolution.as_ref()?;
                    let visible = |id: &str| self.token_by_id(id).is_some_and(|t| !t.hidden);
                    if !(visible(&r.source_token_id)
                        && r.outcomes.iter().all(|o| visible(&o.token_id)))
                    {
                        return None;
                    }
                    let mut out = event.clone();
                    self.redact_resolution_event(&mut out, viewer);
                    return Some(out);
                }
            }
            // Exactly the viewers who may receive the undone original,
            // filtered with the current state. An original not in the log
            // is GM only.
            event::Kind::EventUndone(u) => {
                gm || self
                    .log
                    .binary_search_by_key(&u.undone_seq, |e| e.seq)
                    .ok()
                    .is_some_and(|i| self.undone_original_visible(&self.log[i], viewer))
            }
            event::Kind::CreatureUpserted(c) => c
                .creature
                .as_ref()
                .is_some_and(|c| self.creature_visible(c, viewer)),
            event::Kind::SceneUpserted(_) => true,
            // A ping is for everyone (#218).
            event::Kind::Pinged(_) => true,
        };
        allowed.then(|| event.clone())
    }
}
