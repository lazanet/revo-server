//! The frames a room pushes to everyone watching it.
//!
//! Four payloads, all observed on a recorded session. Three of them go out
//! unsolicited after somebody acts, and two of those also answer the watch that
//! armed them. That difference is the point of this module: a watch in this era
//! is not one shape used two ways, it is one payload sent under two different
//! correlations, and getting the correlation wrong on a push makes the client
//! read it as the answer to a request it is still waiting on.
//!
//! ```text
//! CMD_ENTRY_GAME -> CMD_ENTRY_GAME                    the acknowledgement
//!                   CMD_WATCH_ENTRY_GAME              who holds which slot
//!                   CMD_WATCH_DECIDE_GAMEPLAYER       the roster and its video modes
//!                   CMD_WATCH_DECIDE_GAMEPLAYERENV    which side each player is on
//! ```
//!
//! # Empty slots are negative, not absent
//!
//! A room reports every slot it has, including the ones nobody holds, and marks
//! those with `-1`. The count is the room's capacity rather than its occupancy,
//! so a four-player room with one occupant sends four entries. Sending only the
//! occupied ones would look like a smaller room, and zero would read as the first
//! slot rather than as nobody.
//!
//! # Two array shapes in one reply
//!
//! `CMD_WATCH_DECIDE_GAMEPLAYER` carries `pid` and `video` as arrays of bare
//! scalars, while `CMD_WATCH_ENTRY_GAME` carries the same roster as a list of
//! records. Both are in the same capture, describing the same four slots. Nothing
//! explains why the client wants it twice in two shapes; it does, so both are
//! sent.

use pes_proto::KvMessage;

use crate::envelope::{self, ResultCode};
use crate::room::{RoomState, Side, Video, UNSOLICITED_RQID};

/// The frame names.
pub const WATCH_ROOMSTATE: &str = "CMD_WATCH_ROOMSTATE";
pub const WATCH_ENTRY_GAME: &str = "CMD_WATCH_ENTRY_GAME";
pub const WATCH_DECIDE_GAMEPLAYER: &str = "CMD_WATCH_DECIDE_GAMEPLAYER";
pub const WATCH_DECIDE_GAMEPLAYERENV: &str = "CMD_WATCH_DECIDE_GAMEPLAYERENV";

/// What a slot holds when nobody is in it.
pub const EMPTY: i64 = -1;

/// Rooms in the capture hold four. Used only as the default, since a room
/// reports its own capacity.
pub const DEFAULT_SLOTS: usize = 4;

/// One slot in the room's entry roster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntrySlot {
    /// Who holds it, or [`EMPTY`].
    pub pid: i64,
    /// Its index in the room, counting from zero. Always present, even for a
    /// slot nobody holds, because the client reads the array positionally.
    pub entry_no: i64,
    /// Its index in the match, or [`EMPTY`] for a player who has not entered.
    pub game_no: i64,
}

/// Who holds which slot in the room, and which of them are in the match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryGame {
    pub slots: Vec<EntrySlot>,
}

impl Default for EntryGame {
    /// An empty room of the capture's size: every slot present, nobody in one.
    fn default() -> Self {
        Self {
            slots: (0..DEFAULT_SLOTS)
                .map(|i| EntrySlot {
                    pid: EMPTY,
                    entry_no: i as i64,
                    game_no: EMPTY,
                })
                .collect(),
        }
    }
}

impl EntryGame {
    /// A room of `capacity` slots, all empty.
    pub fn empty(capacity: usize) -> Self {
        Self {
            slots: (0..capacity)
                .map(|i| EntrySlot {
                    pid: EMPTY,
                    entry_no: i as i64,
                    game_no: EMPTY,
                })
                .collect(),
        }
    }

