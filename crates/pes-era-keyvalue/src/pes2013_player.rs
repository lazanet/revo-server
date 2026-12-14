//! The players a PES 2013 client refuses to be matched with, and its
//! competition-league entry where no World runs competitions. Unlocked nicknames are the player's own record
//! and are kept by `crate::pes2013_settings`.
//!
//! OBSERVED (static, docs/pes2013-live-commands.md):
//! - `CMD_SET_MATCHREJECTPID pid=,is_reject="YES"|"NO"`, and
//!   `CMD_GET_MATCHREJECTLIST`, which reads `reject_list_num` i32 and
//!   `reject_list=[{pid u32, pname}]`.
//!
//! Kept for the connection: neither request carries the requester's own id.
//! With a World behind the lobby the reject pair never reaches this handler:
//! `crate::bridge` routes it to the World's match-reject list, which is stored
//! (see `crate::pes2013_social`). What answers here is a deployment without one.
//! SEAM: without the World this fallback has no player names, so each
//! entry's `pname` is sent empty.

use std::sync::{Arc, Mutex};

use pes_proto::KvMessage;

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity};

pub const PES2013_PLAYER_COMMANDS: &[&str] = &[
    "CMD_SET_MATCHREJECTPID",
    "CMD_GET_MATCHREJECTLIST",
    "CMD_JOIN_COMPLG",
    "CMD_REQWATCH_COMPLG_PLAYERNUM",
];

#[derive(Debug, Default)]
struct State {
    rejected: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Pes2013PlayerHandler {
    enabled: bool,
    state: Arc<Mutex<State>>,
}

impl Pes2013PlayerHandler {
    pub fn enabled() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }
}

impl ContextHandler for Pes2013PlayerHandler {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            PES2013_PLAYER_COMMANDS
        } else {
            &[]
        }
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        (self.enabled && PES2013_PLAYER_COMMANDS.contains(&command)).then_some(Fidelity::Full)
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.enabled || !PES2013_PLAYER_COMMANDS.contains(&command) {
            return None;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        match command {
            "CMD_SET_MATCHREJECTPID" => {
                if let Some(pid) = request.num("pid") {
                    state.rejected.retain(|p| *p != pid);
                    if request.text("is_reject") != Some("NO") {
                        state.rejected.push(pid);
                    }
                }
            }
            // Competition leagues. Every JOIN_COMPLG reply, errors included,
            // must carry `is_select_team` or the client drops it (0x5b5700,
            // OBSERVED). With a World, `crate::pes2013_compe` answers both
            // ahead of this and runs the competition; without one, entry is
            // acknowledged and the player count is zero. PES 2017 keeps its
            // entries; see `crate::competition`.
            "CMD_JOIN_COMPLG" => crate::competition::write_join(&mut reply, true),
            "CMD_REQWATCH_COMPLG_PLAYERNUM" => crate::competition::write_player_num(&mut reply, 0),
            "CMD_GET_MATCHREJECTLIST" => {
                reply.set_num("reject_list_num", state.rejected.len() as i64);
                let entries = state
                    .rejected
                    .iter()
                    .map(|pid| {
                        let mut e = KvMessage::new();
                        e.set_num("pid", *pid);
                        e.set_text("pname", "");
                        e
                    })
                    .collect();
                reply.set_list("reject_list", entries);
            }
            _ => return None,
        }
        Some(reply)
    }
}
