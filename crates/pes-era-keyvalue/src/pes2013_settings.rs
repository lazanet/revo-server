//! What a PES 2013 player sets about itself and reads back: unlocked
//! nicknames, Master League game plans, the avatar and the Konami ID.
//!
//! Each save is answered here and kept twice (see `crate::player_settings`):
//! in the shared [`PlayerSettings`], where the next read is answered from, and
//! through the World as `Command::SaveProfileData`, which storage keeps. Both
//! happen in [`Pes2013Settings::world_side_effect`], the one place that is told
//! the connection and so, through the World's answer to its
//! `CMD_SET_CURRENTPLAYER`, whose record it is.
//!
//! Every shape is **observed** in the client's own code, decompiled in
//! `player-settings.c`:
//!
//! - `CMD_SET_NICKNAME` sends `nickname_id_list=[a,b,]` (built raw, trailing
//!   comma, `0x64c710`); the client sends it only for titles it newly earned
//!   (`0x64cc40` state 3), then asks `CMD_GET_UNLOCKEDNICKNAMELIST`, whose
//!   reply `0x64c950` reads as `nickname_id_list_num` (u32) and
//!   `nickname_id_list[i]` (u32), keeping only ids below 170. So the reply is
//!   the union of everything the player ever sent.
//! - `CMD_SET_GAMEPLAN` sends `gameplan_data_size=1256`, `gameplan_data` (the
//!   1256 bytes encoded to exactly 2512 characters, `0x5d27c0`) and `mode`
//!   (`ML`, `ML_COMPE` or `COMPE`); `CMD_GET_GAMEPLAN` sends `mode`, and its
//!   reply `0x5d2530` accepts `ERR_DATANOTFOUND`, and otherwise a plan whose
//!   size is 1256 and whose text decodes to exactly 1256 bytes. Anything else
//!   is fatal to the Master League scene (`docs/pes2013-live-commands.md`).
//! - `CMD_SET_AVATAR` sends `pid`, `avatar_data_size`, `avatar_data` and
//!   `avatar_md5` (`0x631c60`); `CMD_GET_AVATAR_HTTP` asks by `pid` and its
//!   reply `0x58a060` reads `avatar_data_size` (u32), then `avatar_md5` and
//!   `avatar_data` (text), decodes the data and checks the digest over it. So
//!   the reply is exactly what the owner uploaded.
//!
//! - `CMD_SET_KONAMIID` sends `konamiid` and `konamiid_password` (text,
//!   job `0x649c90`); a refused `result` is kept for the scene's dialog
//!   (`0x649bd0`) and NOERR closes the entry screen. `CMD_GET_KONAMIID` sends
//!   nothing (job `0x64a260`); on NOERR `0x64a030` reads `konamiid` (text,
//!   optional, at most 511 bytes) and pre-fills the entry screen with it.
//!   CHOSEN: the id is kept as the player's and handed back; the password is
//!   neither checked nor kept, since this server holds no Konami account to
//!   check it against.
//!
//! Nickname tags are earned on the client: its post-match sequence works out
//! the newly earned ids itself (`0x64cc40` calling `0x64bde0`) and sends them
//! with `CMD_SET_NICKNAME`, so this server keeps what it is sent and awards
//! nothing, and no result it sends carries a tag. SEAM: that friendly rooms
//! earn none and only ranked and community team-rank matches do is the
//! client's decision, from inputs not yet read. A client read of `0x64bde0`
//! must find which fields it compares (the result push's `gameend_reason`
//! and `player_list`, or counters from `CMD_GET_PLAYERINFO`), so that a
//! friendly room's match is kept out of any server-supplied counter.
//!
//! SEAM: `CMD_GET_AVATAR_HTTP` is an HTTP command (`urltype="AVATAR"`,
//! `corpus/pes2013/reference/command-kinds.txt`), and the URL list this server
//! hands a PES 2013 client names no `AVATAR` endpoint
//! (`crate::gateinfo::pes2013_urls`), so a retail client does not fetch one. It
//! is answered here from the same store for a client that asks on the
//! key-value connection; serving it over HTTP needs the asset service to read
//! this store and the URL list to name it.