    /// Put a player in a slot, leaving the others as they are.
    ///
    /// Ignores a slot outside the room rather than growing it, because a roster
    /// longer than the room's capacity is a room the client cannot render.
    pub fn seat(&mut self, entry_no: usize, pid: i64) -> &mut Self {
        if let Some(slot) = self.slots.get_mut(entry_no) {
            slot.pid = pid;
        }
        self
    }

    /// Write the roster in the indexed spelling the client reads.
    ///
    /// **Read from the client's own literals**, in a dump of the running
    /// process. It knows `entrygame[` and never a bare `entrygame`, and the only
    /// fused suffix beside that literal is `].gameNum`. `entryNum` appears
    /// nowhere in the image at all, which fits what this code already said about
    /// the slot index: the client reads the array positionally, so the index
    /// carries `entry_no` and no field needs to.
    ///
    /// `pid` is a name the image does know, and it is written here because a
    /// roster without it names nobody. Unlike `gameNum` it was not found beside
    /// this list's literal, so it is inferred rather than read.
    pub fn write_into(&self, out: &mut KvMessage) {
        out.set_num("entry_count", self.slots.len() as i64);
        // A list of records; see `write_block_list` in menu.rs for why a
        // `name[i].field=` key is never an option in this era.
        let entries = self
            .slots
            .iter()
            .map(|slot| {
                let mut entry = KvMessage::new();
                entry.set_num("pid", slot.pid);
                entry.set_num("gameNum", slot.game_no);
                entry
            })
            .collect();
        out.set_list("entrygame", entries);
    }
}

/// The roster as the match sees it: who is playing and at what framerate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GamePlayers {
    pub status: RoomState,
    /// One per slot, [`EMPTY`] for an unfilled one. Sent as an array of bare
    /// numbers rather than as records.
    pub pids: Vec<i64>,
    /// One per slot, the same length as `pids`.
    pub video: Vec<Video>,
}

impl Default for GamePlayers {
    fn default() -> Self {
        Self {
            status: RoomState::Waiting,
            pids: vec![EMPTY; DEFAULT_SLOTS],
            video: vec![Video::Frame60; DEFAULT_SLOTS],
        }
    }
}

impl GamePlayers {
    /// How many slots hold a real player.
    ///
    /// Derived rather than stored, so the count cannot disagree with the array
    /// beside it. A client that trusted a stale count would read past the end of
    /// the roster it was sent.
    pub fn occupied(&self) -> i64 {
        self.pids.iter().filter(|p| **p != EMPTY).count() as i64
    }

    pub fn write_into(&self, out: &mut KvMessage) {
        out.set_text("status", self.status.as_str());
        out.set_num("player_count", self.occupied());
        out.set_num_array("pid", &self.pids);
        let video: Vec<&str> = self.video.iter().map(|v| v.as_str()).collect();
        out.set_text_array("video", &video);
    }
}

/// Which side one player is on, and whether they lead it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SideInfo {
    pub pid: i64,
    pub side: Side,
    /// The captain of that side. Sent as the text `"YES"` or `"NO"`.
    pub leader: bool,
}

impl SideInfo {
    fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_num("pid", self.pid);
        r.set_text("side", self.side.as_str());
        r.set_text("sideLeader", yes_no(self.leader));
        r
    }

    /// The whole `CMD_WATCH_DECIDE_GAMEPLAYERENV` payload.
    ///
    /// Only the players who have taken a side appear, which is why this list is
    /// shorter than the roster rather than carrying an empty marker per slot.
    pub fn write_all(sides: &[SideInfo], out: &mut KvMessage) {
        out.set_num("count", sides.len() as i64);
        out.set_list("sideinfo", sides.iter().map(SideInfo::record).collect());
    }
}

/// The room's own state, pushed whenever it changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomStateChange {
    /// What happened. Only `"StateChanged"` has been observed; it is a string
    /// rather than an enum because nothing establishes the rest of the set, and
    /// an enum with one value would claim otherwise.
    pub event: String,
    pub owner_pid: i64,
    pub state: RoomState,
}

