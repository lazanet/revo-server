//! What a PES 2017 or PES 2021 player sets about itself and reads back:
//! achievement bits, game plans, co-op filters and co-op match data, and the
//! avatar.
//!
//! Kept the way `crate::pes2013_settings` keeps PES 2013's (see
//! `crate::player_settings`): answered here, and kept in the shared
//! [`PlayerSettings`] and through the World as `Command::SaveProfileData` by
//! [`Pes2021Settings::world_side_effect`]. Every one of these requests names
//! its player in `pid`; the record is kept for the player the World says the
//! connection selected (`crate::pes2021_world::player_of`), which is the same
//! number, and a read is answered for the `pid` it names.
//!
//! # Where the shapes come from
//!
//! PES 2021's are **observed** in its generated codecs (`commandautomake`),
//! decompiled in `player-settings.txt`:
//!
//! - `CMD_SET_GP_ACHIEVEMENT` sends `new_achievement_bit_array`, an array of
//!   u32 (`0x141bb80d0`). Both its reply (`0x141bb8770`) and
//!   `CMD_GET_GP_ACHIEVEMENT`'s (`0x141c9e400`) read `all_achievement_bit_array`
//!   back as an array of u32, beside `all_gp` and, for the read, `pes_point`
//!   (numbers). So a player's bits are every word it ever sent, OR-ed.
//! - `CMD_SET_MYCLUB_SQUAD_GAMEPLAN` (`0x141c16290`, per `squad_id`) and
//!   `CMD_SET_MATCHDAY_SP_GAMEPLAN` (`0x141bf2b60`, per `compe_id`) send
//!   `gameplan_data_size` (u32) and `gameplan_data`, the plan's bytes written
//!   out as text by `0x141852b50`; the second adds `sp_member_list`, an array of
//!   u32. Their reads (`0x141cc3ab0`, `0x141be6a10`) take the same fields back
//!   by the same names and types.
//! - `CMD_SET_COOP_QUICKMATCHOPTION` sends `is_vscom`, `cpu_level_min` and
//!   `cpu_level_max` as text (`0x141dc81e0`); the read (`0x141dc7490`) takes
//!   them back as text, with a fourth, `force_alone`, that nothing sends and is
//!   left out so the client keeps its default.
//! - `CMD_SET_COOP_MATCH_DATA` sends `match_stats` (a record holding `grade`),
//!   `match_data_size` (u32) and `match_data` (text, `0x141ddd080`); the read
//!   (`0x141ddc600`) takes back `match_data_size` and `match_data`.
//! - `CMD_SET_AVATAR` sends `avatar_data_size` (u32), `avatar_data` (text) and
//!   `avatar_md5` (text) (`0x141bbfb50`).
//!
//! PES 2017's are **inferred** from PES 2021's: its binary names the same
//! fields for the commands both have (`corpus/pes2017/reference/command-schema.txt`)
//! from the same code generator, and it already accepts
//! `all_achievement_bit_array` as an array (empty) in the read. Its
//! `CMD_SET_GAMEPLAN`/`CMD_GET_GAMEPLAN` pair, per `mode`, is the squad plan's
//! shape under PES 2017's names. Every value that goes back is the text or
//! number the same client sent, so the one thing assumed is that a client
//! reads a field back in the type it writes it. `CMD_SET_GP_ACHIEVEMENT`'s
//! reply stays `result` alone for PES 2017, as it has been answered, since its
//! decoder for that reply has not been read.
//!
//! `all_gp` and `pes_point` are the player's myClub GP and coins, from the
//! wallet `crate::pes2021_myclub_book` keeps, and 0 without one: the client
//! writes both replies' `all_gp` over the GP every myClub header shows, and
//! the read's `pes_point` over the coins (**read**, `GPAchievementManager`:
//! `0x140ff8530` after `CMD_SET_GP_ACHIEVEMENT`, `0x140ff8230` after
//! `CMD_GET_GP_ACHIEVEMENT`, into the `+0x94` and `+0x98` that header
//! `0x140c56750` reads). With the myClub economy hosted,
//! `crate::pes2021_myclub` answers `CMD_SET_GP_ACHIEVEMENT` instead, paying
//! each new bit's GP into the wallet (`crate::pes2021_gp_achievements`) and
//! keeping the bits through [`merge_achievement_words`]; without it nothing
//! here holds a balance, so no bit pays.
//!
//! `CMD_GET_AVATAR_HTTP` is fetched over HTTP (`urltype` in its request): the
//! asset service reads the avatar kept here under [`AVATAR_KEY`] back out
//! (`pes_service_gate::assets::AvatarSource`).

