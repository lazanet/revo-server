//! The quick-match queue: who is waiting, and who can be paired with whom.
//!
//! # What the client actually asks for
//!
//! Every field below is **observed**, from a retail PES 2021 client's
//! `CMD_START_MATCHING` (`corpus/pes2021/reference/quickmatch-session.txt`):
//!
//! ```text
//! class_type="TEAM_A"          matching_type="OC_QUICK"
//! use_team_class_type="TEAM_NONE"  ping_level="PING_LEVEL_BALANCE"
//! rating_level="RATING_LEVEL_NONE" pass_level=1
//! is_pass_level="NO"           is_team_power_lv="NO"
//! is_coach_mode="NO"           is_good_reputation="YES"
//! has_guestplayer="NO"         retry_num=0
//! ```
//!
//! They are constraints, not decoration, which is why this cannot pair the
//! first two clients it happens to have: a player who asked for a balanced
//! ping and no coach mode should not be handed an opponent who asked for
//! neither.
//!
//! `retry_num` says the client re-sends rather than waiting on one request, so
//! the queue is polled. Joining twice with the same player id updates the
//! waiting ticket instead of adding a second one.
//!
//! # What this deliberately does not do
//!
//! It does not answer the client with its opponent. The reply's field names are
//! not known - no capture of a successful pairing exists, and guessing a shape
//! is how this project has wasted the most time. [`MatchQueue::join`] returns
//! the pairing so a handler can act on it the moment those names are known;
//! until then a paired player is recorded and still answered with `result`
//! alone, exactly as an unpaired one is.
//!
//! # The two things here that are not the queue
//!
//! [`QuickMatchOption`] is what a player set on the quick-match option screen,
//! and [`MatchQueue::allocate_match_id`] hands out the identifier
//! `CMD_GET_MATCHID` answers with. Neither is a queue, and both live here
//! because both are per-player state shared by every connection of one title,
//! which is what this type already is. A player's saved filters have to survive
//! the connection that set them, or the option screen forgets them between
//! sessions.
//!
//! They survive a restart too, though not from here: the request that sets
//! them also reaches the World as `Command::SaveProfileData`, whose event is
//! stored, and a new process hands what was stored back through
//! [`MatchQueue::restore_quickmatch_options`]. This map is what the reply is
//! read from.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_proto::KvMessage;

/// What a player asked for, and will only be paired against.
///
/// Held as the strings the client sent rather than parsed into enums: the value
/// sets are not fully known, and an unrecognised value must still be matched
/// exactly rather than collapsed into a default that pairs it with anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Constraints {
    /// Which build the player is running.
    ///
    /// PES 2017 and PES 2021 speak the same protocol and, pointed at one
    /// server, land on the same listener: the connection carries no hostname to
    /// tell them apart, because this is plain TCP with no SNI. Two players of
    /// different titles cannot play each other, so the build is part of what
    /// has to match.
    ///
    /// **`CMD_START_MATCHING` does not carry a version**, so this is only as
    /// good as what a caller can supply. Until a title is observed sending one,
    /// the reliable separation is a listener per title - `tools/dnshook` can
    /// point each title's gate hostname at a different address. This field
    /// makes the queue incapable of crossing builds once it is populated,
    /// rather than leaving that to be remembered later.
    pub build: String,
    pub matching_type: String,
    pub class_type: String,
    pub use_team_class_type: String,
    pub ping_level: String,
    pub rating_level: String,
    pub pass_level: i64,
    pub is_pass_level: String,
    pub is_team_power_lv: String,
    pub is_coach_mode: String,
    pub has_guestplayer: String,
}

/// The quick-match filters PES 2017 and PES 2021 save and read back.
///
/// **Observed**, from both generations' own field tables:
/// `CMD_SET_QUICKMATCHOPTION` sends exactly these and
/// `CMD_GET_QUICKMATCHOPTION` reads exactly these, in
/// `corpus/pes2017/reference/command-schema.txt` and
/// `corpus/pes2021/reference/command-schema.txt` alike. In the order both
/// tables list them, which costs nothing and makes a reply diffable against
/// the tables by eye.
pub const PES2021_QUICKMATCH_FIELDS: [&str; 6] = [
    "is_pass_level",
    "rating_level",
    "ping_level",
    "team_class",
    "is_league",
    "is_team_power_lv",
];

/// PES 2013's three. **Observed** in its own field tables
/// (`corpus/pes2013/reference/command-schema.txt`): the request sends these
/// and the reply reads these, all text.
pub const PES2013_QUICKMATCH_FIELDS: [&str; 3] = ["is_pass_level", "is_rating", "is_team_power"];

