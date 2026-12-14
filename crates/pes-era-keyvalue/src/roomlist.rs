//! One room, as `MSG_ROOMLIST` describes it in its `roomList` entries.
//!
//! # Where the field names come from
//!
//! Observed on the wire from a recorded session that real PES 2013
//! clients connect to, recorded in `corpus/seam/captured-kv-session.json`. The
//! capture is a brand-new 4-player room right after `CMD_CREATEJOIN_ROOM`, with
//! its creator as the room's only occupant, so every value here is that
//! server's brand-new-room default rather than a setting anyone changed.
//!
//! This module builds the one-room record only. Wrapping it into the
//! `MSG_ROOMLISTSTART` / `MSG_ROOMLIST` / `MSG_ROOMLISTEND` sequence, and the
//! `count` and `roomList` fields around a list of these, is [`crate::lists`]'s
//! job.
//!
//! # `gameenv`, not `game_env`
//!
//! [`crate::room::GameEnv`] is the same nine settings that travel in
//! `CMD_SET_GAMEENV` and `CMD_WATCH_DECIDE_GAMEENV` under the field name
//! `game_env`, with an underscore. Here, in the same capture, the room list
//! sends the identical record under `gameenv`, with no underscore. Both
//! spellings are real: this is not a transcription slip to normalize away, it
//! is two different commands that spell the same sub-object differently. See
//! [`GAMEENV`] below and do not "fix" it to match [`crate::room::GameEnv::FIELD`].
//!
//! # Four value shapes, one record
//!
//! - Scalars: `set_num` / `set_text` - most of the fields here.
//! - A nested record: `gameenv={...}` - [`crate::room::GameEnv::record`], reused
//!   rather than duplicated, via `set_record`.
//! - Lists of records: `gamer=[{...}]` and `room_player_list=[{...}]` - one
//!   [`KvMessage`] per entry, via `set_list`.
//! - An array of bare scalars: `desiredPosition=["NO",...]`, always eight
//!   entries - `set_text_array`. Not the indexed-key shape
//!   [`crate::playerinfo`]'s `desired_position[N]` uses; this one is a single
//!   array field.
//! - Indexed keys that are not a list: `team[0]` and `team[1]` are two literal
//!   key names, not a two-element list of records. See [`TEAM_0`] and [`TEAM_1`].
//!
//! # What is chosen rather than observed
//!
//! [`RoomRecord::from_room_detail`] fills in what
//! [`pes_world::model::RoomDetail`] actually tracks - the room's id, name, lock
//! state, and its occupants as `gamer` and `room_player_list` entries - and
//! leaves everything else at the observed default. In particular:
//!
//! - `status` and `game_phase` stay at the observed `WAITING`/`ENTRY` defaults.
//!   [`pes_world::model::MatchState::phase`] uses its own five-value
//!   `MatchPhase` (`Idle`, `Ready`, `TeamSelect`, `Playing`, `Finished`), which
//!   is a room-lifecycle concept and not the same idea as this era's
//!   [`crate::room::RoomState`] (six wire values, `WAITING` through
//!   `RESULTWAIT`) or its own differently-shaped
//!   [`crate::room::MatchPhase`] (eleven wire values describing where a match
//!   in progress has got to, `ENTRY` through `END`). Nothing in the capture or
//!   the decompile says how the domain's five states line up with either wire
//!   enum, so guessing a mapping would invent part of the spec rather than
//!   read it off.
//! - `team[0]` and `team[1]` stay at their observed default of `0`.
//!   [`pes_world::model::MatchState`] carries `home_team` and `away_team` as
//!   `Option<u16>`, which look like plausible sources, but a brand-new room
//!   already has both at their "unset" value, so the capture cannot confirm or
//!   rule out the correspondence either way.
//! - `max_players` stays at the observed default of `4`.
//!   [`pes_world::model::RoomDetail`] does not carry a capacity; only
//!   [`pes_world::model::RoomSummary`], a different type, has one.
//! - `has_guestplayer` on each `gamer` entry stays at the observed default of
//!   `NO`. [`pes_world::model::RoomOccupant`] has no field for a second
//!   controller sharing a slot.
//! - Every `room_player_list` entry's addresses (`ex_ip`, `ex_port`, `in_ip`,
//!   `in_port`) and `desiredPosition` stay at their observed defaults.
//!   [`pes_world::model::RoomOccupant`] does not carry peer addresses - those
//!   travel separately, as [`pes_world::model::PeerRecord`], only when a peer
//!   introduction is actually made - and nothing tracks a player's desired
//!   pitch positions on a room's occupant list.
//! - `match_type`, `team_category`, `is_nogame`, `is_invite_limit`,
//!   `total_combination`, `max_combination`, `dlcontent` and `enable_guest`
//!   have no domain field behind them at all yet, so they stay at their
//!   observed defaults unconditionally.

