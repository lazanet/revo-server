//! PES 2017 and PES 2021 players among themselves: following, the two refusal
//! lists, another player's card and one's own profile text.
//!
//! Every command here reaches the World and is answered from what it holds.
//! Nothing is answered from configuration: a follow is an event, the follow
//! list is the World's, and a card shows what its owner last set.
//!
//! # What each title has
//!
//! PES 2021: `CMD_FOLLOW_USER`, `CMD_GET_FOLLOW_LIST`, `CMD_LOCK_FOLLOW_USER`,
//! `CMD_SET_COOP_REJECT`, `CMD_GET_COOP_REJECT_LIST`, `CMD_SET_MATCHREJECTPID`,
//! `CMD_GET_MATCHREJECTLIST`, `CMD_GET_PLAYERINFO`, `CMD_SET_PLAYERPROFILE`,
//! and `CMD_GET_COOP_PROFILE`, the co-op profile screen's read of the same
//! player (decoder `0x141c69830`, `coop-decoders.txt`).
//! PES 2017 has the last four and none of the rest (its own command schema,
//! `corpus/pes2017/reference/command-schema.txt`). Neither has a friend list:
//! following replaced it. The match list and the co-op list are the World's
//! two [`RejectList`]s.
//!
//! # Where the shapes come from
//!
//! PES 2021's replies are read from the client's decoders, which are listed
//! key by key with their nesting in
//! `social-decoders.txt` (OBSERVED from
//! code; not yet seen on a wire). Its requests are read from the matching
//! encoders, with element types INFERRED from the packing routine each value
//! goes through. PES 2017's card is the nested shape
//! [`crate::playerinfo::write_player_info_2017`] already sends; its match-reject
//! entries carry `pname` as text, which is the type
//! `corpus/pes2017/reference/decoder-types.txt` reads for that decoder (the
//! entry's nesting there is INFERRED from PES 2013's and PES 2021's).
//!
//! Enumerated text fields whose tables were not read (`manner`,
//! `disconnect_rate`, `division`, `skill_rank`, `coop_manner` and their kin on
//! the card) are left out. A generated decoder only stores keys that are
//! present, so an absent key keeps the client's default, while a value outside
//! its table is a lookup the client has no answer for.

use pes_proto::{KvMessage, KvValue, Title};
use pes_runtime::parked::{Correlation, Parked, UNCORRELATED};
use pes_world::command::{Message, Operation, Reject};
use pes_world::ids::wire_pid;
use pes_world::ids::ProfileId;
use pes_world::model::{PlayerCard, PublicProfile, RejectList, SocialEntry};
use pes_world::{Command, ConnId};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity};

pub const FOLLOW_USER: &str = "CMD_FOLLOW_USER";
pub const GET_FOLLOW_LIST: &str = "CMD_GET_FOLLOW_LIST";
pub const LOCK_FOLLOW_USER: &str = "CMD_LOCK_FOLLOW_USER";
pub const SET_COOP_REJECT: &str = "CMD_SET_COOP_REJECT";
pub const GET_COOP_REJECT_LIST: &str = "CMD_GET_COOP_REJECT_LIST";
pub const GET_PLAYERINFO: &str = "CMD_GET_PLAYERINFO";
pub const SET_PLAYERPROFILE: &str = "CMD_SET_PLAYERPROFILE";
pub const GET_COOP_PROFILE: &str = "CMD_GET_COOP_PROFILE";
pub const SET_MATCHREJECTPID: &str = "CMD_SET_MATCHREJECTPID";
pub const GET_MATCHREJECTLIST: &str = "CMD_GET_MATCHREJECTLIST";

const PES2021_COMMANDS: &[&str] = &[
    FOLLOW_USER,
    GET_FOLLOW_LIST,
    LOCK_FOLLOW_USER,
    SET_COOP_REJECT,
    GET_COOP_REJECT_LIST,
    SET_MATCHREJECTPID,
    GET_MATCHREJECTLIST,
    GET_PLAYERINFO,
    SET_PLAYERPROFILE,
    GET_COOP_PROFILE,
];

const PES2017_COMMANDS: &[&str] = &[
    SET_MATCHREJECTPID,
    GET_MATCHREJECTLIST,
    GET_PLAYERINFO,
    SET_PLAYERPROFILE,
];

/// The client's yes/no values, tested `== "YES"` (the getter `0x141b9fbd0`;
/// see `docs/pes2021-matching-sequence.md`). That `is_locked`, `is_follow` and
/// `is_clan_member` go through the same table is INFERRED from their names and
/// their `str` storage.
const YES: &str = "YES";
const NO: &str = "NO";

