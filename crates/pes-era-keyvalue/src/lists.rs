//! How this era sends a list: four frames, not one.
//!
//! Every list command in the captured session answers the same way. The request
//! is acknowledged under its own name, then a start marker, then one frame
//! carrying the data, then an end marker. All four are stamped with the
//! request's `rqid`, so a client correlates the whole run to the request it sent.
//!
//! ```text
//! MSG_REQROOMLIST        -> MSG_REQROOMLIST
//!                           MSG_ROOMLISTSTART
//!                           MSG_ROOMLIST          count, roomList
//!                           MSG_ROOMLISTEND
//! ```
//!
//! This is the same begin/record/end shape the fixed-binary era uses for its
//! peer address run, which is worth noting: the two eras look nothing alike on
//! the wire and are the same protocol underneath.
//!
//! # Why the names are a table and not a rule
//!
//! They are almost regular and not quite. The block player list's data frame is
//! `MSG_BLOCKPLAYERLISTDATA` while the other two drop the suffix and reuse the
//! list's own name. The room member list ends with `MSG_RMEMBEREND`, not
//! `MSG_RMEMBERLISTEND` like the pattern would give. Deriving these from the
//! request name would produce three plausible wrong answers, and a client that
//! never sees the end marker it is waiting for hangs without saying why.
//!
//! # What the data frame does when the list is empty
//!
//! It is still sent, carrying a zero count and an empty array. The start and end
//! markers are still sent around it. A client that reads a count before looping
//! wants to read zero rather than find the field missing, and the same reasoning
//! the server list already follows applies to each of these.

use pes_proto::KvMessage;

use crate::envelope::{self, ResultCode};

/// The four frame names one list command produces.
///
/// `request` is the acknowledgement, which repeats the command's own name; it is
/// held here anyway so the table reads as the whole sequence rather than as three
/// names plus an implicit one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListFrames {
    pub request: &'static str,
    pub start: &'static str,
    pub data: &'static str,
    pub end: &'static str,
    /// Field holding how many entries follow.
    pub count: &'static str,
    /// Field holding the entries.
    pub entries: &'static str,
}

/// The room list, sent on the menu, lobby and free-draft lobby services.
pub const ROOM_LIST: ListFrames = ListFrames {
    request: "MSG_REQROOMLIST",
    start: "MSG_ROOMLISTSTART",
    data: "MSG_ROOMLIST",
    end: "MSG_ROOMLISTEND",
    count: "count",
    // Unresolved, and the one name here still taken from the recorded session alone:
    // `roomList` is nowhere in a dump of the running client, so the client does
    // not read it under this name. No candidate in the image is close enough to
    // swap in - `lobby_list[` is the nearest and its fields are a block's, not
    // a room's - and guessing would replace a known-wrong name with an
    // unknown-wrong one. Reading the parser settles it.
    entries: "roomList",
};

/// Everyone in the block a player has joined.
pub const BLOCK_PLAYER_LIST: ListFrames = ListFrames {
    request: "MSG_REQBLOCKPLAYERLIST",
    // The one data frame that keeps a suffix. See the module docs.
    data: "MSG_BLOCKPLAYERLISTDATA",
    start: "MSG_BLOCKPLAYERLISTSTART",
    end: "MSG_BLOCKPLAYERLISTEND",
    // **Read from the client's own literals**, in a dump of the running process.
    // It knows `blockplayer_list[` and no bare `blockplayer_list`, with
    // `blockplayer_list_num` beside it in the same string pool. This project sent
    // `block_player_num` and a nested `block_player_list`, taken from a
    // recorded session, and the client has neither name anywhere in its image.
    count: "blockplayer_list_num",
    entries: "blockplayer_list",
};

/// Everyone in the room, with the addresses they can be reached on.
pub const ROOM_MEMBER_LIST: ListFrames = ListFrames {
    request: "MSG_REQRMEMBERLIST",
    start: "MSG_RMEMBERLISTSTART",
    data: "MSG_RMEMBERLIST",
    // Not `MSG_RMEMBERLISTEND`. See the module docs.
    end: "MSG_RMEMBEREND",
    // `list` and `count` were the recorded session's names. `list` is nowhere in the
    // client's image; `roomplayer_list[` is, with `roomplayer_list_num` and the
    // fields this list carries - `pid`, `ntl_nat_type`, `host_addr`,
    // `reflexive_addr`, which is a room member and its addresses exactly.
    //
    // The names are read, and the client's own REQWATCHL descriptor for
    // CMD_REQWATCHL_ROOMPLAYERLIST names `roomplayer_list` and
    // `roomplayer_list_num` too (corpus/pes2013/reference/command-kinds.txt).
    count: "roomplayer_list_num",
    entries: "roomplayer_list",
};