/// PES 2011's four, with the value a player who never saved any gets.
///
/// READ (`pes2011.exe`, the `CMD_GET_QUICKMATCHOPTION` reply parser at
/// 0x600637): it requires all four keys and takes its error path (0x1869f)
/// when any is missing; it has none of PES 2013's three. `opp_lang` is the
/// language enum (`ANY` is in it, `corpus/pes2011/reference/enums.txt` 0x1c);
/// the other three are enum 0x4c (`NO YES`), each tested for `YES`. The
/// defaults are CHOSEN: any language, no filter.
pub const PES2011_QUICKMATCH_FIELDS: [(&str, &str); 4] = [
    ("opp_lang", "ANY"),
    ("oc_is_rating_rank", "NO"),
    ("oc_is_rating_free", "NO"),
    ("ml_is_division", "NO"),
];

/// The name each generation's filters are stored under, as a
/// `Command::SaveProfileData` key. **Chosen**; nothing on the wire names them.
/// PES 2017 shares the 2021 generation's handlers and so its key.
pub const PES2021_QUICKMATCH_KEY: &str = "pes2021.quickmatch";
pub const PES2013_QUICKMATCH_KEY: &str = "pes2013.quickmatch";

/// What a player set on the quick-match option screen.
///
/// Name and value pairs, because the two generations send different names
/// (see [`PES2021_QUICKMATCH_FIELDS`] and [`PES2013_QUICKMATCH_FIELDS`]) and
/// storage keeps whichever set arrived.
///
/// Held as strings because that is what has to go back on the wire. Both
/// later clients convert every one of them with `strtol` when they read the
/// reply - PES 2021's table marks all six `:text`, and PES 2017's decoder
/// calls the string-to-number helper on all six - so a value that goes out as
/// a number leaves the client's string empty and it faults converting through
/// null. PES 2013's table marks its three text as well. The client is also the
/// only source of a value here, so what it sent is what it gets back and
/// nothing is invented.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuickMatchOption {
    fields: Vec<(String, String)>,
}

impl QuickMatchOption {
    pub fn new(fields: Vec<(String, String)>) -> Self {
        Self { fields }
    }

    /// Read `names` out of a `CMD_SET_QUICKMATCHOPTION`.
    ///
    /// Taken as text or as a number, because nothing establishes which of the
    /// two a client encodes them in - the field tables name what a request
    /// sends without typing it. Either way the stored form is the text the
    /// reply has to go back out as. A name the request left out is kept empty,
    /// so the record always has every name in the table's order.
    pub fn from_request(request: &KvMessage, names: &[&str]) -> Self {
        let value = |key: &str| match request.text(key) {
            Some(text) => text.to_string(),
            None => request.num(key).map(|n| n.to_string()).unwrap_or_default(),
        };
        Self {
            fields: names
                .iter()
                .map(|name| (name.to_string(), value(name)))
                .collect(),
        }
    }

    /// Every field, in the order it was saved.
    pub fn fields(&self) -> impl Iterator<Item = (&str, &str)> {
        self.fields.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// One field's value, if the record has it.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The pairs, for storage.
    pub fn to_fields(&self) -> Vec<(String, String)> {
        self.fields.clone()
    }
}

/// A player waiting, and what they asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub pid: i64,
    pub constraints: Constraints,
    /// The NAT type the client reported through `CMD_SEND_IPANDPORT_NTL`.
    ///
    /// Kept because two clients behind the wrong kinds of NAT cannot reach each
    /// other directly and need the relay. Nothing uses it to refuse a pairing
    /// yet, because which combinations actually fail is not established.
    pub nat_type: Option<i64>,
}

/// Two players who may be introduced to each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    pub home: Ticket,
    pub away: Ticket,
}

/// Players searching at once. **Chosen**, like the two below: far above any
/// deployment this project targets, and what bounds the queue if something
/// joins it without ever leaving. Past it the longest-waiting ticket goes.
pub const MAX_TICKETS: usize = 10_000;

/// Players whose NAT type or quick-match filters are kept in memory at once.
/// Past it an arbitrary other player's entry goes; the filters are stored
/// through the World as well, so a player who loses one here gets it back at
/// the next restart.
pub const MAX_PLAYER_RECORDS: usize = 100_000;

/// Pairings made and not yet collected. Past it an arbitrary one goes, and
/// its player searches again.
pub const MAX_PAIRED: usize = 10_000;

