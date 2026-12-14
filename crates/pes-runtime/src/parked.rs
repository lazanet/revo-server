//! Requests a connection has left outstanding for the server to answer later.
//!
//! The two eras disagree about how a client knows which request a reply answers,
//! and this is the whole of the difference.
//!
//! The fixed-binary era answers on a derived packet id: a request on `0x4320` is
//! answered on `0x4321`, and an unsolicited broadcast is just another packet id
//! the client knows how to receive. Nothing has to be remembered.
//!
//! The key-value era has one packet id for everything, so a client matches a
//! reply to its request by the `rqid` it sent. That works for a reply produced
//! from the request. It does not work for the `CMD_WATCH_*` commands, which the
//! client sends once and leaves outstanding: the server answers them whenever the
//! event happens, possibly many times, possibly minutes later. So the server has
//! to remember, per connection, which `rqid` each of those was sent under.
//!
//! # Why this is not the acting player's `rqid`
//!
//! The obvious shortcut is to echo the `rqid` of whichever request caused the
//! event. **It corrupts other connections** (inferred, observed live elsewhere):
//! a joining player's `rqid=11` was echoed onto the room owner's connection, where
//! 11 was the owner's own outstanding member-list request, and the owner's lobby
//! connection dropped. A reply's `rqid` selects which of *that connection's*
//! parked requests it answers, so it has to come from that connection.
//!
//! A push to a connection with nothing parked carries the title's unsolicited
//! value, zero, handled without incident (inferred).
//!
//! # What this costs
//!
//! Broadcast body sharing, in the case where recipients differ. The `rqid` is a
//! field inside the encrypted body, so two recipients needing different ones
//! cannot share bytes. The dispatcher therefore groups recipients by their
//! correlation value and renders once per group. In practice most connections
//! have nothing parked and fall into one group, so the sharing this project
//! relies on survives for the common case and degrades only where the protocol
//! genuinely requires different bytes.

use std::collections::HashMap;

/// The correlation value a message carries for one recipient.
///
/// A plain integer rather than an option, because the titles that do not
/// correlate return the same value for every recipient and cost nothing, and the
/// one that does has a real unsolicited value rather than an absence.
pub type Correlation = i64;

/// A title that does not correlate replies to requests.
///
/// What [`crate::TitleProfile::correlation`] returns by default, so every
/// recipient of a broadcast lands in one group and body sharing is unchanged.
pub const UNCORRELATED: Correlation = 0;

/// The most commands one connection may have parked at once.
///
/// **Chosen.** The key-value era parks every request, not only watches, and an
/// ordinary request's entry is never taken, so a connection's map grows to the
/// number of distinct names it has sent. The largest vocabulary read out of a
/// client is PES 2021's, 399 command names (inferred, from
/// `corpus/pes2021/reference/command-schema.txt`), so this admits every one of
/// them with room to spare, while a client inventing a new name per request
/// stops growing the map here.
pub const MAX_PARKED: usize = 1024;

/// The longest command name that is parked.
///
/// **Chosen.** The longest name in any vocabulary read out of a client is 61
/// bytes (`CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION_CANCEL`,
/// inferred from the same PES 2021 schema). A name is client-supplied and each
/// entry holds a copy of it, so without this [`MAX_PARKED`] would bound the
/// entries and not the bytes.
pub const MAX_COMMAND_LEN: usize = 128;

/// What one connection has left outstanding.
///
/// Keyed by command name, because that is what the key-value era's watches are
/// named by and what a later event has in hand when it needs one. Bounded by
/// [`MAX_PARKED`] and [`MAX_COMMAND_LEN`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parked {
    by_command: HashMap<String, Correlation>,
}