impl Default for RoomStateChange {
    fn default() -> Self {
        Self {
            event: STATE_CHANGED.to_string(),
            owner_pid: EMPTY,
            state: RoomState::Waiting,
        }
    }
}

/// The one event name observed.
pub const STATE_CHANGED: &str = "StateChanged";

impl RoomStateChange {
    pub fn write_into(&self, out: &mut KvMessage) {
        out.set_text("event", &self.event);
        out.set_num("owner_pid", self.owner_pid);
        out.set_text("state", self.state.as_str());
    }
}

/// A frame nobody asked for, under `name`.
///
/// Its `rqid` is zero. A client matches replies to requests by that number, so a
/// push carrying a real one is read as the answer to whatever the client still
/// has outstanding, which is the failure this whole correlation scheme exists to
/// prevent.
pub fn push(name: &str) -> KvMessage {
    let mut frame = KvMessage::new();
    frame.set_num(envelope::RQID, UNSOLICITED_RQID);
    frame.set_text(envelope::MSG, name);
    frame.set_text(envelope::RESULT, ResultCode::NoErr.as_str());
    frame
}

/// The same payload as an answer to the watch that armed it.
///
/// Carries the request's number, because here it really is the answer to a
/// request. Two of the room's watches reply this way when armed and the other two
/// reply with nothing at all, which is observed rather than derived from the
/// names.
pub fn armed(request: &KvMessage, name: &str) -> KvMessage {
    let mut frame = envelope::reply_to(request, ResultCode::NoErr);
    frame.set_text(envelope::MSG, name);
    frame
}

fn yes_no(on: bool) -> &'static str {
    if on {
        "YES"
    } else {
        "NO"
    }
}

