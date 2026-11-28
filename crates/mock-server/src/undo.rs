//! `UndoIntent`: reverse the latest undoable group by restoring the tokens it
//! changed. The mock keeps no dependency check; see the README.

use tt_contracts::v1::{
    event, CreatureUpserted, EventUndone, Token, TokenMoved, TokenRemoved, TokenUpserted,
    UndoIntent,
};

use crate::{not_permitted, Game, Group, Rejection};

/// One token's state before a group changed it.
pub(crate) struct Before {
    pub token_id: String,
    /// `None`: the group created the token.
    pub token: Option<Token>,
}

/// What undoing an undoable group restores.
pub(crate) struct UndoRecord {
    /// A move is undone with `TokenMoved`, everything else with an upsert.
    pub moved: bool,
    pub before: Vec<Before>,
}

pub(crate) struct UndoGroup {
    pub first_seq: u64,
    pub record: UndoRecord,
}

/// The seq range of one intent's events.
pub(crate) struct GroupRange {
    pub first: u64,
    pub last: u64,
    pub undoable: bool,
    pub undone: bool,
}

impl Game {
    pub(crate) fn undo(&mut self, user_id: &str, u: &UndoIntent) -> Result<Group, Rejection> {
        self.gm_only(user_id, "only the GM may undo")?;
        let seq = u.event_seq;
        let pos = self.groups.partition_point(|g| g.last < seq);
        let range = self
            .groups
            .get(pos)
            .filter(|g| g.first <= seq)
            .ok_or(("unknown_event", format!("no event {seq}")))?;
        if seq != range.first {
            return Err((
                "not_first_event",
                format!(
                    "event {seq} is not the first of its group; name {}",
                    range.first
                ),
            ));
        }
        if !range.undoable {
            return Err(("not_undoable", format!("event {seq} cannot be undone")));
        }
        if range.undone {
            return Err((
                "already_undone",
                format!("the group at {seq} was already undone"),
            ));
        }
        let (first, last) = (range.first, range.last);
        if self.undo_stack.last().map(|g| g.first_seq) != Some(first) {
            return Err((
                "not_supported_by_mock",
                "the mock undoes only the most recent group that has not been undone".to_string(),
            ));
        }
        // Undoing a create removes the token; a combatant must stay.
        if let Some(created) = self.undo_stack.last().and_then(|g| {
            g.record
                .before
                .iter()
                .filter(|b| b.token.is_none())
                .find(|b| {
                    self.encounters
                        .iter()
                        .any(|e| e.combatants.iter().any(|c| c.token_id == b.token_id))
                })
        }) {
            return Err((
                "in_encounter",
                format!(
                    "token {:?} is in a running encounter; end the encounter first",
                    created.token_id
                ),
            ));
        }
        let Some(group) = self.undo_stack.pop() else {
            return Err(not_permitted("nothing to undo"));
        };
        self.groups[pos].undone = true;

        // As in the real server: the tokens the group changed in the order of
        // the token list as it stands now, a removed one (not in the list)
        // last.
        let mut befores = group.record.before;
        befores.sort_by_key(|b| {
            self.tokens
                .iter()
                .position(|t| t.token_id == b.token_id)
                .unwrap_or(usize::MAX)
        });
        let (cell_size, feet_per_cell) = self
            .template
            .scenes
            .first()
            .and_then(|s| s.grid.as_ref())
            .map(|g| (g.cell_size, g.feet_per_cell))
            .unwrap_or((0.0, 0.0));
        let mut events = Vec::new();
        for before in befores {
            let exists = self
                .tokens
                .iter()
                .position(|t| t.token_id == before.token_id);
            let kind = match before.token {
                Some(token) => {
                    // A put-back token is no longer a removed one.
                    self.removed_token_hidden.remove(&token.token_id);
                    let moved_from = exists.and_then(|i| self.tokens[i].position);
                    match exists {
                        Some(i) => self.tokens[i] = token.clone(),
                        // A token put back goes to the end of the list.
                        None => self.tokens.push(token.clone()),
                    }
                    match (group.record.moved, token.position) {
                        (true, Some(position)) => event::Kind::TokenMoved(TokenMoved {
                            token_id: token.token_id,
                            path: vec![position],
                            level_id: token.level_id,
                            distance_feet: moved_from.map_or(0.0, |from| {
                                crate::path_distance_feet(
                                    &from,
                                    &[position],
                                    cell_size,
                                    feet_per_cell,
                                )
                            }),
                        }),
                        _ => {
                            // A put-back token with controllers brings its
                            // sheet with it, for the new controllers.
                            if exists.is_none() && !token.controller_user_ids.is_empty() {
                                let sheet = self
                                    .template
                                    .creatures
                                    .iter()
                                    .find(|c| {
                                        !token.creature_id.is_empty()
                                            && c.creature_id == token.creature_id
                                    })
                                    .cloned();
                                if let Some(creature) = sheet {
                                    events.push((
                                        event::Kind::TokenUpserted(TokenUpserted {
                                            token: Some(token.clone()),
                                        }),
                                        Vec::new(),
                                    ));
                                    events.push((
                                        event::Kind::CreatureUpserted(CreatureUpserted {
                                            creature: Some(creature),
                                        }),
                                        Vec::new(),
                                    ));
                                    continue;
                                }
                            }
                            event::Kind::TokenUpserted(TokenUpserted { token: Some(token) })
                        }
                    }
                }
                None => {
                    if let Some(i) = exists {
                        let gone = self.tokens.remove(i);
                        self.removed_token_hidden
                            .insert(gone.token_id.clone(), gone.hidden);
                    }
                    event::Kind::TokenRemoved(TokenRemoved {
                        token_id: before.token_id,
                    })
                }
            };
            events.push((kind, Vec::new()));
        }
        for undone_seq in first..=last {
            events.push((
                event::Kind::EventUndone(EventUndone { undone_seq }),
                Vec::new(),
            ));
        }
        Ok(Group { events, undo: None })
    }
}