/// Insert into a player-keyed map without letting it pass `cap`.
fn insert_capped<V>(map: &mut HashMap<i64, V>, cap: usize, pid: i64, value: V) {
    if map.len() >= cap && !map.contains_key(&pid) {
        if let Some(other) = map.keys().next().copied() {
            map.remove(&other);
        }
    }
    map.insert(pid, value);
}

/// Everyone currently searching, shared by every connection.
#[derive(Debug, Clone, Default)]
pub struct MatchQueue(Arc<Mutex<Waiting>>);

#[derive(Debug, Default)]
struct Waiting {
    /// In arrival order, so the player who has waited longest is paired first.
    ///
    /// **SEAM, PES 2013 only.** PES 2021 releases a departing connection's
    /// ticket on disconnect (`crate::pes2021_world::Pes2021World::forget`),
    /// because that handler already tracks which connection is which player
    /// (`crate::pes2021_world::players`). The PES 2013/2010-era path into this
    /// queue is `crate::menu::MenuHandler`, whose `answer` is not told which
    /// connection sent a request at all - `ContextHandler::answer` takes only
    /// the message - so there is nowhere in that handler to learn, at
    /// disconnect time, which pid a departing connection was searching as. A
    /// player who disconnects mid-search without sending
    /// `CANCEL_QUICKMATCH_NTL` first leaves a ticket here for the rest of the
    /// process's life, or until the same pid searches again (`join` replaces
    /// a pid's own ticket rather than adding a second one, which is what
    /// bounds this in practice: it cannot accumulate more than one stale
    /// entry per player who has ever done this, not one per connection).
    /// Fixing it properly needs `ContextHandler::answer` to carry the
    /// connection id, which every other handler in this era would then also
    /// have to accept - a larger change than this queue's own cleanup
    /// warrants on its own.
    tickets: Vec<Ticket>,
    /// NAT types reported before a player started searching, which is the order
    /// the client sends them in. Player-keyed and bounded the same way
    /// `options` below is, not a connection-scoped leak.
    nat_types: HashMap<i64, i64>,
    /// Quick-match filters, kept per player rather than per connection because
    /// the client expects to read back what it saved in an earlier session,
    /// across restarts (see the module doc). Bounded the same way
    /// `crate::account::AccountStore` is: by the size of the player
    /// population, not by a connection that failed to clean up after itself.
    options: HashMap<i64, QuickMatchOption>,
    /// How many match identifiers have been handed out. See
    /// [`MatchQueue::allocate_match_id`].
    matches_allocated: i64,
    /// Pairings made but not yet collected, keyed by each player, because the
    /// two halves are collected by two separate polls on two connections.
    ///
    /// A pairing is entered here twice, once under each player id, and each
    /// half is removed as its own player takes it.
    paired: HashMap<i64, Pairing>,
}

impl MatchQueue {
    /// Record the NAT type a player reported, whether or not they are searching.
    pub fn note_nat_type(&self, pid: i64, nat_type: i64) {
        let mut waiting = self.0.lock().expect("no panic holds this lock");
        insert_capped(&mut waiting.nat_types, MAX_PLAYER_RECORDS, pid, nat_type);
        if let Some(ticket) = waiting.tickets.iter_mut().find(|t| t.pid == pid) {
            ticket.nat_type = Some(nat_type);
        }
    }

    /// The NAT type a player last reported, if any.
    pub fn nat_type(&self, pid: i64) -> Option<i64> {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .nat_types
            .get(&pid)
            .copied()
    }

    /// Keep what a player set on the quick-match option screen.
    ///
    /// Replaces whatever they had: the client sends the whole set every time,
    /// so a merge would keep values the player has just cleared.
    pub fn save_quickmatch_option(&self, pid: i64, option: QuickMatchOption) {
        let mut waiting = self.0.lock().expect("no panic holds this lock");
        insert_capped(&mut waiting.options, MAX_PLAYER_RECORDS, pid, option);
    }

    /// Put back what earlier processes stored, before any connection.
    ///
    /// Each is a player id and the record they last saved; a later entry for
    /// the same player replaces an earlier one, as a later save would.
    pub fn restore_quickmatch_options(
        &self,
        options: impl IntoIterator<Item = (i64, QuickMatchOption)>,
    ) {
        let mut waiting = self.0.lock().expect("no panic holds this lock");
        for (pid, option) in options {
            insert_capped(&mut waiting.options, MAX_PLAYER_RECORDS, pid, option);
        }
    }