impl Parked {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that `command` was sent under `correlation` and is outstanding.
    ///
    /// Replaces any previous value for the same command. A client that re-arms a
    /// watch expects the new one to be answered, not the old one.
    ///
    /// Returns false, and parks nothing, for a name longer than
    /// [`MAX_COMMAND_LEN`] or a new name once [`MAX_PARKED`] are held. No real
    /// client names such a command or sends that many, so the only reply this
    /// can misnumber is one to a request no client makes. A name already held
    /// is still re-armed, so what was parked before the limit keeps working.
    pub fn park(&mut self, command: &str, correlation: Correlation) -> bool {
        if command.len() > MAX_COMMAND_LEN {
            return false;
        }
        if let Some(held) = self.by_command.get_mut(command) {
            *held = correlation;
            return true;
        }
        if self.by_command.len() >= MAX_PARKED {
            return false;
        }
        self.by_command.insert(command.to_string(), correlation);
        true
    }

    /// What `command` was parked under, if anything.
    pub fn get(&self, command: &str) -> Option<Correlation> {
        self.by_command.get(command).copied()
    }

    /// Stop tracking a command, for a watch a client cancels or a one-shot
    /// request that has been answered.
    pub fn take(&mut self, command: &str) -> Option<Correlation> {
        self.by_command.remove(command)
    }

    pub fn is_empty(&self) -> bool {
        self.by_command.is_empty()
    }

    pub fn len(&self) -> usize {
        self.by_command.len()
    }
}

/// A request a title wants remembered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Park {
    pub command: String,
    pub correlation: Correlation,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parked_command_is_recalled_by_name() {
        let mut parked = Parked::new();
        parked.park("CMD_WATCH_TEXTCHAT", 11);
        assert_eq!(parked.get("CMD_WATCH_TEXTCHAT"), Some(11));
        assert_eq!(parked.get("CMD_WATCH_ROOMLIST"), None);
    }

    /// A client that re-arms a watch is waiting on the new request, not the old.
    #[test]
    fn re_arming_a_watch_replaces_the_outstanding_request() {
        let mut parked = Parked::new();
        parked.park("CMD_WATCH_ENTRY_GAME", 4);
        parked.park("CMD_WATCH_ENTRY_GAME", 9);
        assert_eq!(parked.get("CMD_WATCH_ENTRY_GAME"), Some(9));
        assert_eq!(parked.len(), 1);
    }

    #[test]
    fn taking_a_parked_request_removes_it() {
        let mut parked = Parked::new();
        parked.park("CMD_WATCH_ROOMLIST", 3);
        assert_eq!(parked.take("CMD_WATCH_ROOMLIST"), Some(3));
        assert!(parked.is_empty());
        assert_eq!(parked.take("CMD_WATCH_ROOMLIST"), None);
    }

    #[test]
    fn an_overlong_command_name_is_not_parked() {
        let mut parked = Parked::new();
        let name = "C".repeat(64 << 10);
        assert!(!parked.park(&name, 1));
        assert!(parked.is_empty());
        assert!(parked.park(&"C".repeat(MAX_COMMAND_LEN), 1));
    }

    /// A client sending a new name per request stops growing the map at the
    /// limit, and what it parked before then still answers and re-arms.
    #[test]
    fn a_connection_parks_at_most_the_limit() {
        let mut parked = Parked::new();
        for i in 0..MAX_PARKED * 4 {
            parked.park(&format!("CMD_{i}"), i as Correlation);
        }
        assert_eq!(parked.len(), MAX_PARKED);
        assert_eq!(parked.get(&format!("CMD_{}", MAX_PARKED)), None);
        assert!(parked.park("CMD_0", 99));
        assert_eq!(parked.get("CMD_0"), Some(99));
        assert_eq!(parked.take("CMD_1"), Some(1));
        assert!(
            parked.park("CMD_NEW", 5),
            "a slot freed by take is usable again"
        );
    }

    /// The property the whole module exists for: two connections that parked the
    /// same command under different numbers must not be given each other's.
    #[test]
    fn two_connections_keep_their_own_numbers() {
        let mut joiner = Parked::new();
        let mut owner = Parked::new();
        joiner.park("CMD_WATCH_ROOMPLAYERLIST", 11);
        owner.park("CMD_WATCH_ROOMPLAYERLIST", 4);
        assert_ne!(
            joiner.get("CMD_WATCH_ROOMPLAYERLIST"),
            owner.get("CMD_WATCH_ROOMPLAYERLIST"),
        );
    }
}