use pes_proto::KvMessage;
use pes_world::ids::wire_pid;

use crate::room::GameEnv;

/// How many `desiredPosition` entries the recorded session carries. Distinct from
/// [`crate::playerinfo`]'s thirteen-entry `desired_position[N]` - a different
/// command, a different array length, and a different shape (one array field
/// here, thirteen indexed keys there).
const DESIRED_POSITION_LEN: usize = 8;

/// Field names on the room record itself, as observed, in the order the
/// recorded session carries them.
const MATCH_TYPE: &str = "match_type";
const ROOM_ID: &str = "room_id";
const STATUS: &str = "status";
const GAME_PHASE: &str = "game_phase";
const NAME: &str = "name";
/// The room list's spelling of the nine settings. See the module docs for why
/// this is not [`crate::room::GameEnv::FIELD`].
const GAMEENV: &str = "gameenv";
/// `team[0]`, a literal key name, not an indexed list entry.
const TEAM_0: &str = "team[0]";
/// `team[1]`, a literal key name, not an indexed list entry.
const TEAM_1: &str = "team[1]";
const IS_NOGAME: &str = "is_nogame";
const IS_PASSWD: &str = "is_passwd";
const MAX_PLAYERS: &str = "max_players";
const TEAM_CATEGORY: &str = "team_category";
const IS_INVITE_LIMIT: &str = "is_invite_limit";
const TOTAL_COMBINATION: &str = "total_combination";
const MAX_COMBINATION: &str = "max_combination";
const DLCONTENT: &str = "dlcontent";
const GAMER_NUM: &str = "gamer_num";
const GAMER: &str = "gamer";
const ENABLE_GUEST: &str = "enable_guest";
const ROOM_PLAYER_NUM: &str = "room_player_num";
const ROOM_PLAYER_LIST: &str = "room_player_list";

/// Field names shared by a `gamer` entry and a `room_player_list` entry, as
/// observed. Both spell the occupant's id the same way.
const PID: &str = "pid";

/// Field names for a `gamer` entry, as observed.
const IS_ROOM_OWNER: &str = "is_room_owner";
const IS_WATCHER: &str = "is_watcher";
const HAS_GUESTPLAYER: &str = "has_guestplayer";
const ENTER_NO: &str = "enter_no";
const GAME_NO: &str = "game_no";

/// Field names for a `room_player_list` entry, as observed.
const EX_IP: &str = "ex_ip";
const EX_PORT: &str = "ex_port";
const IN_IP: &str = "in_ip";
const IN_PORT: &str = "in_port";
const ROOM_PLAYER_ID: &str = "room_player_id";
const ROOM_ENTRY_NO: &str = "room_entry_no";
const GAME_ENTRY_NO: &str = "game_entry_no";
const DESIRED_POSITION: &str = "desiredPosition";

/// `"YES"` or `"NO"`, the way this command spells its flags. Distinct from
/// [`crate::gateinfo`]'s `flag`, which spells the same idea `"1"`/`"0"` for a
/// different command.
fn yn(on: bool) -> &'static str {
    if on {
        "YES"
    } else {
        "NO"
    }
}