use pes_proto::{KvMessage, KvValue, Title};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::player_settings::{self, Fields, PlayerSettings};
use crate::service::{ContextHandler, Fidelity};

pub const SET_GP_ACHIEVEMENT: &str = "CMD_SET_GP_ACHIEVEMENT";
pub const GET_GP_ACHIEVEMENT: &str = "CMD_GET_GP_ACHIEVEMENT";
pub const SET_GAMEPLAN: &str = "CMD_SET_GAMEPLAN";
pub const GET_GAMEPLAN: &str = "CMD_GET_GAMEPLAN";
pub const SET_SQUAD_GAMEPLAN: &str = "CMD_SET_MYCLUB_SQUAD_GAMEPLAN";
pub const GET_SQUAD_GAMEPLAN: &str = "CMD_GET_MYCLUB_SQUAD_GAMEPLAN";
pub const SET_SP_GAMEPLAN: &str = "CMD_SET_MATCHDAY_SP_GAMEPLAN";
pub const GET_SP_GAMEPLAN: &str = "CMD_GET_MATCHDAY_SP_GAMEPLAN";
pub const SET_COOP_QUICKMATCHOPTION: &str = "CMD_SET_COOP_QUICKMATCHOPTION";
pub const GET_COOP_QUICKMATCHOPTION: &str = "CMD_GET_COOP_QUICKMATCHOPTION";
pub const SET_COOP_MATCH_DATA: &str = "CMD_SET_COOP_MATCH_DATA";
pub const GET_COOP_MATCH_DATA: &str = "CMD_GET_COOP_MATCH_DATA";
pub const SET_AVATAR: &str = "CMD_SET_AVATAR";
pub const SET_COOP_PLAYER_GRADE: &str = "CMD_SET_COOP_PLAYER_GRADE";
pub const GET_AVATAR: &str = "CMD_GET_AVATAR";
pub const SET_ML_GAMEPLAN: &str = "CMD_SET_ML_GAMEPLAN";
pub const GET_ML_GAMEPLAN: &str = "CMD_GET_ML_GAMEPLAN";
pub const SET_KONAMIID: &str = "CMD_SET_KONAMIID";
pub const GET_KONAMIID: &str = "CMD_GET_KONAMIID";

/// PES 2021's, all in its own command schema.
pub const PES2021_SETTINGS_COMMANDS: &[&str] = &[
    SET_GP_ACHIEVEMENT,
    GET_GP_ACHIEVEMENT,
    SET_SQUAD_GAMEPLAN,
    GET_SQUAD_GAMEPLAN,
    SET_SP_GAMEPLAN,
    GET_SP_GAMEPLAN,
    SET_COOP_QUICKMATCHOPTION,
    GET_COOP_QUICKMATCHOPTION,
    SET_COOP_MATCH_DATA,
    GET_COOP_MATCH_DATA,
    SET_AVATAR,
    SET_COOP_PLAYER_GRADE,
];

/// PES 2017's: it has no Matchday or co-op commands, and a plain game plan
/// per mode that PES 2021 does not.
pub const PES2017_SETTINGS_COMMANDS: &[&str] = &[
    SET_GP_ACHIEVEMENT,
    GET_GP_ACHIEVEMENT,
    SET_GAMEPLAN,
    GET_GAMEPLAN,
    SET_SQUAD_GAMEPLAN,
    GET_SQUAD_GAMEPLAN,
    SET_AVATAR,
];