/// Every list command, for a lookup by request name.
pub const LISTS: &[ListFrames] = &[ROOM_LIST, BLOCK_PLAYER_LIST, ROOM_MEMBER_LIST];

/// The list a command asks for, or `None` if it is not a list command.
pub fn list_for(command: &str) -> Option<ListFrames> {
    LISTS.iter().copied().find(|l| l.request == command)
}

impl ListFrames {
    /// The three frames that follow the acknowledgement.
    ///
    /// The acknowledgement itself is what
    /// [`ContextHandler::answer`](crate::service::ContextHandler::answer)
    /// returns; these are its
    /// [`follow_up`](crate::service::ContextHandler::follow_up).
    pub fn frames(&self, request: &KvMessage, entries: Vec<KvMessage>) -> Vec<KvMessage> {
        let mut data = self.marker(request, self.data);
        data.set_num(self.count, entries.len() as i64);
        // Always a nested literal. `<entries>[` in the client's image is the
        // path its getters build to index into the list, and its record builder
        // (`FUN_00ce4610`) rejects any key followed by `[`: one indexed key
        // loses the whole message, `rqid` included.
        data.set_list(self.entries, entries);
        vec![
            self.marker(request, self.start),
            data,
            self.marker(request, self.end),
        ]
    }

    /// One frame carrying nothing but its name, the result and the request's
    /// number.
    fn marker(&self, request: &KvMessage, name: &str) -> KvMessage {
        let mut frame = envelope::reply_to(request, ResultCode::NoErr);
        frame.set_text(envelope::MSG, name);
        frame
    }
}

/// One entry in the block player list.
///
/// Everyone currently in the same block, which is this era's lobby. Observed
/// fields, in the order the recorded session carries them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockPlayer {
    pub pid: i64,
    pub name: String,
    /// Wire spelling of the competitive band. Only the lowest is confirmed; see
    /// [`crate::playerinfo`] for why nothing derives the others.
    pub division: String,
    /// Room the player is in, or zero for nobody. Zero rather than a missing
    /// field or a negative marker, which is what the recorded session carries for a player
    /// standing in the block.
    pub room_id: i64,
    pub point: i64,
    pub rating: i64,
    /// Matches played. Spelled `mcount` here and `match_num` in the player
    /// record; both are in the same capture, so neither is a typo.
    pub mcount: i64,
    pub win: i64,
    pub lose: i64,
    pub draw: i64,
    pub kind: String,
    pub lang: String,
    /// The three the client's own record reader asks for and this server never
    /// sent. `0x555720` in `corpus/pes2013/reference/codec-tables.txt` reads
    /// `skill_level`, `nickname_id`, `room_id`, `rating` and `is_restricted`, so
    /// three of its five fields were missing from every block player list.
    ///
    /// The names and types are read; the values are this project's own, because
    /// nothing establishes what Konami put in them. `skill_level` is an entry
    /// of the reader's table (`crate::pes2013_division`).
    pub skill_level: String,
    pub nickname_id: i64,
    /// Sent as the text `"0"` or `"1"`, like the other flags in this era.
    pub is_restricted: bool,
}

impl Default for BlockPlayer {
    fn default() -> Self {
        Self {
            pid: 0,
            name: String::new(),
            division: crate::playerinfo::DEFAULT_DIVISION.to_string(),
            room_id: 0,
            point: 0,
            rating: crate::playerinfo::DEFAULT_RATING,
            mcount: 0,
            win: 0,
            lose: 0,
            draw: 0,
            kind: crate::playerinfo::DEFAULT_KIND.to_string(),
            lang: crate::playerinfo::DEFAULT_LANG.to_string(),
            skill_level: crate::pes2013_division::DEFAULT_SKILL_LEVEL.to_string(),
            nickname_id: 0,
            is_restricted: false,
        }
    }
}

impl BlockPlayer {
    /// Field name of the single-record push. See [`Self::added`].
    pub const ADDED_FIELD: &'static str = "block_player";
    /// The frame a player joining a block draws on everyone else's connection.
    pub const ADDED: &'static str = "MSG_BLOCKPLAYERLISTADD";