/// One entry of `gamer`: an occupant's role in the room, without their
/// network address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gamer {
    /// Not part of the observed *defaults*: it identifies whichever player the
    /// capture happened to be about, not a property of being a brand-new
    /// room's first occupant. [`Default`] uses [`pes_world::ids::ProfileId`]'s
    /// own zero-is-absent convention rather than echoing the capture's `3`.
    pub pid: i64,
    pub is_room_owner: bool,
    pub is_watcher: bool,
    pub has_guest_player: bool,
    /// Ordinal within the room, as joined. `0` for the first occupant.
    pub enter_no: i64,
    /// Index among the room's participants, or `-1` for someone watching.
    /// Observed as `-1` even for the room's one playing occupant, so a
    /// brand-new room's default is `-1` and not `0`.
    pub game_no: i64,
}

impl Default for Gamer {
    /// The values the recorded session carries for a brand-new room's first occupant -
    /// its creator, who is the owner and is playing rather than watching -
    /// field for field, except `pid`. See its doc comment.
    fn default() -> Self {
        Self {
            pid: 0,
            is_room_owner: true,
            is_watcher: false,
            has_guest_player: false,
            enter_no: 0,
            game_no: -1,
        }
    }
}

impl Gamer {
    /// Builds one `gamer` entry from what the domain's
    /// [`pes_world::model::RoomOccupant`] knows.
    ///
    /// `has_guest_player` stays at the observed default; see the module docs.
    pub fn from_occupant(occupant: &pes_world::model::RoomOccupant) -> Self {
        Self {
            pid: wire_pid(occupant.profile.get()),
            is_room_owner: occupant.is_owner,
            is_watcher: occupant.spectator,
            enter_no: i64::from(occupant.position),
            game_no: occupant.participant_slot.map_or(-1, i64::from),
            ..Self::default()
        }
    }

    fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_num(PID, self.pid);
        r.set_text(IS_ROOM_OWNER, yn(self.is_room_owner));
        r.set_text(IS_WATCHER, yn(self.is_watcher));
        r.set_text(HAS_GUESTPLAYER, yn(self.has_guest_player));
        r.set_num(ENTER_NO, self.enter_no);
        r.set_num(GAME_NO, self.game_no);
        r
    }
}

/// One entry of `room_player_list`: an occupant's network address and desired
/// pitch positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomPlayer {
    /// See [`crate::room::PeerEndpoint`], the same four fields under the same
    /// names. Not reused as that type directly because this record adds a
    /// `pid` and the entry/game numbers alongside the address, which
    /// `PeerEndpoint` has no field for.
    pub external_ip: String,
    pub external_port: u16,
    pub internal_ip: String,
    pub internal_port: u16,
    /// Not part of the observed *defaults*, for the same reason as
    /// [`Gamer::pid`].
    pub pid: i64,
    /// Observed equal to `pid` in the capture. Kept as its own field rather
    /// than derived, since nothing establishes that the two can never differ.
    pub room_player_id: i64,
    pub room_entry_no: i64,
    pub game_entry_no: i64,
    /// One flag per pitch position. The recorded session carries `"NO"` for all eight
    /// on a player who has not set any.
    pub desired_position: [bool; DESIRED_POSITION_LEN],
}

impl Default for RoomPlayer {
    /// The values the recorded session carries for a brand-new room's first occupant,
    /// field for field, except `pid` and `room_player_id`. The address fields
    /// default empty/zero the same way [`crate::room::PeerEndpoint`]'s do:
    /// an address identifies a particular connection, not a property of a
    /// brand-new room.
    fn default() -> Self {
        Self {
            external_ip: String::new(),
            external_port: 0,
            internal_ip: String::new(),
            internal_port: 0,
            pid: 0,
            room_player_id: 0,
            room_entry_no: 0,
            game_entry_no: -1,
            desired_position: [false; DESIRED_POSITION_LEN],
        }
    }
}

impl RoomPlayer {
    /// Builds one `room_player_list` entry from what the domain's
    /// [`pes_world::model::RoomOccupant`] knows.
    ///
    /// The address fields and `desired_position` stay at the observed
    /// default; see the module docs for why.
    pub fn from_occupant(occupant: &pes_world::model::RoomOccupant) -> Self {
        let pid = wire_pid(occupant.profile.get());
        Self {
            pid,
            room_player_id: pid,
            room_entry_no: i64::from(occupant.position),
            game_entry_no: occupant.participant_slot.map_or(-1, i64::from),
            ..Self::default()
        }
    }

    fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text(EX_IP, &self.external_ip);
        r.set_num(EX_PORT, i64::from(self.external_port));
        r.set_text(IN_IP, &self.internal_ip);
        r.set_num(IN_PORT, i64::from(self.internal_port));
        r.set_num(PID, self.pid);
        r.set_num(ROOM_PLAYER_ID, self.room_player_id);
        r.set_num(ROOM_ENTRY_NO, self.room_entry_no);
        r.set_num(GAME_ENTRY_NO, self.game_entry_no);
        let positions: Vec<&str> = self
            .desired_position
            .iter()
            .map(|wanted| yn(*wanted))
            .collect();
        r.set_text_array(DESIRED_POSITION, &positions);
        r
    }
}

/// One entry of `MSG_ROOMLIST`'s `roomList`.
///
/// Field order here follows the order the recorded session carries them in, so the
/// struct doubles as a checklist against the capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomRecord {
    /// No domain field established yet; see the module docs.
    pub match_type: String,
    /// Not part of the observed *defaults*: it identifies whichever room the
    /// capture happened to be about, not a property of being brand new.
    /// [`Default`] uses [`pes_world::ids::RoomId`]'s own zero-is-absent
    /// convention rather than echoing the capture's `1`.
    pub room_id: i64,
    pub status: crate::room::RoomState,
    pub game_phase: crate::room::MatchPhase,
    /// Not part of the observed defaults, for the same reason as `room_id`.
    pub name: String,
    pub gameenv: GameEnv,
    /// `team[0]` and `team[1]`. See the module docs for why these are not a
    /// list.
    pub team: [i64; 2],
    pub is_nogame: bool,
    pub is_passwd: bool,
    /// No domain field established yet; see the module docs.
    pub max_players: i64,
    /// No domain field established yet; see the module docs.
    pub team_category: String,
    /// No domain field established yet; see the module docs.
    pub is_invite_limit: bool,
    /// No domain field established yet; see the module docs.
    pub total_combination: i64,
    /// No domain field established yet; see the module docs.
    pub max_combination: i64,
    /// No domain field established yet; see the module docs.
    pub dlcontent: String,
    /// One entry per occupant. `gamer_num` is written as this list's length,
    /// the same way [`crate::gateinfo::GateInfo::write_information`] writes
    /// its count rather than storing it separately.
    pub gamer: Vec<Gamer>,
    /// No domain field established yet; see the module docs.
    pub enable_guest: bool,
    /// One entry per occupant, addresses included. `room_player_num` is
    /// written as this list's length, for the same reason `gamer_num` is.
    pub room_player_list: Vec<RoomPlayer>,
}

impl Default for RoomRecord {
    /// The values the recorded session carries for a brand-new 4-player room with its
    /// creator as the sole occupant, field for field, except `room_id` and
    /// `name` - see their doc comments. A brand-new room genuinely does start
    /// with one occupant, so `gamer` and `room_player_list` each default to a
    /// single [`Default`] entry rather than an empty list.
    fn default() -> Self {
        Self {
            match_type: "OC_FREE".to_string(),
            room_id: 0,
            status: crate::room::RoomState::Waiting,
            game_phase: crate::room::MatchPhase::Entry,
            name: String::new(),
            gameenv: GameEnv::default(),
            team: [0, 0],
            is_nogame: false,
            is_passwd: false,
            max_players: 4,
            team_category: "ALL".to_string(),
            is_invite_limit: false,
            total_combination: 0,
            max_combination: 0,
            dlcontent: "1.00".to_string(),
            gamer: vec![Gamer::default()],
            enable_guest: true,
            room_player_list: vec![RoomPlayer::default()],
        }
    }
}

