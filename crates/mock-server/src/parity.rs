//! A synchronous handle on the mock's game logic, for the parity test in
//! `tt-server` (#135): the same scripted intents go through the mock and the
//! real `Campaign`, and what each produces is compared. Not part of the
//! mock's protocol; there is no socket here.

use tt_contracts::v1::{Creature, Event, Intent, Role, Snapshot, Token};

use crate::dice::Rng;
use crate::{fixture_snapshot, Game, Viewer};

/// The mock's state, driven without a socket.
pub struct ParityGame {
    game: Game,
}

/// A rejection: its code and message.
pub type Refused = (String, String);

fn viewer(user_id: &str) -> Viewer {
    if user_id == crate::GM_USER {
        Viewer {
            user_id: crate::GM_USER,
            role: Role::Gm,
        }
    } else {
        Viewer {
            user_id: "mock-player",
            role: Role::Player,
        }
    }
}

impl ParityGame {
    /// The pregen seed, after `setup` changed its creatures and tokens, with
    /// `rng` as the dice.
    pub fn new(
        rng: Box<dyn Rng + Send>,
        setup: impl FnOnce(&mut Vec<Creature>, &mut Vec<Token>),
    ) -> Self {
        let mut template = fixture_snapshot();
        setup(&mut template.creatures, &mut template.tokens);
        Self {
            game: Game::new(template, rng),
        }
    }

    /// What `user_id` (`mock-gm` or `mock-player`) gets on joining.
    pub fn snapshot(&self, user_id: &str) -> Snapshot {
        let v = viewer(user_id);
        let mut snapshot = self.game.template.clone();
        snapshot.seq = self.game.seq;
        snapshot.user_id = v.user_id.to_string();
        snapshot.role = v.role as i32;
        self.game.fill_snapshot(&mut snapshot, v);
        snapshot
    }

    /// Apply `intent` as `user_id`. The events are numbered but unfiltered,
    /// as the real server's log holds them; [`ParityGame::event_for`] gives
    /// a viewer's copy.
    pub fn apply(&mut self, user_id: &str, intent: Intent) -> Result<Vec<Event>, Refused> {
        self.game
            .apply_intent(user_id, intent)
            .map_err(|(code, message)| (code.to_string(), message))
    }

    /// The copy of `event` that `user_id` receives, or `None`.
    pub fn event_for(&self, user_id: &str, event: &Event) -> Option<Event> {
        self.game.event_for(event, viewer(user_id))
    }
}