    pub fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_num("pid", self.pid);
        r.set_text("name", &self.name);
        r.set_text("division", &self.division);
        r.set_num("room_id", self.room_id);
        r.set_num("point", self.point);
        r.set_num("rating", self.rating);
        r.set_num("mcount", self.mcount);
        r.set_num("win", self.win);
        r.set_num("lose", self.lose);
        r.set_num("draw", self.draw);
        r.set_text("kind", &self.kind);
        r.set_text("lang", &self.lang);
        r.set_text("skill_level", &self.skill_level);
        r.set_num("nickname_id", self.nickname_id);
        r.set_text("is_restricted", if self.is_restricted { "1" } else { "0" });
        r
    }

    /// The unsolicited frame telling a connection somebody joined its block.
    ///
    /// One record and not a list, under its own field name. Confirmed by
    /// watching a second connection join: the first received this without having
    /// sent anything. Its `rqid` is zero because nothing asked for it.
    pub fn added(&self) -> KvMessage {
        let mut frame = KvMessage::new();
        frame.set_num(envelope::RQID, crate::room::UNSOLICITED_RQID);
        frame.set_text(envelope::MSG, Self::ADDED);
        frame.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
        frame.set_record(Self::ADDED_FIELD, self.record());
        frame
    }
}

/// How many entries `desiredPosition` holds in a room member record.
///
/// Eight here. The player record's `desired_position[N]` keys run to thirteen,
/// and the two are different fields with different lengths despite the similar
/// name, so neither length is derived from the other.
pub const DESIRED_POSITION_LEN: usize = 8;

/// One entry in the room member list.
///
/// The only reply in this era that carries addresses, which makes it this era's
/// counterpart to the fixed-binary peer address run. Both pairs are sent so a
/// client on the same network as its peer can use the internal one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomMember {
    pub external_ip: String,
    pub external_port: i64,
    pub internal_ip: String,
    pub internal_port: i64,
    pub pid: i64,
    /// The same player under a second name. Spelled `room_pid` here and
    /// `room_player_id` in the room record's own member list; both appear in the
    /// same capture.
    pub room_pid: i64,
    /// Slot in the room, counting from zero.
    pub room_entry_no: i64,
    /// Slot in the match, or -1 for somebody who is not playing. Negative rather
    /// than absent, which is what the recorded session carries for a player who has not
    /// entered the game.
    pub game_entry_no: i64,
    pub desired_position: [&'static str; DESIRED_POSITION_LEN],
}

impl Default for RoomMember {
    fn default() -> Self {
        Self {
            external_ip: String::new(),
            external_port: 0,
            internal_ip: String::new(),
            internal_port: 0,
            pid: 0,
            room_pid: 0,
            room_entry_no: 0,
            game_entry_no: NOT_ENTERED,
            desired_position: ["NO"; DESIRED_POSITION_LEN],
        }
    }
}

/// What a slot holds when nobody has taken it.
pub const NOT_ENTERED: i64 = -1;