/// PES 2018's: PES 2017's plain game plan per mode and PES 2021's co-op
/// records, and neither's squad or special-event game plans (its schema has
/// no `CMD_SET_SQUAD_GAMEPLAN` or `CMD_SET_SP_GAMEPLAN`). INFERRED from
/// `corpus/pes2018/reference/command-schema.txt`.
pub const PES2018_SETTINGS_COMMANDS: &[&str] = &[
    SET_GP_ACHIEVEMENT,
    GET_GP_ACHIEVEMENT,
    SET_GAMEPLAN,
    GET_GAMEPLAN,
    SET_COOP_QUICKMATCHOPTION,
    GET_COOP_QUICKMATCHOPTION,
    SET_COOP_MATCH_DATA,
    GET_COOP_MATCH_DATA,
    SET_AVATAR,
    SET_COOP_PLAYER_GRADE,
];

/// PES 2014's. READ: `SET_GAMEPLAN`/`GET_GAMEPLAN` (per `mode`),
/// `SET_ML_GAMEPLAN`/`GET_ML_GAMEPLAN` (per `league`), `SET_AVATAR` and
/// `GET_AVATAR` are in its command schema with the field lists the handler
/// keeps and returns. The Konami ID pair is a name in its image with no codec
/// class; it is PES 2013's pair (`crate::pes2013_settings`, whose shapes were
/// read from that client), INFERRED to be the same screens.
pub const PES2014_SETTINGS_COMMANDS: &[&str] = &[
    SET_GAMEPLAN,
    GET_GAMEPLAN,
    SET_ML_GAMEPLAN,
    GET_ML_GAMEPLAN,
    SET_AVATAR,
    GET_AVATAR,
    SET_KONAMIID,
    GET_KONAMIID,
];

/// The most of a Konami ID kept, as in `crate::pes2013_settings`.
const KONAMIID_LIMIT: usize = 511;

/// The `SaveProfileData` keys. **Chosen**; see `crate::player_settings`.
pub const KONAMIID_KEY: &str = "pes2014.konamiid";
pub const GP_ACHIEVEMENT_KEY: &str = "pes2021.gp_achievement";
pub const COOP_QUICKMATCH_KEY: &str = "pes2021.coop_quickmatch";
pub const COOP_MATCH_DATA_KEY: &str = "pes2021.coop_match_data";
pub const AVATAR_KEY: &str = "pes2021.avatar";
pub const COOP_PLAYER_GRADE_KEY: &str = "pes2021.coop_player_grade";

pub fn gameplan_key(mode: &str) -> String {
    format!("pes2021.gameplan.{mode}")
}

pub fn squad_gameplan_key(squad: i64) -> String {
    format!("pes2021.squad_gameplan.{squad}")
}

/// A title's game plans: PES 2017's are kept apart from PES 2021's (CHOSEN),
/// because its squads are (`crate::pes2021_myclub::SQUADS_KEY_2017`) and the
/// two clients' plans are not known to share a layout.
pub fn gameplan_key_for(title: Title, mode: &str) -> String {
    match title {
        Title::Pes2014 => format!("pes2014.gameplan.{mode}"),
        Title::Pes2017 => format!("pes2017.gameplan.{mode}"),
        Title::Pes2018 => format!("pes2018.gameplan.{mode}"),
        Title::Pes2019 => format!("pes2019.gameplan.{mode}"),
        Title::Pes2020 => format!("pes2020.gameplan.{mode}"),
        _ => gameplan_key(mode),
    }
}

pub fn squad_gameplan_key_for(title: Title, squad: i64) -> String {
    match title {
        Title::Pes2017 => format!("pes2017.squad_gameplan.{squad}"),
        Title::Pes2018 => format!("pes2018.squad_gameplan.{squad}"),
        Title::Pes2019 => format!("pes2019.squad_gameplan.{squad}"),
        Title::Pes2020 => format!("pes2020.squad_gameplan.{squad}"),
        _ => squad_gameplan_key(squad),
    }
}

pub fn sp_gameplan_key(compe: i64) -> String {
    format!("pes2021.sp_gameplan.{compe}")
}

/// The co-op filters, in the order the encoder writes them.
const COOP_QUICKMATCH_FIELDS: [&str; 3] = ["is_vscom", "cpu_level_min", "cpu_level_max"];

/// How many 32-bit words of achievement bits a player keeps. **Chosen**: the
/// client sends what it has, and this bounds what one request can grow.
pub const MAX_ACHIEVEMENT_WORDS: usize = 64;

