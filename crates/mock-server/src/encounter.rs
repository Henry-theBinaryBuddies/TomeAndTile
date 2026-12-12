//! Encounter intents: start, end turn, set initiative, end. The mock tracks no
//! condition timers, so ending a turn or an encounter never touches a token.

use tt_contracts::v1::{
    event, Combatant, DiceRolled, Encounter, EncounterEnded, EncounterUpdated, EndEncounterIntent,
    EndTurnIntent, Modifier, RollMode, RollPurpose, RollVisibility, SetInitiativeIntent,
    StartEncounterIntent,
};

use crate::dice::{self, Notation};
use crate::{not_permitted, Game, Group, Rejection, GM_USER};

fn updated(encounter: &Encounter) -> Group {
    Group::one(event::Kind::EncounterUpdated(EncounterUpdated {
        encounter: Some(encounter.clone()),
    }))
}

/// Sort into turn order after `SetInitiativeIntent`: higher initiative first,
/// then lower `order`. Stable, so equal keys keep their list order. Renumbers
/// `order` to the new positions 0..n-1 (the GM's own value only decided the
/// sort), as the real server does.
fn sort_combatants(combatants: &mut [Combatant]) {
    combatants.sort_by(|a, b| b.initiative.cmp(&a.initiative).then(a.order.cmp(&b.order)));
    renumber(combatants);
}

fn renumber(combatants: &mut [Combatant]) {
    for (i, c) in combatants.iter_mut().enumerate() {
        c.order = u32::try_from(i).unwrap_or(u32::MAX);
    }
}