/// The co-op courtesy rating's values, in the client's order (getter
/// `0x141b9f800`, OBSERVED).
const COOP_MANNERS: [&str; 5] = ["C", "B", "A", "AA", "AAA"];

/// Where PES 2014 players' birth month and day, country and area are kept
/// (`PlayerSettings`, through the World as `Command::SaveProfileData`). The
/// World's public profile holds the favourites and the introduction only.
/// **Chosen**; the prefix stores the record under the unsigned player id.
pub const PROFILE_EXTRA_KEY: &str = "pes2021.pes2014.playerprofile";
/// The numbers `CMD_SET_PLAYERPROFILE` sends that [`PROFILE_EXTRA_KEY`] keeps,
/// all numbers on the card (READ: the 2010-2013 card PES 2014 reads).
const PROFILE_EXTRA_FIELDS: [&str; 5] =
    ["birthmonth", "birthday", "country", "area", "nickname_id"];

fn yes_no(b: bool) -> &'static str {
    if b {
        YES
    } else {
        NO
    }
}

#[derive(Debug, Clone)]
pub struct Pes2021Social {
    title: Title,
    /// Where `CMD_SET_COOP_MATCH_DATA` keeps each player's match data
    /// (`crate::pes2021_settings`), which the co-op profile sends back.
    settings: Option<crate::player_settings::PlayerSettings>,
}

impl Pes2021Social {
    pub fn for_title(title: Title) -> Self {
        Self {
            title,
            settings: None,
        }
    }

    pub fn with_settings(mut self, settings: crate::player_settings::PlayerSettings) -> Self {
        self.settings = Some(settings);
        self
    }

    /// The co-op numbers of `coop_profile_data`, from the World's records
    /// (`pes_world::records`, "Co-op matches"; the rules there are CHOSEN),
    /// and the player's own match data as it last sent it.
    ///
    /// `match_data` is the blob `CMD_SET_COOP_MATCH_DATA` sends (a 0x200-byte
    /// buffer written out as text, `0x141ddd080`) and `CMD_GET_COOP_MATCH_DATA`
    /// reads back. That the profile's `match_data`, under the same name and
    /// type, is the same blob (the playing styles the profile shows) is
    /// INFERRED from the names; nothing here reads inside it.
    fn coop_numbers(&self, data: &mut KvMessage, card: &PlayerCard) {
        let s = &card.stats;
        data.set_num("coop_level", i64::from(s.coop_level()))
            .set_num("coop_level_point", i64::from(s.coop_points))
            .set_num("online_match", i64::from(s.coop_online))
            .set_num("vscom_match", i64::from(s.coop_vscom));
        if self.title == Title::Pes2018 {
            // PES 2018's field, with its client's spelling; whether the
            // player is a beginner is not tracked, so never (CHOSEN).
            data.set_text("is_coop_begginer", NO);
        }
        let kept = self.settings.as_ref().and_then(|store| {
            let pid = wire_pid(card.profile.get());
            let key = crate::pes2021_settings::COOP_MATCH_DATA_KEY;
            let size: i64 = store.field(pid, key, "match_data_size")?.parse().ok()?;
            Some((size, store.field(pid, key, "match_data")?))
        });
        match kept {
            Some((size, blob)) => {
                data.set_num("match_data_size", size)
                    .set_text("match_data", &blob);
            }
            None => {
                data.set_num("match_data_size", 0);
            }
        }
    }

