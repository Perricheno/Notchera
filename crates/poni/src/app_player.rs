//! The island's own player (`pages::player`, `poni_core::player`): the page's
//! commands and the reports of `services::player` and `services::ambient`
//! pass through the model, and what it decides goes to Windows.

use super::App;
use crate::clock;
use poni_core::player::{Act, PlayerCmd, PlayerEvent};

impl App {
    pub(super) fn player_cmd(&mut self, c: PlayerCmd) {
        let acts = self.st.player.command(c, &mut self.st.store.player, clock::mono());
        self.player_acts(acts);
    }

    pub(super) fn player_event(&mut self, e: PlayerEvent) {
        let acts = self.st.player.event(e, &mut self.st.store.player, clock::mono());
        self.player_acts(acts);
        self.request_frame();
    }

    fn player_acts(&mut self, acts: Vec<Act>) {
        for a in acts {
            if a == Act::Save {
                self.st.save();
            } else if let Some(s) = self.services.as_ref() {
                s.player_act(a);
            }
        }
    }
}