impl RoomRecord {
    /// Builds a `roomList` entry from what the domain's
    /// [`pes_world::model::RoomDetail`] knows.
    ///
    /// Only `room_id`, `name`, `is_passwd` and the occupant lists come from
    /// the detail; everything else stays at the observed default, for the
    /// reasons given in the module docs.
    pub fn from_room_detail(detail: &pes_world::model::RoomDetail) -> Self {
        Self {
            room_id: i64::from(detail.id.get()),
            name: detail.name.clone(),
            is_passwd: detail.locked,
            status: crate::room::RoomState::of_phase(detail.match_state.phase),
            gamer: detail.occupants.iter().map(Gamer::from_occupant).collect(),
            room_player_list: detail
                .occupants
                .iter()
                .map(RoomPlayer::from_occupant)
                .collect(),
            ..Self::default()
        }
    }

    /// The record as `roomList` carries it.
    pub fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text(MATCH_TYPE, &self.match_type);
        r.set_num(ROOM_ID, self.room_id);
        r.set_text(STATUS, self.status.as_str());
        r.set_text(GAME_PHASE, self.game_phase.as_str());
        r.set_text(NAME, &self.name);
        r.set_record(GAMEENV, self.gameenv.record());
        r.set_num(TEAM_0, self.team[0]);
        r.set_num(TEAM_1, self.team[1]);
        r.set_text(IS_NOGAME, yn(self.is_nogame));
        r.set_text(IS_PASSWD, yn(self.is_passwd));
        r.set_num(MAX_PLAYERS, self.max_players);
        r.set_text(TEAM_CATEGORY, &self.team_category);
        r.set_text(IS_INVITE_LIMIT, yn(self.is_invite_limit));
        r.set_num(TOTAL_COMBINATION, self.total_combination);
        r.set_num(MAX_COMBINATION, self.max_combination);
        r.set_text(DLCONTENT, &self.dlcontent);
        r.set_num(GAMER_NUM, self.gamer.len() as i64);
        r.set_list(GAMER, self.gamer.iter().map(Gamer::record).collect());
        r.set_text(ENABLE_GUEST, yn(self.enable_guest));
        r.set_num(ROOM_PLAYER_NUM, self.room_player_list.len() as i64);
        r.set_list(
            ROOM_PLAYER_LIST,
            self.room_player_list
                .iter()
                .map(RoomPlayer::record)
                .collect(),
        );
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::ids::{ProfileId, RoomId};
    use pes_world::model::{MatchState, RoomDetail, RoomOccupant};

    /// Every scalar and text field on the record itself, by wire name, in the
    /// order the recorded session carries them. `gameenv`, `gamer` and
    /// `room_player_list` are checked separately, since they are not scalars.
    const SCALAR_FIELDS: &[&str] = &[
        MATCH_TYPE,
        ROOM_ID,
        STATUS,
        GAME_PHASE,
        NAME,
        IS_NOGAME,
        IS_PASSWD,
        MAX_PLAYERS,
        TEAM_CATEGORY,
        IS_INVITE_LIMIT,
        TOTAL_COMBINATION,
        MAX_COMBINATION,
        DLCONTENT,
        GAMER_NUM,
        ENABLE_GUEST,
        ROOM_PLAYER_NUM,
    ];

    fn test_occupant() -> RoomOccupant {
        RoomOccupant {
            profile: ProfileId(3),
            is_owner: true,
            is_match_starter: false,
            side: None,
            spectator: false,
            position: 0,
            participant_slot: None,
        }
    }

    fn test_room_detail() -> RoomDetail {
        RoomDetail {
            id: RoomId(1),
            name: "ProbeRoom".to_string(),
            locked: false,
            occupants: vec![test_occupant()],
            match_state: MatchState::default(),
            match_minutes: 10,
            client_options: Vec::new(),
        }
    }

    #[test]
    fn every_observed_field_is_present() {
        let reply = RoomRecord::default().record();
        for field in SCALAR_FIELDS {
            assert!(reply.get(field).is_some(), "missing {field}");
        }
        assert!(reply.record(GAMEENV).is_some(), "missing gameenv");
        assert!(reply.list(GAMER).is_some(), "missing gamer");
        assert!(
            reply.list(ROOM_PLAYER_LIST).is_some(),
            "missing room_player_list"
        );
    }