impl Game {
    /// Whose turn it is in `encounter` as players see it, as `turn_token_for`
    /// in `tt-server` (#208): the current combatant if its token is visible,
    /// `None` while a hidden combatant has the turn (players see no one
    /// marked, ADR 0019) or `turn_index` points at nobody.
    pub(crate) fn players_turn_token<'a>(&self, encounter: &'a Encounter) -> Option<&'a str> {
        let current = encounter.combatants.get(encounter.turn_index as usize)?;
        self.token_visible(&current.token_id)
            .then_some(current.token_id.as_str())
    }

    /// The turn rule for `MoveTokenIntent` (#208, ADR 0018), the one piece of
    /// rules the mock keeps, for parity: a player's token that an encounter
    /// lists moves only on its turn. The GM and tokens no encounter lists are
    /// never refused.
    pub(crate) fn check_move_turn(&self, user_id: &str, token_id: &str) -> Result<(), Rejection> {
        if user_id == GM_USER {
            return Ok(());
        }
        let listed = self
            .encounters
            .iter()
            .find(|e| e.combatants.iter().any(|c| c.token_id == token_id));
        match listed {
            Some(e) if self.players_turn_token(e) != Some(token_id) => {
                Err(("not_your_turn", "it is not this token's turn".to_string()))
            }
            _ => Ok(()),
        }
    }

    fn encounter_index(&self, encounter_id: &str) -> Result<usize, Rejection> {
        self.encounters
            .iter()
            .position(|e| e.encounter_id == encounter_id)
            .ok_or((
                "unknown_encounter",
                format!("no encounter {encounter_id:?}"),
            ))
    }

    pub(crate) fn start_encounter(
        &mut self,
        user_id: &str,
        s: &StartEncounterIntent,
    ) -> Result<Group, Rejection> {
        self.gm_only(user_id, "only the GM may start an encounter")?;
        if !self
            .template
            .scenes
            .iter()
            .any(|sc| sc.scene_id == s.scene_id)
        {
            return Err(("unknown_scene", format!("no scene {:?}", s.scene_id)));
        }
        if s.token_ids.is_empty() {
            return Err((
                "no_combatants",
                "an encounter needs at least one token".to_string(),
            ));
        }
        let mut ids: Vec<&String> = Vec::new();
        for id in &s.token_ids {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        for id in &ids {
            if !self
                .tokens
                .iter()
                .any(|t| &t.token_id == *id && t.scene_id == s.scene_id)
            {
                return Err((
                    "unknown_token",
                    format!("token {id:?} does not exist on that scene"),
                ));
            }
        }
        if self.encounters.iter().any(|e| e.scene_id == s.scene_id) {
            return Err((
                "encounter_running",
                "the scene already has a running encounter".to_string(),
            ));
        }

        // Each DiceRolled is the next event, so its seq names its roll.
        let mut events = Vec::new();
        // (initiative, initiative_bonus, list position, combatant)
        let mut entries: Vec<(i32, i32, usize, Combatant)> = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            let token = self.tokens.iter().find(|t| &t.token_id == *id);
            let (name, creature_id) = token
                .map(|t| (t.name.clone(), t.creature_id.clone()))
                .unwrap_or_default();
            // A hidden combatant's roll is the GM's alone (as in the real
            // server, #207).
            let visibility = if token.is_some_and(|t| t.hidden) {
                RollVisibility::GmOnly
            } else {
                RollVisibility::Public
            };
            let bonus = self
                .template
                .creatures
                .iter()
                .find(|c| !creature_id.is_empty() && c.creature_id == creature_id)
                .map_or(0, |c| c.initiative_bonus);
            let seq = self.seq + 1 + u64::try_from(i).unwrap_or(0);
            let mut roll = dice::roll(
                self.rng.as_mut(),
                &Notation::initiative(bonus),
                RollMode::Normal,
                format!("roll-{seq}"),
                user_id,
                format!("{name} initiative"),
            );
            roll.purpose = RollPurpose::Initiative as i32;
            roll.roller_creature_id = creature_id;
            roll.visibility = visibility as i32;
            // The bonus is named for what it is, as the real server does.
            roll.modifiers = if bonus == 0 {
                Vec::new()
            } else {
                vec![Modifier {
                    source: "initiative".to_string(),
                    value: bonus,
                }]
            };
            entries.push((
                roll.total,
                bonus,
                i,
                Combatant {
                    token_id: (*id).clone(),
                    initiative: roll.total,
                    ..Default::default()
                },
            ));
            events.push((
                event::Kind::DiceRolled(DiceRolled { roll: Some(roll) }),
                Vec::new(),
            ));
        }
        // Turn order: initiative, then initiative_bonus (both highest first),
        // then the order the ids were listed in.
        entries.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
        let mut combatants: Vec<Combatant> = entries.into_iter().map(|e| e.3).collect();
        renumber(&mut combatants);
        self.next_encounter += 1;
        let encounter = Encounter {
            encounter_id: format!("encounter-{}", self.next_encounter),
            scene_id: s.scene_id.clone(),
            round: 1,
            turn_index: 0,
            combatants,
        };
        events.push((
            event::Kind::EncounterUpdated(EncounterUpdated {
                encounter: Some(encounter.clone()),
            }),
            Vec::new(),
        ));
        self.encounters.push(encounter);
        Ok(Group { events, undo: None })
    }

    pub(crate) fn end_turn(
        &mut self,
        user_id: &str,
        e: &EndTurnIntent,
    ) -> Result<Group, Rejection> {
        // The sender's right depends on the encounter. A GM naming a missing
        // one gets `unknown_encounter`; a player gets `not_permitted` for a
        // missing one, one they cannot see (every combatant is hidden) and one
        // whose current combatant they do not control (which includes every
        // hidden combatant's turn), as in the real server.
        let is_gm = user_id == GM_USER;
        let found = self
            .encounters
            .iter()
            .position(|x| x.encounter_id == e.encounter_id)
            .filter(|i| is_gm || self.encounter_visible_to_players(&self.encounters[*i]));
        let Some(index) = found else {
            return Err(if is_gm {
                (
                    "unknown_encounter",
                    format!("no encounter {:?}", e.encounter_id),
                )
            } else {
                not_permitted("you may not end that turn")
            });
        };
        let encounter = &self.encounters[index];
        let current = encounter
            .combatants
            .get(encounter.turn_index as usize)
            .map(|c| c.token_id.as_str())
            .unwrap_or_default();
        let may = is_gm
            || self.tokens.iter().any(|t| {
                t.token_id == current
                    && !t.hidden
                    && t.controller_user_ids.iter().any(|u| u == user_id)
            });
        if !may {
            // One message for every refusal, as the real server: a hidden
            // turn reads like any other turn the player does not control.
            return Err(not_permitted("you may not end that turn"));
        }
        let encounter = &mut self.encounters[index];
        encounter.turn_index += 1;
        if encounter.turn_index as usize >= encounter.combatants.len() {
            encounter.turn_index = 0;
            encounter.round += 1;
        }
        Ok(updated(encounter))
    }

    pub(crate) fn set_initiative(
        &mut self,
        user_id: &str,
        s: &SetInitiativeIntent,
    ) -> Result<Group, Rejection> {
        self.gm_only(user_id, "only the GM may set initiative")?;
        let index = self.encounter_index(&s.encounter_id)?;
        let encounter = &mut self.encounters[index];
        let Some(target) = encounter
            .combatants
            .iter()
            .position(|c| c.token_id == s.token_id)
        else {
            return Err((
                "unknown_combatant",
                format!("token {:?} is not in the encounter", s.token_id),
            ));
        };
        let current = encounter
            .combatants
            .get(encounter.turn_index as usize)
            .map(|c| c.token_id.clone())
            .unwrap_or_default();
        encounter.combatants[target].initiative = s.initiative;
        encounter.combatants[target].order = s.order;
        sort_combatants(&mut encounter.combatants);
        if let Some(i) = encounter
            .combatants
            .iter()
            .position(|c| c.token_id == current)
        {
            encounter.turn_index = u32::try_from(i).unwrap_or(0);
        }
        Ok(updated(encounter))
    }

    pub(crate) fn end_encounter(
        &mut self,
        user_id: &str,
        e: &EndEncounterIntent,
    ) -> Result<Group, Rejection> {
        self.gm_only(user_id, "only the GM may end an encounter")?;
        let index = self.encounter_index(&e.encounter_id)?;
        let ended = self.encounters.remove(index);
        self.removed_encounter_visible.insert(
            ended.encounter_id.clone(),
            self.encounter_visible_to_players(&ended),
        );
        Ok(Group::one(event::Kind::EncounterEnded(EncounterEnded {
            encounter_id: ended.encounter_id,
        })))
    }
}