    fn table(&self) -> &'static [&'static str] {
        match self.title {
            Title::Pes2021 | Title::Pes2020 | Title::Pes2018 | Title::Pes2019 => PES2021_COMMANDS,
            Title::Pes2014 | Title::Pes2017 => PES2017_COMMANDS,
            _ => &[],
        }
    }

    fn claims(&self, command: &str) -> bool {
        self.table().contains(&command)
    }

    /// A card for a connection the World does not know yet.
    ///
    /// PES 2017 asks for its own card straight after `CMD_SET_CURRENTPLAYER`
    /// (`docs/pes2017-login.md`), and a login the World could not resolve would
    /// otherwise turn that into a refusal the account context never gave. It
    /// names nobody: which stored player this connection is, is exactly what
    /// is unknown, and guessing is how a client is shown another's name.
    fn own_card_fallback(&self) -> PlayerCard {
        PlayerCard {
            profile: ProfileId(0),
            name: pes_world::model::Name::new(""),
            public: PublicProfile::default(),
            following: false,
            followers: 0,
            online: true,
            stats: Default::default(),
        }
    }

    fn card(&self, card: &PlayerCard) -> KvMessage {
        let mut reply = named(GET_PLAYERINFO, ResultCode::NoErr);
        if self.title == Title::Pes2014 {
            // READ: PES 2014's decoder reads the 2010-2013 card (`name`, `xuid`,
            // `is_login`, `match_num`, `birthmonth`, `country`, `teamLog`, ...;
            // `corpus/pes2014/reference/command-schema.txt`), not PES 2017's
            // nested records. Written by the PES 2013 card writer, whose
            // fields the connection prunes to the ones 2014 reads. INFERRED:
            // the values mean what they meant there.
            let mut info = crate::playerinfo::PlayerInfo {
                name: card.name.as_str().to_string(),
                favorite_team: card.public.favourite_team.trim().parse().unwrap_or(0),
                favorite_player: card.public.favourite_player.trim().parse().unwrap_or(0),
                intro: card.public.intro.clone(),
                ..Default::default()
            }
            .with_stats(&card.stats);
            if let Some(extra) = self
                .settings
                .as_ref()
                .and_then(|s| s.get(wire_pid(card.profile.get()), PROFILE_EXTRA_KEY))
            {
                let number = |k: &str| {
                    extra
                        .iter()
                        .find(|(n, _)| n == k)
                        .and_then(|(_, v)| v.trim().parse::<i64>().ok())
                };
                info.birth_month = number("birthmonth").unwrap_or(info.birth_month);
                info.birth_day = number("birthday").unwrap_or(info.birth_day);
                info.country = number("country").unwrap_or(info.country);
                info.area = number("area").unwrap_or(info.area);
                info.nickname_id = number("nickname_id").unwrap_or(info.nickname_id);
            }
            info.write_into(&mut reply);
            // READ: PES 2014's card decoder tests `country` for a number and
            // `favoriteTeam` and `favoritePlayer` for text, where the writer
            // above (PES 2013's) sends the reverse, so those three would be
            // skipped as the wrong type.
            reply.set_num("country", info.country);
            reply.set_text("favoriteTeam", &card.public.favourite_team);
            reply.set_text("favoritePlayer", &card.public.favourite_player);
            if let Some(store) = &self.settings {
                crate::pes2014_ml::write_card(store, wire_pid(card.profile.get()), &mut reply);
            }
            return reply;
        }
        if self.title.is_2017_dialect() {
            // The one shape PES 2017 accepts for this reply; see
            // `crate::playerinfo`. Its favourites go out as numbers there,
            // so text that is not a number is sent as none.
            let info = crate::playerinfo::PlayerInfo {
                name: card.name.as_str().to_string(),
                favorite_team: card.public.favourite_team.trim().parse().unwrap_or(0),
                favorite_player: card.public.favourite_player.trim().parse().unwrap_or(0),
                intro: card.public.intro.clone(),
                ..Default::default()
            }
            .with_stats(&card.stats);
            crate::playerinfo::write_player_info_2017(&mut reply, &info);
            if self.title == Title::Pes2018 {
                // PES 2018 reads PES 2017's card and, after it, the co-op
                // block PES 2021's card also has (`coop_profile_data`,
                // INFERRED from its schema's field order).
                let mut coop = KvMessage::new();
                coop.set_text("is_follow", yes_no(card.following))
                    .set_num("follower", i64::from(card.followers));
                self.coop_numbers(&mut coop, card);
                reply.set_record("coop_profile_data", coop);
            }
            return reply;
        }
        reply.set_num("pid", wire_pid(card.profile.get()));
        reply.set_record("pname", crate::pairing::player_name(card.name.as_str()));
        reply.set_text("favoriteTeam", &card.public.favourite_team);
        reply.set_text("favoritePlayer", &card.public.favourite_player);
        reply.set_text("intro", &card.public.intro);
        // The player's match record, as the World counted it. See
        // `crate::match_records::rankmatch_stats` for the shape.
        reply.set_record(
            "rankmatch_stats",
            crate::match_records::rankmatch_stats(&card.stats),
        );
        // The same co-op numbers as the co-op profile's.
        let mut coop = KvMessage::new();
        coop.set_text("is_follow", yes_no(card.following))
            .set_num("follower", i64::from(card.followers));
        self.coop_numbers(&mut coop, card);
        reply.set_record("coop_profile_data", coop);
        reply
    }

    /// `CMD_GET_COOP_PROFILE`'s reply: `user_info` (`{pid, pname}`) and
    /// `coop_profile_data`, in the nesting the decoder reads.
    ///
    /// The co-op numbers are [`Self::coop_numbers`]. `coop_manner` is the
    /// World's courtesy rating as a letter of the client's table.
    /// `is_follow` and `follower` are the World's follow table, as on the card.
    fn coop_profile(&self, card: &PlayerCard) -> KvMessage {
        let mut reply = named(GET_COOP_PROFILE, ResultCode::NoErr);
        let mut user = KvMessage::new();
        user.set_num("pid", wire_pid(card.profile.get()));
        user.set_record("pname", crate::pairing::player_name(card.name.as_str()));
        reply.set_record("user_info", user);
        let mut data = KvMessage::new();
        data.set_text("is_follow", yes_no(card.following))
            .set_num("follower", i64::from(card.followers))
            .set_text(
                "coop_manner",
                COOP_MANNERS[usize::from(card.stats.coop_manner()).min(4)],
            );
        self.coop_numbers(&mut data, card);
        reply.set_record("coop_profile_data", data);
        reply
    }

    /// `{pid, pname}`, the entry of every refusal list. `pname` is a record
    /// in PES 2021 (both decoders) and text in PES 2017.
    fn reject_entry(&self, entry: &SocialEntry) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_num("pid", wire_pid(entry.profile.get()));
        if self.title.is_2017_dialect() {
            r.set_text("pname", entry.name.as_str());
        } else {
            r.set_record("pname", crate::pairing::player_name(entry.name.as_str()));
        }
        r
    }

    fn reject_list(&self, command: &str, entries: &[SocialEntry]) -> KvMessage {
        let mut reply = named(command, ResultCode::NoErr);
        reply.set_list(
            "reject_list",
            entries.iter().map(|e| self.reject_entry(e)).collect(),
        );
        reply.set_num("reject_list_num", entries.len() as i64);
        reply
    }
}