/// Fields that go back as numbers. Everything else goes back as text.
const NUMBER_FIELDS: &[&str] = &["gameplan_data_size", "match_data_size", "avatar_data_size"];
/// Fields that go back as arrays of numbers.
const ARRAY_FIELDS: &[&str] = &["sp_member_list", "all_achievement_bit_array"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pes2021Settings {
    title: Title,
    store: PlayerSettings,
    /// See [`Pes2021Settings::with_identity`].
    identity: Option<crate::account::ConnectionIdentity>,
    /// The card generation of a wire title the chain serves under another
    /// title's handlers (PES 2015 and PES 2016 on PES 2017's), when it
    /// differs from the chain title's own.
    card_gen: Option<crate::pes2017_myclub::Gen>,
}

impl Pes2021Settings {
    pub fn new(title: Title, store: PlayerSettings) -> Self {
        Self {
            title,
            store,
            identity: None,
            card_gen: None,
        }
    }

    /// The generation whose club record holds this connection's GP.
    pub fn with_card_gen(mut self, gen: Option<crate::pes2017_myclub::Gen>) -> Self {
        self.card_gen = gen;
        self
    }

    /// Answer reads for this connection's own player, the one its login was
    /// admitted under, whatever `pid` a request names. Without it the
    /// request's `pid` is trusted, which only a bare handler in a test gets;
    /// [`crate::pes2021::profile`] always wires it.
    pub fn with_identity(mut self, identity: crate::account::ConnectionIdentity) -> Self {
        self.identity = Some(identity);
        self
    }

    fn known(&self) -> &'static [&'static str] {
        match self.title {
            Title::Pes2014 => PES2014_SETTINGS_COMMANDS,
            Title::Pes2017 => PES2017_SETTINGS_COMMANDS,
            Title::Pes2018 | Title::Pes2019 => PES2018_SETTINGS_COMMANDS,
            _ => PES2021_SETTINGS_COMMANDS,
        }
    }

    /// The record a read of `command` answers from, for the player and the
    /// squad, competition or mode the request names.
    fn read_key(&self, command: &str, request: &KvMessage) -> Option<String> {
        Some(match command {
            GET_GP_ACHIEVEMENT | SET_GP_ACHIEVEMENT => GP_ACHIEVEMENT_KEY.to_string(),
            GET_GAMEPLAN | SET_GAMEPLAN => gameplan_key_for(
                self.title,
                player_settings::key_word(request.text("mode")?)?,
            ),
            GET_ML_GAMEPLAN | SET_ML_GAMEPLAN => format!(
                "pes2014.ml_gameplan.{}",
                player_settings::key_word(&player_settings::text_of(request, "league")?)?
            ),
            GET_AVATAR => AVATAR_KEY.to_string(),
            GET_KONAMIID | SET_KONAMIID => KONAMIID_KEY.to_string(),
            GET_SQUAD_GAMEPLAN | SET_SQUAD_GAMEPLAN => {
                squad_gameplan_key_for(self.title, request.num("squad_id")?)
            }
            GET_SP_GAMEPLAN | SET_SP_GAMEPLAN => sp_gameplan_key(request.num("compe_id")?),
            GET_COOP_QUICKMATCHOPTION | SET_COOP_QUICKMATCHOPTION => {
                COOP_QUICKMATCH_KEY.to_string()
            }
            GET_COOP_MATCH_DATA | SET_COOP_MATCH_DATA => COOP_MATCH_DATA_KEY.to_string(),
            SET_AVATAR => AVATAR_KEY.to_string(),
            SET_COOP_PLAYER_GRADE => COOP_PLAYER_GRADE_KEY.to_string(),
            _ => return None,
        })
    }

    /// A balance from the player's myClub wallet, 0 without one. PES 2021's
    /// economy only: PES 2017 shares the `pid` (`crate::account`) and not the
    /// economy, and showed PES 2021's GP in its own header (OBSERVED
    /// 2026-10-06: 107,100 after a Team Play match).
    fn wallet(&self, pid: Option<i64>, field: &str) -> i64 {
        // A title without the economy keeps its GP on the club record, and
        // the client writes this reply's `all_gp` over the header (READ), so
        // a 0 here blanked a 100,000 balance after the first match.
        if let Some(gen) = self
            .card_gen
            .or_else(|| crate::pes2017_myclub::Gen::from_title(self.title))
        {
            return match (field, pid) {
                ("gp", Some(pid)) => {
                    let club = crate::pes2017_myclub::Club17::load_for(gen, &self.store, pid);
                    club.gp.unwrap_or(if club.cards.is_empty() {
                        0
                    } else {
                        crate::pes2021_myclub_config::CardEconomy::default().start_gp
                    })
                }
                _ => 0,
            };
        }
        if self.title.is_2017_dialect() {
            return 0;
        }
        pid.and_then(|pid| {
            self.store
                .field(pid, crate::pes2021_myclub_book::WALLET_KEY, field)
        })
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
    }

    /// Every achievement word the player holds with the request's OR-ed in.
    fn merged_achievements(&self, pid: Option<i64>, request: &KvMessage) -> Vec<i64> {
        merge_achievement_words(held_achievement_words(&self.store, pid), request)
    }

    /// The record a save becomes, or `None` for one with nothing to keep.
    fn record_for(&self, pid: i64, request: &KvMessage) -> Option<(String, Fields)> {
        let command = request.command()?;
        let key = self.read_key(command, request)?;
        let text = |name: &str| player_settings::text_of(request, name);
        let fields = match command {
            SET_GP_ACHIEVEMENT => {
                let words = self.merged_achievements(Some(pid), request);
                let held = self
                    .store
                    .field(pid, GP_ACHIEVEMENT_KEY, "all_achievement_bit_array");
                let joined = player_settings::join_numbers(&words);
                if held.as_deref() == Some(joined.as_str()) {
                    return None;
                }
                vec![("all_achievement_bit_array".to_string(), joined)]
            }
            SET_KONAMIID => {
                let id =
                    text("konamiid").filter(|id| !id.is_empty() && id.len() <= KONAMIID_LIMIT)?;
                vec![("konamiid".to_string(), id)]
            }
            SET_GAMEPLAN | SET_ML_GAMEPLAN | SET_SQUAD_GAMEPLAN | SET_SP_GAMEPLAN => {
                let mut fields = player_settings::fields(&[
                    (
                        "gameplan_data_size",
                        request.num("gameplan_data_size")?.to_string(),
                    ),
                    ("gameplan_data", request.text("gameplan_data")?.to_string()),
                ]);
                if command == SET_SP_GAMEPLAN {
                    let members = player_settings::numbers_of(request, "sp_member_list");
                    fields.push((
                        "sp_member_list".to_string(),
                        player_settings::join_numbers(&members),
                    ));
                }
                fields
            }
            SET_COOP_QUICKMATCHOPTION => COOP_QUICKMATCH_FIELDS
                .iter()
                .map(|name| (name.to_string(), text(name).unwrap_or_default()))
                .collect(),
            SET_COOP_MATCH_DATA => {
                let grade = request
                    .record("match_stats")
                    .and_then(|r| player_settings::text_of(r, "grade"));
                let mut fields = player_settings::fields(&[
                    (
                        "match_data_size",
                        request.num("match_data_size")?.to_string(),
                    ),
                    ("match_data", request.text("match_data")?.to_string()),
                ]);
                // Not read back by anything yet; kept because it is the
                // player's and costs nothing.
                if let Some(grade) = grade {
                    fields.push(("grade".to_string(), grade));
                }
                fields
            }
            // The grades this player gave after its last co-op match: its own
            // side's in `grade_list`, the other side's in `oppo_grade_list`,
            // each a player and a grade. READ (request builder
            // `0x141117780`): two lists of up to three `(pid, grade)` pairs
            // of ints, the player's own side first, empty slots skipped. That
            // each element is a record of `pid` and `grade` is INFERRED from
            // the schema's key order; a plain pair of numbers is read too.
            // Kept as `pid:grade` lines; nothing reads them back yet, since
            // what the client shows a grade as is not read.
            SET_COOP_PLAYER_GRADE => player_settings::fields(&[
                ("grade_list", grade_pairs(request, "grade_list")),
                ("oppo_grade_list", grade_pairs(request, "oppo_grade_list")),
            ]),
            SET_AVATAR => player_settings::fields(&[
                (
                    "avatar_data_size",
                    request
                        .num("avatar_data_size")
                        .filter(|n| *n > 0)?
                        .to_string(),
                ),
                ("avatar_data", request.text("avatar_data")?.to_string()),
                ("avatar_md5", text("avatar_md5").unwrap_or_default()),
            ]),
            _ => return None,
        };
        Some((key, fields))
    }
}