impl RoomMember {
    pub fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text("ex_ip", &self.external_ip);
        r.set_num("ex_port", self.external_port);
        r.set_text("in_ip", &self.internal_ip);
        r.set_num("in_port", self.internal_port);
        r.set_num("pid", self.pid);
        r.set_num("room_pid", self.room_pid);
        r.set_num("room_entry_no", self.room_entry_no);
        r.set_num("game_entry_no", self.game_entry_no);
        r.set_text_array("desiredPosition", &self.desired_position);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 13);
        m.set_text(envelope::MSG, command);
        m
    }

    /// The names are the point. A client waiting for `MSG_RMEMBEREND` and sent
    /// `MSG_RMEMBERLISTEND` waits forever, and nothing on either side reports it.
    #[test]
    fn the_frame_names_are_the_ones_the_recorded_session_sends() {
        assert_eq!(ROOM_LIST.end, "MSG_ROOMLISTEND");
        assert_eq!(
            ROOM_MEMBER_LIST.end, "MSG_RMEMBEREND",
            "not MSG_RMEMBERLISTEND"
        );
        assert_eq!(BLOCK_PLAYER_LIST.data, "MSG_BLOCKPLAYERLISTDATA");
        assert_eq!(ROOM_LIST.data, "MSG_ROOMLIST", "no DATA suffix on this one");
        assert_eq!(ROOM_MEMBER_LIST.data, "MSG_RMEMBERLIST");
    }

    #[test]
    fn a_list_answers_with_a_start_a_body_and_an_end() {
        let frames = ROOM_LIST.frames(&request(ROOM_LIST.request), Vec::new());
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].command(), Some("MSG_ROOMLISTSTART"));
        assert_eq!(frames[1].command(), Some("MSG_ROOMLIST"));
        assert_eq!(frames[2].command(), Some("MSG_ROOMLISTEND"));
    }

    /// Every frame carries the request's number, so the client can tell which of
    /// its outstanding requests the run belongs to.
    #[test]
    fn every_frame_carries_the_requests_number() {
        for list in LISTS {
            for frame in list.frames(&request(list.request), Vec::new()) {
                assert_eq!(frame.num(envelope::RQID), Some(13), "{}", list.request);
                assert_eq!(
                    frame.text(envelope::RESULT),
                    Some("NOERR"),
                    "{}",
                    list.request
                );
            }
        }
    }

    /// An empty list still sends its data frame with a zero count. A client that
    /// reads the count before looping wants to read zero.
    ///
    /// And an empty list beside it, `[]`, which the client parses and a
    /// missing key would leave it to default.
    #[test]
    fn an_empty_list_still_sends_a_count() {
        for list in LISTS {
            let frames = list.frames(&request(list.request), Vec::new());
            assert_eq!(frames[1].num(list.count), Some(0), "{}", list.request);
            assert_eq!(
                frames[1].list(list.entries).map(<[_]>::len),
                Some(0),
                "{}",
                list.request
            );
        }
    }

    #[test]
    fn the_count_matches_the_entries() {
        let mut entry = KvMessage::new();
        entry.set_num("pid", 3);
        let frames = BLOCK_PLAYER_LIST.frames(
            &request(BLOCK_PLAYER_LIST.request),
            vec![entry.clone(), entry],
        );
        assert_eq!(frames[1].num("blockplayer_list_num"), Some(2));
        let payload = frames[1].to_payload();
        assert!(
            payload.contains("blockplayer_list=[{pid=3},{pid=3}]"),
            "{payload}"
        );
        assert!(
            !payload.contains("blockplayer_list["),
            "never an indexed key: {payload}"
        );
    }

    /// Every field the recorded session carries, spelled as it sends them. `mcount` and
    /// `room_pid` in particular: the same ideas appear elsewhere in the capture
    /// under `match_num` and `room_player_id`, and normalising either would send
    /// a field the client does not read.
    #[test]
    fn the_two_entry_records_carry_the_observed_fields() {
        let block = BlockPlayer::default().record().to_payload();
        for field in [
            "pid=",
            "name=",
            "division=",
            "room_id=",
            "point=",
            "rating=",
            "mcount=",
            "win=",
            "lose=",
            "draw=",
            "kind=",
            "lang=",
        ] {
            assert!(block.contains(field), "{field} missing from {block}");
        }

        let member = RoomMember::default().record();
        for field in [
            "ex_ip",
            "ex_port",
            "in_ip",
            "in_port",
            "pid",
            "room_pid",
            "room_entry_no",
            "game_entry_no",
        ] {
            assert!(member.get(field).is_some(), "{field} missing");
        }
        assert_eq!(
            member.array("desiredPosition").map(<[_]>::len),
            Some(DESIRED_POSITION_LEN),
            "eight here, thirteen in the player record",
        );
    }

    /// A player who has not entered the match holds -1, which is what the
    /// reference sends. Zero would read as the first slot.
    #[test]
    fn an_unentered_slot_is_negative_rather_than_zero() {
        assert_eq!(
            RoomMember::default().record().num("game_entry_no"),
            Some(-1)
        );
    }

    /// The join push carries one record under its own field name, not a list,
    /// and nothing asked for it so its number is zero.
    #[test]
    fn a_block_join_pushes_one_record_with_no_correlation() {
        let frame = BlockPlayer {
            pid: 4,
            ..Default::default()
        }
        .added();
        assert_eq!(frame.command(), Some("MSG_BLOCKPLAYERLISTADD"));
        assert_eq!(frame.num(envelope::RQID), Some(0));
        assert!(frame.list("block_player").is_none(), "a record, not a list");
        assert_eq!(
            frame.record("block_player").and_then(|r| r.num("pid")),
            Some(4)
        );
    }

    #[test]
    fn only_the_three_list_commands_are_claimed() {
        for list in LISTS {
            assert_eq!(list_for(list.request), Some(*list));
        }
        assert_eq!(list_for("CMD_GET_BLOCKLIST"), None, "answered in one frame");
        assert_eq!(list_for("MSG_ROOMLIST"), None, "a reply, not a request");
    }
}