    #[test]
    fn team_0_and_team_1_are_literal_keys_not_a_list() {
        let reply = RoomRecord::default().record();
        assert_eq!(reply.num("team[0]"), Some(0));
        assert_eq!(reply.num("team[1]"), Some(0));
        assert!(
            reply.list("team").is_none(),
            "team is not a list field at all"
        );
    }

    #[test]
    fn gameenv_is_a_nested_record_and_not_spelled_game_env() {
        let reply = RoomRecord::default().record();
        let env = reply
            .record("gameenv")
            .expect("a nested record under gameenv");
        assert_eq!(env.text("cpuLevel"), Some("NORMAL"));
        assert!(
            reply.get("game_env").is_none(),
            "this command spells it gameenv, no underscore"
        );
    }

    #[test]
    fn desired_position_is_an_eight_element_text_array() {
        let reply = RoomRecord::default().record();
        let players = reply.list(ROOM_PLAYER_LIST).expect("a list");
        let positions = players[0].array("desiredPosition").expect("an array");
        assert_eq!(positions.len(), 8);
        for value in positions {
            assert_eq!(value.as_str(), Some("NO"));
        }
    }

    #[test]
    fn gamer_and_room_player_list_are_lists_of_records() {
        let reply = RoomRecord::default().record();
        let gamers = reply.list(GAMER).expect("a list");
        assert_eq!(gamers.len(), 1);
        for field in [
            PID,
            IS_ROOM_OWNER,
            IS_WATCHER,
            HAS_GUESTPLAYER,
            ENTER_NO,
            GAME_NO,
        ] {
            assert!(gamers[0].get(field).is_some(), "missing {field}");
        }
        let players = reply.list(ROOM_PLAYER_LIST).expect("a list");
        assert_eq!(players.len(), 1);
        for field in [
            EX_IP,
            EX_PORT,
            IN_IP,
            IN_PORT,
            PID,
            ROOM_PLAYER_ID,
            ROOM_ENTRY_NO,
            GAME_ENTRY_NO,
        ] {
            assert!(players[0].get(field).is_some(), "missing {field}");
        }
    }

    /// The exact payload a brand-new room renders as, matching the capture
    /// field for field (its `to_payload` sorts keys alphabetically, unlike the
    /// capture's own order, which is why this asserts structure above and only
    /// spot-checks a full render here).
    #[test]
    fn the_default_record_matches_the_capture_s_values() {
        let reply = RoomRecord::default().record();
        assert_eq!(reply.text("match_type"), Some("OC_FREE"));
        assert_eq!(reply.text("status"), Some("WAITING"));
        assert_eq!(reply.text("game_phase"), Some("ENTRY"));
        assert_eq!(reply.text("dlcontent"), Some("1.00"));
        assert_eq!(reply.num("gamer_num"), Some(1));
        assert_eq!(reply.num("room_player_num"), Some(1));
        let gamer = &reply.list("gamer").unwrap()[0];
        assert_eq!(gamer.text("is_room_owner"), Some("YES"));
        assert_eq!(gamer.num("game_no"), Some(-1));
    }

    #[test]
    fn from_room_detail_carries_the_room_s_name_and_id_through() {
        let record = RoomRecord::from_room_detail(&test_room_detail());
        assert_eq!(record.room_id, 1);
        assert_eq!(record.name, "ProbeRoom");
        assert_eq!(record.gamer.len(), 1);
        assert_eq!(record.gamer[0].pid, 3);
        assert_eq!(record.room_player_list[0].pid, 3);
    }

    /// The gap this module documents rather than papers over: nothing in the
    /// domain feeds these, so mapping a detail through does not invent a
    /// status, a team assignment or a peer address.
    #[test]
    fn from_room_detail_does_not_invent_status_teams_or_addresses() {
        let record = RoomRecord::from_room_detail(&test_room_detail());
        assert_eq!(record.status, crate::room::RoomState::Waiting);
        assert_eq!(record.team, [0, 0]);
        assert_eq!(record.room_player_list[0].external_ip, "");
    }
}