/// The achievement words `pid` holds, none for no player.
pub fn held_achievement_words(store: &PlayerSettings, pid: Option<i64>) -> Vec<i64> {
    pid.and_then(|pid| store.field(pid, GP_ACHIEVEMENT_KEY, "all_achievement_bit_array"))
        .map(|t| player_settings::split_numbers(&t))
        .unwrap_or_default()
}

/// `held` with a `CMD_SET_GP_ACHIEVEMENT` request's words OR-ed in, at most
/// [`MAX_ACHIEVEMENT_WORDS`] of them.
pub fn merge_achievement_words(mut words: Vec<i64>, request: &KvMessage) -> Vec<i64> {
    let new = player_settings::numbers_of(request, "new_achievement_bit_array");
    for (i, word) in new.into_iter().take(MAX_ACHIEVEMENT_WORDS).enumerate() {
        let word = word & 0xffff_ffff;
        match words.get_mut(i) {
            Some(held) => *held |= word,
            None => words.push(word),
        }
    }
    words
}

/// Write a stored record back in the types it was sent in.
fn write_fields(reply: &mut KvMessage, fields: &Fields) {
    for (name, value) in fields {
        if name == "grade" {
            continue;
        }
        if NUMBER_FIELDS.contains(&name.as_str()) {
            reply.set_num(name, value.parse().unwrap_or(0));
        } else if ARRAY_FIELDS.contains(&name.as_str()) {
            reply.set_num_array(name, &player_settings::split_numbers(value));
        } else {
            reply.set_text(name, value);
        }
    }
}