    /// What a player last saved, if they ever have.
    ///
    /// `None` rather than a default set, because there is no known value for a
    /// player who has never saved one and a reply that leaves these keys out
    /// leaves the client on its own defaults. See the answer to
    /// `CMD_GET_QUICKMATCHOPTION` in [`crate::pes2021_menu`].
    pub fn quickmatch_option(&self, pid: i64) -> Option<QuickMatchOption> {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .options
            .get(&pid)
            .cloned()
    }

    /// Hand out the identifier `CMD_GET_MATCHID` answers with.
    ///
    /// Starts at 1, because zero is what a client that was told nothing already
    /// holds and an id has to be distinguishable from that.
    ///
    /// **Seam**: this allocates per request, so the two players of one match get
    /// two different identifiers. Nothing consumes the id yet, and nothing can:
    /// `CMD_GET_MATCHID` carries no `pid` (**observed**,
    /// `corpus/pes2017/reference/command-schema.txt`), so the request alone does
    /// not say which match it is about. Once a pairing is actually delivered to
    /// both clients, the id belongs to the [`Pairing`] and is allocated once
    /// there and handed to both.
    pub fn allocate_match_id(&self) -> i64 {
        let mut waiting = self.0.lock().expect("no panic holds this lock");
        waiting.matches_allocated += 1;
        waiting.matches_allocated
    }

    /// Put a player in the queue, and pair them if someone compatible waits.
    ///
    /// Returns the pairing when one is made, with both players removed from the
    /// queue. Re-joining with the same player id replaces that player's ticket
    /// rather than queueing them twice, because the client re-sends while it
    /// waits.
    pub fn join(&self, pid: i64, constraints: Constraints) -> Option<Pairing> {
        let mut waiting = self.0.lock().expect("no panic holds this lock");
        let nat_type = waiting.nat_types.get(&pid).copied();
        waiting.tickets.retain(|t| t.pid != pid);

        if let Some(at) = waiting
            .tickets
            .iter()
            .position(|t| t.constraints == constraints && t.pid != pid)
        {
            let home = waiting.tickets.remove(at);
            let pairing = Pairing {
                home,
                away: Ticket {
                    pid,
                    constraints,
                    nat_type,
                },
            };
            insert_capped(
                &mut waiting.paired,
                MAX_PAIRED,
                pairing.home.pid,
                pairing.clone(),
            );
            insert_capped(
                &mut waiting.paired,
                MAX_PAIRED,
                pairing.away.pid,
                pairing.clone(),
            );
            return Some(pairing);
        }

        if waiting.tickets.len() >= MAX_TICKETS {
            waiting.tickets.remove(0);
        }
        waiting.tickets.push(Ticket {
            pid,
            constraints,
            nat_type,
        });
        None
    }

    /// Take the pairing this player has been waiting for, if one was made.
    ///
    /// Removing it on collection is what stops the same introduction being sent
    /// on every poll: the client polls until it is answered, and answering twice
    /// would start the match twice.
    pub fn collect_pairing(&self, pid: i64) -> Option<Pairing> {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .paired
            .remove(&pid)
    }

    /// Take a player out of the queue, on cancel or disconnect.
    ///
    /// Returns whether they were in it, which is what lets a caller tell a
    /// cancel apart from a duplicate cancel.
    pub fn leave(&self, pid: i64) -> bool {
        let mut waiting = self.0.lock().expect("no panic holds this lock");
        let before = waiting.tickets.len();
        waiting.tickets.retain(|t| t.pid != pid);
        // A player who cancels after being paired must not collect the pairing
        // on a later poll, or they would be sent into a match they left.
        waiting.paired.remove(&pid);
        waiting.tickets.len() != before
    }

    /// How many players are searching.
    pub fn waiting(&self) -> usize {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .tickets
            .len()
    }

    /// The player ids of everyone searching, oldest first.
    pub fn searching(&self) -> Vec<i64> {
        self.0
            .lock()
            .expect("no panic holds this lock")
            .tickets
            .iter()
            .map(|t| t.pid)
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.waiting() == 0
    }

    /// How many players' NAT types, filters and uncollected pairings are held.
    pub fn held(&self) -> (usize, usize, usize) {
        let waiting = self.0.lock().expect("no panic holds this lock");
        (
            waiting.nat_types.len(),
            waiting.options.len(),
            waiting.paired.len(),
        )
    }
}

/// Two queues are equal when they are the same queue, matching [`AccountStore`]
/// so a whole profile can still be compared.
///
/// [`AccountStore`]: crate::account::AccountStore
impl PartialEq for MatchQueue {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for MatchQueue {}