/// A reply naming its command, before the service stamps `rqid`.
fn named(command: &str, result: ResultCode) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m.set_text(envelope::RESULT, result.as_str());
    m
}

/// The ids in a request's list field, in either form a client of this
/// generation writes one: records naming `pid` (`follow_user_id_list`, whose
/// elements are `{pid, pname}`), or bare integers (`set_reject_pid_list`).
fn pids(request: &KvMessage, key: &str) -> Vec<ProfileId> {
    match request.get(key) {
        Some(KvValue::List(records)) => records
            .iter()
            .filter_map(|r| {
                r.num("pid")
                    .or_else(|| r.record("user_id").and_then(|u| u.num("pid")))
            })
            .map(|p| ProfileId(p as i32))
            .collect(),
        Some(KvValue::Array(values)) => values
            .iter()
            .filter_map(KvValue::as_i64)
            .map(|p| ProfileId(p as i32))
            .collect(),
        Some(KvValue::Number(n)) => vec![ProfileId(*n as i32)],
        Some(KvValue::Record(r)) => r
            .num("pid")
            .map(|p| vec![ProfileId(p as i32)])
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// A field that may be text or a number, as text. PES 2021 builds these from
/// strings; what PES 2017 and PES 2013 send is not read.
fn text_of(record: &KvMessage, key: &str) -> Option<String> {
    match record.get(key)? {
        KvValue::Text(t) => Some(t.clone()),
        KvValue::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// `CMD_SET_PLAYERPROFILE`'s three texts, top level or inside `profile`.
///
/// The encoder writes a `profile` document and then the fields; which of them
/// sit inside it is INFERRED, so both places are read, the record first.
pub fn public_profile(request: &KvMessage) -> PublicProfile {
    let nested = request.record("profile");
    let read = |key: &str| {
        nested
            .and_then(|p| text_of(p, key))
            .or_else(|| text_of(request, key))
            .unwrap_or_default()
    };
    PublicProfile {
        favourite_team: read("favorite_team"),
        favourite_player: read("favorite_player"),
        intro: read("intro"),
    }
}

/// `is_lock`: a string on the wire (the encoder packs a string there); a
/// number or a boolean is accepted as well rather than read as "no".
fn is_lock(request: &KvMessage) -> bool {
    match request.get("is_lock") {
        Some(KvValue::Text(t)) => t == YES,
        Some(KvValue::Number(n)) => *n != 0,
        Some(KvValue::Bool(b)) => *b,
        _ => false,
    }
}

/// The command a refused operation is answered on, for the operations this
/// module routes.
fn refused_command(operation: Operation) -> Option<&'static str> {
    Some(match operation {
        Operation::UpdateFollows => FOLLOW_USER,
        Operation::ListFollows => GET_FOLLOW_LIST,
        Operation::LockFollow => LOCK_FOLLOW_USER,
        Operation::UpdateMatchRejects => SET_MATCHREJECTPID,
        Operation::ListMatchRejects => GET_MATCHREJECTLIST,
        Operation::UpdateCoopRejects => SET_COOP_REJECT,
        Operation::ListCoopRejects => GET_COOP_REJECT_LIST,
        Operation::GetPlayerCard => GET_PLAYERINFO,
        Operation::SetPublicProfile => SET_PLAYERPROFILE,
        Operation::GetCoopProfile => GET_COOP_PROFILE,
        _ => return None,
    })
}

/// The request a message answers.
fn answers(message: &Message) -> Option<&'static str> {
    Some(match message {
        Message::FollowsUpdated => FOLLOW_USER,
        Message::FollowList(_) => GET_FOLLOW_LIST,
        Message::FollowLocked => LOCK_FOLLOW_USER,
        Message::MatchRejectsUpdated {
            list: RejectList::Match,
            ..
        } => SET_MATCHREJECTPID,
        Message::MatchRejectList {
            list: RejectList::Match,
            ..
        } => GET_MATCHREJECTLIST,
        Message::MatchRejectsUpdated {
            list: RejectList::Coop,
            ..
        } => SET_COOP_REJECT,
        Message::MatchRejectList {
            list: RejectList::Coop,
            ..
        } => GET_COOP_REJECT_LIST,
        Message::PlayerCard(_) => GET_PLAYERINFO,
        Message::CoopProfile(_) => GET_COOP_PROFILE,
        Message::PublicProfileSet => SET_PLAYERPROFILE,
        Message::Rejected { operation, .. } => return refused_command(*operation),
        _ => return None,
    })
}

impl ContextHandler for Pes2021Social {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// Serves nothing on its own; the handlers behind it name the contexts.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        self.table()
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        if !self.claims(command) {
            return None;
        }
        Some(match command {
            // Enumerated fields on the card are left out until their tables
            // are read.
            GET_PLAYERINFO | GET_COOP_PROFILE => Fidelity::Partial,
            // The request's nesting under `profile` is inferred.
            SET_PLAYERPROFILE => Fidelity::Partial,
            _ => Fidelity::Full,
        })
    }

    fn routes_to_world(&self) -> bool {
        !self.table().is_empty()
    }

    /// Nothing is answered here; every command becomes a World command and its
    /// reply is rendered from the World's message.
    fn answer(&self, _request: &KvMessage) -> Option<KvMessage> {
        None
    }

    /// PES 2014's birth month and day, country and area, which the World's
    /// public profile has no place for: kept beside it and sent back on the
    /// card.
    fn world_side_effect(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        if self.title != Title::Pes2014 || request.command()? != SET_PLAYERPROFILE {
            return None;
        }
        let store = self.settings.as_ref()?;
        let pid = crate::pes2021_world::player_of(conn)?;
        let nested = request.record("profile");
        let fields: Vec<(String, String)> = PROFILE_EXTRA_FIELDS
            .iter()
            .filter_map(|key| {
                let value = nested
                    .and_then(|p| text_of(p, key))
                    .or_else(|| text_of(request, key))?;
                Some((key.to_string(), value))
            })
            .collect();
        if fields.is_empty() || !store.save(pid, PROFILE_EXTRA_KEY, fields.clone()) {
            return None;
        }
        Some(Command::SaveProfileData {
            conn,
            key: PROFILE_EXTRA_KEY.to_string(),
            fields,
        })
    }

    fn world_command(&self, conn: ConnId, request: &KvMessage) -> Option<Command> {
        let command = request.command()?;
        if !self.claims(command) {
            return None;
        }
        Some(match command {
            FOLLOW_USER => Command::UpdateFollows {
                conn,
                // PES 2018 names the lists `follow_pid_list` and
                // `unfollow_pid_list` (INFERRED from its encoder).
                follow: [
                    pids(request, "follow_user_id_list"),
                    pids(request, "follow_pid_list"),
                ]
                .concat(),
                unfollow: [
                    pids(request, "unfollow_user_id_list"),
                    pids(request, "unfollow_pid_list"),
                ]
                .concat(),
            },
            GET_FOLLOW_LIST => Command::ListFollows { conn },
            // An absent target is sent on as profile zero, which nobody
            // follows, so the refusal names the right command.
            LOCK_FOLLOW_USER => Command::LockFollow {
                conn,
                profile: ProfileId(request.num("target_pid").unwrap_or(0) as i32),
                locked: is_lock(request),
            },
            SET_COOP_REJECT => Command::UpdateMatchRejects {
                conn,
                list: RejectList::Coop,
                reject: pids(request, "set_reject_pid_list"),
                accept: pids(request, "unset_reject_pid_list"),
            },
            GET_COOP_REJECT_LIST => Command::ListMatchRejects {
                conn,
                list: RejectList::Coop,
            },
            // One player per request, `is_reject` saying which way: `YES` or
            // `NO`, as PES 2013 sends it (`docs/pes2013-live-commands.md`), and
            // a string in PES 2021's encoder too. Anything but `NO` refuses,
            // the reading PES 2013's handler already makes.
            SET_MATCHREJECTPID => {
                // PES 2014 sends the player in `pid`, as PES 2013 does
                // (OBSERVED in 2013's request builders, `docs/pes2013-live-commands.md`;
                // READ for 2014: its encoder has no `reject_pid`).
                let named_in = if self.title == Title::Pes2014 {
                    "pid"
                } else {
                    "reject_pid"
                };
                let target: Vec<ProfileId> = request
                    .num(named_in)
                    .map(|p| ProfileId(p as i32))
                    .into_iter()
                    .collect();
                if request.text("is_reject") == Some(NO) {
                    Command::UpdateMatchRejects {
                        conn,
                        list: RejectList::Match,
                        reject: vec![],
                        accept: target,
                    }
                } else {
                    Command::UpdateMatchRejects {
                        conn,
                        list: RejectList::Match,
                        reject: target,
                        accept: vec![],
                    }
                }
            }
            GET_MATCHREJECTLIST => Command::ListMatchRejects {
                conn,
                list: RejectList::Match,
            },
            // PES 2021 names the player in `user_id` (`{pid, pname}`) beside
            // its own `pid`; PES 2017 sends `pid` alone. Zero, when nothing
            // names one, is the requester's own card.
            GET_PLAYERINFO => {
                let target = request
                    .record("user_id")
                    .and_then(|u| u.num("pid"))
                    .or_else(|| request.num("pid"))
                    .unwrap_or(0);
                Command::GetPlayerCard {
                    conn,
                    profile: ProfileId(target as i32),
                }
            }
            SET_PLAYERPROFILE => Command::SetPublicProfile {
                conn,
                profile: public_profile(request),
            },
            // `pid` names the player, own or another's; zero or none is the
            // requester's own.
            GET_COOP_PROFILE => Command::GetCoopProfile {
                conn,
                profile: ProfileId(request.num("pid").unwrap_or(0) as i32),
            },
            _ => return None,
        })
    }

    fn render_world(&self, message: &Message) -> Vec<KvMessage> {
        if self.table().is_empty() {
            return Vec::new();
        }
        let mut reply = match message {
            Message::FollowsUpdated => named(FOLLOW_USER, ResultCode::NoErr),
            Message::FollowLocked => named(LOCK_FOLLOW_USER, ResultCode::NoErr),
            Message::FollowList(entries) => {
                let mut reply = named(GET_FOLLOW_LIST, ResultCode::NoErr);
                let list = entries
                    .iter()
                    .map(|e| {
                        let mut user = KvMessage::new();
                        user.set_num("pid", wire_pid(e.profile.get()));
                        user.set_record("pname", crate::pairing::player_name(e.name.as_str()));
                        let mut r = KvMessage::new();
                        r.set_record("user_id", user);
                        r.set_text("is_locked", yes_no(e.locked));
                        // Clans are not modelled; nobody is in one.
                        r.set_text("is_clan_member", NO);
                        r
                    })
                    .collect();
                reply.set_list("follow_list", list);
                reply.set_num("follow_list_num", entries.len() as i64);
                reply
            }
            // The match list's setter reads `result` alone (its decoder has
            // no other key); the co-op list's reads the list back.
            Message::MatchRejectsUpdated {
                list: RejectList::Match,
                ..
            } => named(SET_MATCHREJECTPID, ResultCode::NoErr),
            Message::MatchRejectsUpdated {
                list: RejectList::Coop,
                entries,
            } => self.reject_list(SET_COOP_REJECT, entries),
            Message::MatchRejectList {
                list: RejectList::Match,
                entries,
            } => self.reject_list(GET_MATCHREJECTLIST, entries),
            Message::MatchRejectList {
                list: RejectList::Coop,
                entries,
            } => self.reject_list(GET_COOP_REJECT_LIST, entries),
            Message::PlayerCard(card) => self.card(card),
            Message::CoopProfile(card) => self.coop_profile(card),
            Message::Rejected {
                operation: Operation::GetCoopProfile,
                reason: Reject::NotAuthenticated | Reject::NoProfileSelected,
            } => self.coop_profile(&self.own_card_fallback()),
            // No `error_*` field: the decoder stores them as text and nothing
            // here rejects a profile, so the client's own empty default is the
            // honest value (PES 2013's handler compares the same fields against
            // `ERR_*` tokens; see `docs/pes2013-bringup.md`).
            Message::PublicProfileSet => named(SET_PLAYERPROFILE, ResultCode::NoErr),
            Message::Rejected {
                operation: Operation::GetPlayerCard,
                reason: Reject::NotAuthenticated | Reject::NoProfileSelected,
            } => self.card(&self.own_card_fallback()),
            Message::Rejected { operation, .. } => match refused_command(*operation) {
                // `ERR_REFUSED`, the general failure in the client's result
                // table (index 96; see `crate::envelope::ResultCode`).
                Some(command) => named(command, ResultCode::Refused),
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        if self.title == Title::Pes2018 {
            crate::pairing::plain_names(&mut reply);
        }
        vec![reply]
    }

    /// The recipient's own outstanding request of that name, never the
    /// sender's. See `pes_runtime::parked`.
    fn correlation(&self, parked: &Parked, message: &Message) -> Correlation {
        answers(message)
            .and_then(|c| parked.get(c))
            .unwrap_or(UNCORRELATED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 3);
        m
    }

    fn pes2021() -> Pes2021Social {
        Pes2021Social::for_title(Title::Pes2021)
    }

    #[test]
    fn a_follow_request_names_its_players_in_records() {
        let mut target = KvMessage::new();
        target
            .set_num("pid", 22)
            .set_record("pname", crate::pairing::player_name("b"));
        let mut req = request(FOLLOW_USER);
        req.set_list("follow_user_id_list", vec![target]);
        req.set_num_array("unfollow_user_id_list", &[33]);
        assert_eq!(
            pes2021().world_command(ConnId(1), &req),
            Some(Command::UpdateFollows {
                conn: ConnId(1),
                follow: vec![ProfileId(22)],
                unfollow: vec![ProfileId(33)]
            })
        );
    }

    #[test]
    fn a_lock_reads_its_flag_as_the_client_writes_it() {
        let mut req = request(LOCK_FOLLOW_USER);
        req.set_num("target_pid", 5).set_text("is_lock", "YES");
        assert_eq!(
            pes2021().world_command(ConnId(1), &req),
            Some(Command::LockFollow {
                conn: ConnId(1),
                profile: ProfileId(5),
                locked: true
            })
        );
    }

    #[test]
    fn a_profile_is_read_from_inside_its_record_or_beside_it() {
        let mut inner = KvMessage::new();
        inner.set_text("favorite_team", "t").set_text("intro", "hi");
        let mut req = request(SET_PLAYERPROFILE);
        req.set_record("profile", inner)
            .set_text("favorite_player", "p");
        assert_eq!(
            public_profile(&req),
            PublicProfile {
                favourite_team: "t".into(),
                favourite_player: "p".into(),
                intro: "hi".into()
            }
        );
    }

    #[test]
    fn pes2017_is_offered_only_the_commands_it_has() {
        let h = Pes2021Social::for_title(Title::Pes2017);
        assert!(h.world_command(ConnId(1), &request(FOLLOW_USER)).is_none());
        assert!(h
            .world_command(ConnId(1), &request(GET_PLAYERINFO))
            .is_some());
    }

    #[test]
    fn a_coop_profile_request_names_its_player_and_is_answered_in_the_decoders_nesting() {
        let h = pes2021();
        let mut req = request(GET_COOP_PROFILE);
        req.set_num("pid", 41);
        assert_eq!(
            h.world_command(ConnId(1), &req),
            Some(Command::GetCoopProfile {
                conn: ConnId(1),
                profile: ProfileId(41)
            })
        );
        assert_eq!(
            h.world_command(ConnId(1), &request(GET_COOP_PROFILE)),
            Some(Command::GetCoopProfile {
                conn: ConnId(1),
                profile: ProfileId(0)
            })
        );
        assert!(Pes2021Social::for_title(Title::Pes2017)
            .world_command(ConnId(1), &req)
            .is_none());

        let card = PlayerCard {
            profile: ProfileId(41),
            name: pes_world::model::Name::new("forty-one"),
            public: PublicProfile::default(),
            following: true,
            followers: 3,
            online: true,
            stats: Default::default(),
        };
        let out = h.render_world(&Message::CoopProfile(Box::new(card)));
        assert_eq!(out.len(), 1);
        let reply = &out[0];
        assert_eq!(reply.command(), Some(GET_COOP_PROFILE));
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        let user = reply.record("user_info").expect("user_info");
        assert_eq!(user.num("pid"), Some(41));
        assert_eq!(
            user.record("pname").and_then(|p| p.text("name")),
            Some("forty-one")
        );
        let data = reply
            .record("coop_profile_data")
            .expect("coop_profile_data");
        assert_eq!(data.text("is_follow"), Some(YES));
        assert_eq!(data.num("follower"), Some(3));
        assert_eq!(data.num("coop_level"), Some(1));
        assert_eq!(data.text("coop_manner"), Some("A"));
        assert_eq!(data.num("match_data_size"), Some(0));
        assert!(data.get("match_data").is_none());

        let mut parked = Parked::new();
        parked.park(GET_COOP_PROFILE, 9);
        let again = PlayerCard {
            profile: ProfileId(1),
            name: pes_world::model::Name::new("x"),
            public: PublicProfile::default(),
            following: false,
            followers: 0,
            online: true,
            stats: Default::default(),
        };
        assert_eq!(
            h.correlation(&parked, &Message::CoopProfile(Box::new(again))),
            9
        );
    }

    #[test]
    fn the_follow_list_is_records_of_records() {
        let entries = vec![pes_world::model::FollowEntry {
            profile: ProfileId(9),
            name: pes_world::model::Name::new("nine"),
            locked: true,
            online: false,
        }];
        let out = pes2021().render_world(&Message::FollowList(entries));
        assert_eq!(out[0].command(), Some(GET_FOLLOW_LIST));
        assert_eq!(out[0].num("follow_list_num"), Some(1));
        let entry = &out[0].list("follow_list").unwrap()[0];
        assert_eq!(entry.text("is_locked"), Some(YES));
        let user = entry.record("user_id").unwrap();
        assert_eq!(user.num("pid"), Some(9));
        assert_eq!(
            user.record("pname").and_then(|p| p.text("name")),
            Some("nine")
        );
    }

    #[test]
    fn the_follow_list_writes_an_account_id_above_two_to_the_31_unsigned() {
        let high = 2_233_764_731u32;
        let entries = vec![pes_world::model::FollowEntry {
            profile: ProfileId(high as i32),
            name: pes_world::model::Name::new("hi"),
            locked: false,
            online: false,
        }];
        let out = pes2021().render_world(&Message::FollowList(entries));
        let entry = &out[0].list("follow_list").unwrap()[0];
        assert_eq!(
            entry.record("user_id").unwrap().num("pid"),
            Some(i64::from(high))
        );
        let mut target = KvMessage::new();
        target.set_num("pid", i64::from(high));
        let mut req = request(FOLLOW_USER);
        req.set_list("follow_user_id_list", vec![target]);
        assert_eq!(
            pes2021().world_command(ConnId(1), &req),
            Some(Command::UpdateFollows {
                conn: ConnId(1),
                follow: vec![ProfileId(high as i32)],
                unfollow: vec![]
            })
        );
    }

    #[test]
    fn a_refusal_names_the_command_it_refuses() {
        let out = pes2021().render_world(&Message::Rejected {
            operation: Operation::UpdateFollows,
            reason: Reject::PlayerNotHere,
        });
        assert_eq!(out[0].command(), Some(FOLLOW_USER));
        assert_eq!(out[0].text(envelope::RESULT), Some("ERR_REFUSED"));
        assert!(pes2021()
            .render_world(&Message::Rejected {
                operation: Operation::JoinRoom,
                reason: Reject::NoSuchRoom
            })
            .is_empty());
    }

    #[test]
    fn a_card_for_an_unknown_connection_names_nobody() {
        let out = pes2021().render_world(&Message::Rejected {
            operation: Operation::GetPlayerCard,
            reason: Reject::NotAuthenticated,
        });
        assert_eq!(out[0].text(envelope::RESULT), Some("NOERR"));
        assert_eq!(
            out[0].record("pname").and_then(|p| p.text("name")),
            Some("")
        );
    }

    #[test]
    fn a_reply_carries_the_recipients_own_request_number() {
        let mut parked = Parked::new();
        parked.park(GET_FOLLOW_LIST, 41);
        assert_eq!(
            pes2021().correlation(&parked, &Message::FollowList(vec![])),
            41
        );
        assert_eq!(
            pes2021().correlation(&parked, &Message::FollowsUpdated),
            UNCORRELATED
        );
    }
}