/// A grade list as `pid:grade` lines, at most three.
fn grade_pairs(request: &KvMessage, key: &str) -> String {
    let pairs: Vec<(i64, i64)> = match request.get(key) {
        Some(KvValue::List(records)) => records
            .iter()
            .filter_map(|r| Some((r.num("pid")?, r.num("grade").unwrap_or(0))))
            .collect(),
        Some(KvValue::Array(values)) => values
            .chunks(2)
            .filter_map(|c| Some((c.first()?.as_i64()?, c.get(1)?.as_i64()?)))
            .collect(),
        _ => Vec::new(),
    };
    pairs
        .iter()
        .take(3)
        .map(|(p, g)| format!("{p}:{g}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_save(command: &str) -> bool {
    command.starts_with("CMD_SET_")
}

impl ContextHandler for Pes2021Settings {
    fn context(&self) -> Context {
        Context::Menu
    }

    fn commands(&self) -> &'static [&'static str] {
        self.known()
    }

    /// `CMD_SET_AVATAR` is partial: what it keeps is served back over HTTP,
    /// and no retail client has been seen reading it there.
    /// The rest send every field their readers take.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        self.known()
            .contains(&command)
            .then_some(if command == SET_AVATAR {
                Fidelity::Partial
            } else {
                Fidelity::Full
            })
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.known().contains(&command) {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        let pid = match &self.identity {
            Some(identity) => identity.pid(),
            None => request.num("pid"),
        };
        match command {
            // The merged bits, before the side effect keeps them: the reply is
            // built first and has to show the words this request adds.
            SET_GP_ACHIEVEMENT
                if matches!(
                    self.title,
                    Title::Pes2018 | Title::Pes2019 | Title::Pes2020 | Title::Pes2021
                ) || self.card_gen.is_some_and(|g| g.early()) =>
            {
                let words = self.merged_achievements(pid, request);
                reply
                    .set_num("all_gp", self.wallet(pid, "gp"))
                    .set_num_array("all_achievement_bit_array", &words);
            }
            GET_GP_ACHIEVEMENT => {
                let words = pid
                    .and_then(|pid| {
                        self.store
                            .field(pid, GP_ACHIEVEMENT_KEY, "all_achievement_bit_array")
                    })
                    .map(|t| player_settings::split_numbers(&t))
                    .unwrap_or_default();
                reply
                    .set_num("all_gp", self.wallet(pid, "gp"))
                    .set_num("pes_point", self.wallet(pid, "coins"))
                    .set_array(
                        "all_achievement_bit_array",
                        words.into_iter().map(KvValue::Number).collect(),
                    );
            }
            // Result alone, kept by the side effect.
            c if is_save(c) => {}
            // PES 2014 and PES 2013 read a plan that was never saved as
            // `ERR_DATANOTFOUND` (OBSERVED in PES 2013's reader, where any
            // other answer without a 1256-byte plan ended the Master League
            // scene; INFERRED for PES 2014, whose command and fields are the
            // same).
            c @ (GET_GAMEPLAN | GET_ML_GAMEPLAN) if self.title == Title::Pes2014 => {
                let saved = self
                    .read_key(c, request)
                    .zip(request.num("pid").or(pid))
                    .and_then(|(key, pid)| self.store.get(pid, &key));
                match saved {
                    Some(fields) => write_fields(&mut reply, &fields),
                    None => {
                        reply.set_text(envelope::RESULT, "ERR_DATANOTFOUND");
                    }
                }
            }
            // The avatar a player uploaded, whoever asks. None uploaded is a
            // size of zero, which PES 2013's reader takes as nothing to show
            // before it reads anything else (INFERRED to hold here).
            GET_AVATAR => {
                let saved = request
                    .num("pid")
                    .or(pid)
                    .and_then(|pid| self.store.get(pid, AVATAR_KEY));
                match saved {
                    Some(fields) => write_fields(&mut reply, &fields),
                    None => {
                        reply.set_num("avatar_data_size", 0);
                    }
                }
            }
            // What the player saved, or `result` alone for what it never has,
            // which every one of these decoders reads as "nothing here" and
            // leaves at its defaults.
            c => {
                let saved = self
                    .read_key(c, request)
                    .zip(pid)
                    .and_then(|(key, pid)| self.store.get(pid, &key));
                if let Some(fields) = saved {
                    write_fields(&mut reply, &fields);
                }
            }
        }
        Some(reply)
    }

    /// Keep a save for the connection's player, and hand the World the same
    /// record to store.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let command = request.command()?;
        if !self.known().contains(&command) || !is_save(command) {
            return None;
        }
        // The player this connection selected, and no other: a request's own
        // `pid` would let one player write another's records.
        let Some(pid) = crate::pes2021_world::player_of(conn) else {
            tracing::warn!(
                command,
                "a player record arrived with no player to keep it for; not kept"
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

    fn request(command: &str, pid: i64) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 1)
            .set_num("pid", pid);
        m
    }

    #[test]
    fn achievement_words_are_ored_and_bounded() {
        let handler = Pes2021Settings::new(Title::Pes2021, PlayerSettings::default());
        handler.store.save(
            5,
            GP_ACHIEVEMENT_KEY,
            player_settings::fields(&[("all_achievement_bit_array", "1,8".into())]),
        );
        let mut save = request(SET_GP_ACHIEVEMENT, 5);
        save.set_num_array("new_achievement_bit_array", &[2, 8, 4]);
        assert_eq!(handler.merged_achievements(Some(5), &save), vec![3, 8, 4]);
        let mut same = request(SET_GP_ACHIEVEMENT, 5);
        same.set_num_array("new_achievement_bit_array", &[1]);
        assert_eq!(
            handler.record_for(5, &same),
            None,
            "nothing new, nothing to store"
        );
        let mut huge = request(SET_GP_ACHIEVEMENT, 6);
        huge.set_num_array(
            "new_achievement_bit_array",
            &vec![1; MAX_ACHIEVEMENT_WORDS + 10],
        );
        assert_eq!(
            handler.merged_achievements(Some(6), &huge).len(),
            MAX_ACHIEVEMENT_WORDS
        );
    }

    /// PES 2015's and PES 2016's schemas read `all_gp` from this reply and the
    /// client writes it over the myClub header's GP (OBSERVED, PES 2015: a
    /// reply with `result` alone blanked a 100,000 balance to 0 after a hire).
    #[test]
    fn pes_2015_and_2016_answer_the_gp_save_with_the_balance() {
        use crate::pes2017_myclub::Gen;
        for gen in [Gen::Pes2015, Gen::Pes2016] {
            let store = PlayerSettings::default();
            store.save(
                5,
                gen.cards_key(),
                player_settings::fields(&[("gp", "95000".into())]),
            );
            let handler = Pes2021Settings::new(Title::Pes2017, store).with_card_gen(Some(gen));
            let mut save = request(SET_GP_ACHIEVEMENT, 5);
            save.set_num_array("new_achievement_bit_array", &[1]);
            let reply = handler.answer(&save).expect("answered");
            assert_eq!(reply.num("all_gp"), Some(95_000), "{gen:?}");
            assert!(reply.get("all_achievement_bit_array").is_some(), "{gen:?}");
        }
    }

    #[test]
    fn each_title_claims_only_what_its_binary_defines() {
        let p17 = Pes2021Settings::new(Title::Pes2017, PlayerSettings::default());
        let p21 = Pes2021Settings::new(Title::Pes2021, PlayerSettings::default());
        assert!(p17.answer(&request(GET_COOP_MATCH_DATA, 1)).is_none());
        assert!(p21.answer(&request(GET_GAMEPLAN, 1)).is_none());
        for (title, commands) in [
            (Title::Pes2021, PES2021_SETTINGS_COMMANDS),
            (Title::Pes2017, PES2017_SETTINGS_COMMANDS),
            (Title::Pes2018, PES2018_SETTINGS_COMMANDS),
            (Title::Pes2019, PES2018_SETTINGS_COMMANDS),
        ] {
            let schema = crate::schema::for_title(title).expect("a schema");
            for command in commands {
                assert!(
                    schema.contains_key(*command),
                    "{title:?} does not define {command}"
                );
            }
        }
    }

    #[test]
    fn coop_player_grades_are_kept_as_the_giver_s_record() {
        let store = PlayerSettings::default();
        let handler = Pes2021Settings::new(Title::Pes2021, store.clone());
        let pair = |pid: i64, grade: i64| {
            let mut m = KvMessage::new();
            m.set_num("pid", pid).set_num("grade", grade);
            m
        };
        let mut req = request(SET_COOP_PLAYER_GRADE, 9);
        req.set_list("grade_list", vec![pair(10, 3), pair(11, 1)])
            .set_list("oppo_grade_list", vec![pair(20, 2)]);
        assert_eq!(
            handler
                .answer(&req)
                .and_then(|r| r.text(envelope::RESULT).map(str::to_string))
                .as_deref(),
            Some("NOERR")
        );
        let (key, fields) = handler.record_for(9, &req).expect("a record");
        assert_eq!(key, COOP_PLAYER_GRADE_KEY);
        let get = |k: &str| fields.iter().find(|(f, _)| f == k).map(|(_, v)| v.clone());
        assert_eq!(get("grade_list").as_deref(), Some("10:3\n11:1"));
        assert_eq!(get("oppo_grade_list").as_deref(), Some("20:2"));
    }

    #[test]
    fn a_title_without_the_economy_answers_its_club_balance_not_zero() {
        use crate::pes2017_myclub::Gen;
        for title in [Title::Pes2018, Title::Pes2019, Title::Pes2020] {
            let gen = Gen::from_title(title).expect("a club generation");
            let store = PlayerSettings::default();
            let handler = Pes2021Settings::new(title, store.clone());
            let ask = || {
                let mut req = request(SET_GP_ACHIEVEMENT, 7);
                req.set_num_array("new_achievement_bit_array", &[1]);
                handler.answer(&req).expect("answered").num("all_gp")
            };
            assert_eq!(ask(), Some(0), "{title:?}: no club, no balance");
            store.save(
                7,
                gen.cards_key(),
                player_settings::fields(&[("cards", "1,2,0,0,0".to_string())]),
            );
            assert_eq!(ask(), Some(100_000), "{title:?}: the starting balance");
            let mut cards = store.get(7, gen.cards_key()).unwrap_or_default();
            cards.push(("gp".to_string(), "101000".to_string()));
            store.save(7, gen.cards_key(), cards);
            assert_eq!(ask(), Some(101_000), "{title:?}: the earned balance");
        }
    }
}