/// The three frames `CMD_ENTRY_GAME` pushes after its acknowledgement.
pub fn entry_game_pushes(
    entry: &EntryGame,
    players: &GamePlayers,
    sides: &[SideInfo],
) -> Vec<KvMessage> {
    let mut roster = push(WATCH_ENTRY_GAME);
    entry.write_into(&mut roster);

    let mut decided = push(WATCH_DECIDE_GAMEPLAYER);
    players.write_into(&mut decided);

    let mut env = push(WATCH_DECIDE_GAMEPLAYERENV);
    SideInfo::write_all(sides, &mut env);

    vec![roster, decided, env]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The capture, reproduced: a four-player room where one player has taken
    /// slot zero and entered the match.
    fn captured() -> (EntryGame, GamePlayers, Vec<SideInfo>) {
        let mut entry = EntryGame::empty(4);
        entry.seat(0, 3);
        entry.slots[0].game_no = 0;
        let players = GamePlayers {
            pids: vec![3, EMPTY, EMPTY, EMPTY],
            ..Default::default()
        };
        let sides = vec![SideInfo {
            pid: 3,
            side: Side::Home,
            leader: true,
        }];
        (entry, players, sides)
    }

    #[test]
    fn one_entry_draws_three_pushes_in_the_observed_order() {
        let (entry, players, sides) = captured();
        let frames = entry_game_pushes(&entry, &players, &sides);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].command(), Some(WATCH_ENTRY_GAME));
        assert_eq!(frames[1].command(), Some(WATCH_DECIDE_GAMEPLAYER));
        assert_eq!(frames[2].command(), Some(WATCH_DECIDE_GAMEPLAYERENV));
        for frame in &frames {
            assert_eq!(frame.num(envelope::RQID), Some(0), "a push answers nothing");
        }
    }

    /// The room reports its capacity, not its occupancy. A four-player room with
    /// one occupant sends four entries, three of them marked empty.
    #[test]
    fn every_slot_is_reported_including_the_empty_ones() {
        let (entry, _, _) = captured();
        let mut out = KvMessage::new();
        entry.write_into(&mut out);
        assert_eq!(out.num("entry_count"), Some(4));
        let slots = out.list("entrygame").expect("a nested list");
        assert_eq!(slots.len(), 4);
        assert_eq!(slots[0].num("pid"), Some(3));
        assert_eq!(slots[0].num("gameNum"), Some(0));
        for (i, slot) in slots.iter().enumerate().skip(1) {
            // The position reports the slot, which is why no field does.
            assert_eq!(slot.num("pid"), Some(-1), "slot {i} is empty");
            assert_eq!(slot.num("gameNum"), Some(-1));
        }
        assert!(
            out.num("entrygame[4].pid").is_none(),
            "the room ends at its capacity"
        );
    }

    /// The roster goes out a second time as two arrays of bare scalars. Same four
    /// slots, different shape, both in the same capture.
    #[test]
    fn the_roster_is_also_sent_as_two_scalar_arrays() {
        let (_, players, _) = captured();
        let mut out = KvMessage::new();
        players.write_into(&mut out);
        assert!(
            out.to_payload().contains("pid=[3,-1,-1,-1]"),
            "{}",
            out.to_payload()
        );
        assert_eq!(
            out.array("video").map(<[_]>::len),
            Some(4),
            "one framerate per slot, filled or not",
        );
        assert_eq!(out.text("status"), Some("WAITING"));
    }

    /// The count is derived from the array beside it, so the two cannot
    /// disagree. A client trusting a stale count reads past the roster.
    #[test]
    fn the_player_count_counts_filled_slots_only() {
        let (_, players, _) = captured();
        assert_eq!(players.occupied(), 1);
        let full = GamePlayers {
            pids: vec![1, 2, 3, 4],
            ..Default::default()
        };
        assert_eq!(full.occupied(), 4);
        assert_eq!(GamePlayers::default().occupied(), 0);
    }

    /// Only players who have taken a side appear here, unlike the roster, which
    /// reports every slot. Both are observed in the same exchange.
    #[test]
    fn only_the_players_who_took_a_side_appear_in_the_side_list() {
        let (_, _, sides) = captured();
        let mut out = KvMessage::new();
        SideInfo::write_all(&sides, &mut out);
        assert_eq!(out.num("count"), Some(1), "one, not the room's four");
        let records = out.list("sideinfo").expect("a list");
        assert_eq!(records[0].text("side"), Some("HOME"));
        assert_eq!(records[0].text("sideLeader"), Some("YES"));
    }

    #[test]
    fn a_room_state_change_names_the_owner_and_the_state() {
        let mut out = push(WATCH_ROOMSTATE);
        RoomStateChange {
            owner_pid: 3,
            ..Default::default()
        }
        .write_into(&mut out);
        assert_eq!(out.text("event"), Some("StateChanged"));
        assert_eq!(out.num("owner_pid"), Some(3));
        assert_eq!(out.text("state"), Some("WAITING"));
        assert_eq!(out.num(envelope::RQID), Some(0));
    }

    /// The same payload answering the watch that armed it carries the request's
    /// number, because there it really is a reply.
    #[test]
    fn an_armed_watch_answers_with_the_requests_number() {
        let mut request = KvMessage::new();
        request.set_num(envelope::RQID, 13);
        request.set_text(envelope::MSG, WATCH_ENTRY_GAME);
        let frame = armed(&request, WATCH_ENTRY_GAME);
        assert_eq!(frame.num(envelope::RQID), Some(13));
        assert_eq!(frame.command(), Some(WATCH_ENTRY_GAME));
    }

    /// A slot outside the room is ignored rather than growing it. A roster longer
    /// than the room's capacity is a room the client cannot render.
    #[test]
    fn seating_outside_the_room_changes_nothing() {
        let mut entry = EntryGame::empty(2);
        entry.seat(9, 5);
        assert_eq!(entry.slots.len(), 2);
        assert!(entry.slots.iter().all(|s| s.pid == EMPTY));
    }
}