use pes_proto::KvMessage;
use pes_world::ids::wire_pid;
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::{self, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

pub const SET_NICKNAME: &str = "CMD_SET_NICKNAME";
pub const GET_UNLOCKEDNICKNAMELIST: &str = "CMD_GET_UNLOCKEDNICKNAMELIST";
pub const SET_GAMEPLAN: &str = "CMD_SET_GAMEPLAN";
pub const GET_GAMEPLAN: &str = "CMD_GET_GAMEPLAN";
pub const SET_AVATAR: &str = "CMD_SET_AVATAR";
pub const GET_AVATAR_HTTP: &str = "CMD_GET_AVATAR_HTTP";
pub const SET_KONAMIID: &str = "CMD_SET_KONAMIID";
pub const GET_KONAMIID: &str = "CMD_GET_KONAMIID";

pub const PES2013_SETTINGS_COMMANDS: &[&str] = &[
    SET_NICKNAME,
    GET_UNLOCKEDNICKNAMELIST,
    SET_GAMEPLAN,
    GET_GAMEPLAN,
    SET_AVATAR,
    GET_AVATAR_HTTP,
    SET_KONAMIID,
    GET_KONAMIID,
];

/// The `SaveProfileData` keys. **Chosen**; see `crate::player_settings`.
pub const NICKNAMES_KEY: &str = "pes2013.nicknames";
pub const AVATAR_KEY: &str = "pes2013.avatar";
pub const KONAMIID_KEY: &str = "pes2013.konamiid";

/// The most of a Konami ID the client keeps (`0x64a030`, **observed**).
pub const KONAMIID_LIMIT: usize = 511;

/// A game plan is kept per mode, under this prefix and the mode.
pub fn gameplan_key(mode: &str) -> String {
    format!("pes2013.gameplan.{mode}")
}

/// Nickname ids the client keeps: it drops any of 170 or more (`0x64c950`,
/// **observed**), so nothing past that is worth storing.
pub const NICKNAME_LIMIT: i64 = 170;

/// The only game plan size the client accepts (`0x5d2530`, **observed**), and
/// the length its encoder writes it out as (`0x5d27c0` checks for `0x9d0`).
pub const GAMEPLAN_SIZE: i64 = 1256;
pub const GAMEPLAN_TEXT_LEN: usize = 2 * GAMEPLAN_SIZE as usize;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pes2013Settings {
    enabled: bool,
    store: PlayerSettings,
    /// Which connection this chain serves, learned by the bridge in front.
    /// Only `CMD_GET_UNLOCKEDNICKNAMELIST` and `CMD_GET_GAMEPLAN` need it, and
    /// only when their `pid` is missing.
    own: crate::bridge::OwnConnection,
}

impl Pes2013Settings {
    pub fn enabled(store: PlayerSettings, own: crate::bridge::OwnConnection) -> Self {
        Self {
            enabled: true,
            store,
            own,
        }
    }

    pub fn disabled() -> Self {
        Self::default()
    }

    /// Whose own record a read is about: the player this connection selected,
    /// or the `pid` the request names when the selection is not known here.
    fn own_player(&self, request: &KvMessage) -> Option<i64> {
        self.own
            .player()
            .map(|p| wire_pid(p.0))
            .or_else(|| request.num("pid"))
    }

    /// The record a save becomes, or `None` for one with nothing to keep.
    fn record_for(
        &self,
        pid: i64,
        request: &KvMessage,
    ) -> Option<(String, player_settings::Fields)> {
        match request.command()? {
            SET_NICKNAME => {
                let held = self
                    .store
                    .field(pid, NICKNAMES_KEY, "nickname_id_list")
                    .map(|t| player_settings::split_numbers(&t))
                    .unwrap_or_default();
                let mut ids = held.clone();
                for id in player_settings::numbers_of(request, "nickname_id_list") {
                    if (0..NICKNAME_LIMIT).contains(&id) && !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                (ids != held).then(|| {
                    let fields = player_settings::fields(&[(
                        "nickname_id_list",
                        player_settings::join_numbers(&ids),
                    )]);
                    (NICKNAMES_KEY.to_string(), fields)
                })
            }
            // Only a plan the client could read back. A plan of any other size
            // or length would be handed back and end the Master League scene.
            SET_GAMEPLAN => {
                let mode = player_settings::key_word(request.text("mode")?)?;
                let data = request.text("gameplan_data")?;
                if request.num("gameplan_data_size") != Some(GAMEPLAN_SIZE)
                    || data.len() != GAMEPLAN_TEXT_LEN
                {
                    tracing::warn!(
                        mode,
                        len = data.len(),
                        "a game plan the client could not read back; not kept"
                    );
                    return None;
                }
                let fields = player_settings::fields(&[
                    ("gameplan_data_size", GAMEPLAN_SIZE.to_string()),
                    ("gameplan_data", data.to_string()),
                ]);
                Some((gameplan_key(mode), fields))
            }
            SET_AVATAR => {
                let size = request.num("avatar_data_size").filter(|n| *n > 0)?;
                let fields = player_settings::fields(&[
                    ("avatar_data_size", size.to_string()),
                    ("avatar_data", request.text("avatar_data")?.to_string()),
                    (
                        "avatar_md5",
                        request.text("avatar_md5").unwrap_or("").to_string(),
                    ),
                ]);
                Some((AVATAR_KEY.to_string(), fields))
            }
            SET_KONAMIID => {
                let id = request
                    .text("konamiid")
                    .filter(|id| !id.is_empty() && id.len() <= KONAMIID_LIMIT)?;
                Some((
                    KONAMIID_KEY.to_string(),
                    player_settings::fields(&[("konamiid", id.to_string())]),
                ))
            }
            _ => None,
        }
    }
}

impl ContextHandler for Pes2013Settings {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn commands(&self) -> &'static [&'static str] {
        if self.enabled {
            PES2013_SETTINGS_COMMANDS
        } else {
            &[]
        }
    }

    /// Each sends everything its reader takes. `CMD_GET_AVATAR_HTTP` is partial
    /// because the path a retail client would ask it on is not served (see the
    /// module note).
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        if !self.enabled || !PES2013_SETTINGS_COMMANDS.contains(&command) {
            return None;
        }
        Some(if command == GET_AVATAR_HTTP {
            Fidelity::Partial
        } else {
            Fidelity::Full
        })
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.enabled || !PES2013_SETTINGS_COMMANDS.contains(&command) {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        match command {
            // Saves are answered with the result alone (their reply tables have
            // no fields) and kept by the side effect below.
            SET_NICKNAME | SET_GAMEPLAN | SET_AVATAR | SET_KONAMIID => {}
            // None saved leaves the key out, which the reader takes as an
            // empty entry box.
            GET_KONAMIID => {
                if let Some(id) = self
                    .own_player(request)
                    .and_then(|pid| self.store.field(pid, KONAMIID_KEY, "konamiid"))
                {
                    reply.set_text("konamiid", &id);
                }
            }
            GET_UNLOCKEDNICKNAMELIST => {
                let ids = self
                    .own_player(request)
                    .and_then(|pid| self.store.field(pid, NICKNAMES_KEY, "nickname_id_list"))
                    .map(|t| player_settings::split_numbers(&t))
                    .unwrap_or_default();
                reply.set_num("nickname_id_list_num", ids.len() as i64);
                reply.set_num_array("nickname_id_list", &ids);
            }
            GET_GAMEPLAN => {
                let plan = player_settings::key_word(request.text("mode").unwrap_or(""))
                    .zip(self.own_player(request))
                    .and_then(|(mode, pid)| self.store.get(pid, &gameplan_key(mode)));
                match plan {
                    Some(fields) => {
                        for (name, value) in &fields {
                            match name.as_str() {
                                "gameplan_data_size" => {
                                    reply.set_num(name, value.parse().unwrap_or(GAMEPLAN_SIZE));
                                }
                                _ => {
                                    reply.set_text(name, value);
                                }
                            }
                        }
                    }
                    // The client's own answer for a plan it never saved.
                    None => {
                        reply.set_text(envelope::RESULT, "ERR_DATANOTFOUND");
                    }
                }
            }
            // Whose avatar is the `pid` asked about, which need not be the
            // asker's own. None uploaded is a size of zero, which the reader
            // takes as "nothing to show" before it reads anything else.
            GET_AVATAR_HTTP => {
                let saved = request
                    .num("pid")
                    .and_then(|pid| self.store.get(pid, AVATAR_KEY));
                let value = |name: &str| {
                    saved
                        .as_ref()
                        .and_then(|f| f.iter().find(|(k, _)| k == name))
                        .map(|(_, v)| v.clone())
                };
                reply.set_num(
                    "avatar_data_size",
                    value("avatar_data_size")
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0),
                );
                reply.set_text("avatar_data", &value("avatar_data").unwrap_or_default());
                reply.set_text("avatar_md5", &value("avatar_md5").unwrap_or_default());
            }
            _ => return None,
        }
        Some(reply)
    }

    /// Keep a save for the player this connection selected, and hand the World
    /// the same record to store.
    ///
    /// No selection yet means no player to keep it for: the World would refuse
    /// it for the same reason, so nothing is kept and nothing is sent.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if !self.enabled
            || !matches!(
                request.command()?,
                SET_NICKNAME | SET_GAMEPLAN | SET_AVATAR | SET_KONAMIID
            )
        {
            return None;
        }
        let Some(pid) = crate::bridge::selected_profile(conn).map(|p| wire_pid(p.0)) else {
            tracing::warn!(
                command = request.command(),
                "a player record arrived before a player was selected; not kept"
            );
            return None;
        };
        let (key, fields) = self.record_for(pid, request)?;
        self.store
            .save(pid, &key, fields.clone())
            .then_some(Command::SaveProfileData { conn, key, fields })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 1);
        m
    }

    #[test]
    fn nicknames_accumulate_and_stay_below_the_clients_limit() {
        let handler = Pes2013Settings::enabled(PlayerSettings::default(), Default::default());
        let mut first = request(SET_NICKNAME);
        first.set_num_array("nickname_id_list", &[3, 5, 200]);
        let (key, fields) = handler.record_for(9, &first).expect("a record");
        handler.store.save(9, &key, fields);
        let mut again = request(SET_NICKNAME);
        again.set_num_array("nickname_id_list", &[5, 7]);
        let (_, fields) = handler.record_for(9, &again).expect("a record");
        assert_eq!(
            fields,
            player_settings::fields(&[("nickname_id_list", "3,5,7".into())])
        );
        let mut same = request(SET_NICKNAME);
        same.set_num_array("nickname_id_list", &[3]);
        handler.store.save(9, NICKNAMES_KEY, fields);
        assert_eq!(
            handler.record_for(9, &same),
            None,
            "nothing new, nothing to store"
        );
    }

    #[test]
    fn a_plan_the_client_could_not_read_back_is_not_kept() {
        let handler = Pes2013Settings::enabled(PlayerSettings::default(), Default::default());
        let mut short = request(SET_GAMEPLAN);
        short
            .set_text("mode", "ML")
            .set_num("gameplan_data_size", GAMEPLAN_SIZE)
            .set_text("gameplan_data", "00");
        assert_eq!(handler.record_for(1, &short), None);
        let mut good = request(SET_GAMEPLAN);
        good.set_text("mode", "ML")
            .set_num("gameplan_data_size", GAMEPLAN_SIZE)
            .set_text("gameplan_data", &"0".repeat(GAMEPLAN_TEXT_LEN));
        assert_eq!(
            handler.record_for(1, &good).map(|(k, _)| k),
            Some(gameplan_key("ML"))
        );
        good.set_text("mode", "../x");
        assert_eq!(
            handler.record_for(1, &good),
            None,
            "a mode that is not a word names no record"
        );
    }

    /// The Konami ID comes back to its own player, and its password is not
    /// kept.
    #[test]
    fn a_konami_id_is_kept_without_its_password() {
        let mut set = request(SET_KONAMIID);
        set.set_text("konamiid", "someone")
            .set_text("konamiid_password", "secret");
        let handler = Pes2013Settings::enabled(PlayerSettings::default(), Default::default());
        let (key, fields) = handler.record_for(1, &set).unwrap();
        assert_eq!(key, KONAMIID_KEY);
        assert_eq!(
            fields,
            player_settings::fields(&[("konamiid", "someone".to_string())])
        );
        handler.store.save(1, &key, fields);
        let mut get = request(GET_KONAMIID);
        get.set_num("pid", 1);
        assert_eq!(
            handler.answer(&get).unwrap().text("konamiid"),
            Some("someone")
        );
        get.set_num("pid", 2);
        assert_eq!(handler.answer(&get).unwrap().text("konamiid"), None);
    }
}
