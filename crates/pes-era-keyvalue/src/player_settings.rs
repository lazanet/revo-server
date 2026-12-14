//! Records a player sets about itself and reads back later: unlocked
//! nicknames, game plans, the avatar, co-op filters, achievement bits.
//!
//! Each is kept the way the quick-match filters and the PES 2013 profile are
//! (see `crate::matchmaking` and `crate::player_profile`): in memory here,
//! where a reply is read from, and through the World as
//! `Command::SaveProfileData`, whose `Event::ProfileDataSaved` storage keeps. A
//! new process hands every stored record back through
//! [`PlayerSettings::restore`] before any connection arrives.
//!
//! The handlers that fill this are `crate::pes2013_settings` and
//! `crate::pes2021_settings`. This module is only the store and the naming
//! rules both share.
//!
//! # Keys
//!
//! A record's key is its `SaveProfileData` key, and it names the generation
//! first (`pes2013.` or `pes2021.`), because the two number their players
//! differently: PES 2013 by World profile id, PES 2017 and PES 2021 by `pid`,
//! the low 32 bits of the Steam id. The World stores the latter as that number
//! cast to `i32`, so a stored `pes2021.` record's profile goes back through
//! `u32` ([`stored_pid`]) or an id past `i32::MAX` would come back negative.
//! Everything after the prefix is **chosen**; nothing on the wire names a
//! record.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The prefix of every PES 2013 record. PES 2010 to 2012 share its handlers.
pub const PES2013: &str = "pes2013.";
/// The prefix of every PES 2017 and PES 2021 record, which share handlers.
pub const PES2021: &str = "pes2021.";

/// How many records one player may hold. **Chosen.**
///
/// Some keys carry a number the client picks (a squad, a competition), so
/// without a bound one client could grow its own row count without limit. A
/// player who uses every feature here holds a few dozen at most.
pub const MAX_RECORDS_PER_PLAYER: usize = 128;

/// The longest value a record keeps. **Chosen.**
///
/// The avatars are the largest things stored here. PES 2013's is 12,288 bytes
/// sent as 24,576 hex characters (observed, `docs/pes2013-bringup.md`); PES
/// 2021's encoder writes up to a 49,152-byte buffer as text (`0x141bbfb50`,
/// observed), 65,536 characters if that text is base64 (inferred). Both fit,
/// and both stay well inside the event log's one-megabyte record.
pub const MAX_VALUE_LEN: usize = 96 * 1024;

/// A record's fields, as the text each goes back on the wire as.
pub type Fields = Vec<(String, String)>;

/// Every player's records, shared by every connection.
#[derive(Debug, Clone, Default)]
pub struct PlayerSettings(
    Arc<Mutex<HashMap<(i64, String), Fields>>>,
    /// The title each player id was last seen playing (`Event::ProfileTitled`'s
    /// tag, kept here because the handlers that list many players cannot reach
    /// the World's tags). Filled by [`Self::tag_title`] on every request a
    /// connection makes and by [`Self::restore_titles`] at start-up.
    Arc<Mutex<HashMap<i64, String>>>,
);

impl PlayerSettings {
    /// Keep a record, replacing what the player held under `key`.
    ///
    /// Refused, and nothing changes, when a value is longer than
    /// [`MAX_VALUE_LEN`] or the key is new and the player already holds
    /// [`MAX_RECORDS_PER_PLAYER`]. Whoever calls this sends the World the same
    /// record only when it was kept, so memory and storage agree.
    pub fn save(&self, pid: i64, key: &str, fields: Fields) -> bool {
        if fields.iter().any(|(_, v)| v.len() > MAX_VALUE_LEN) {
            tracing::warn!(pid, key, "a player record is too large to keep");
            return false;
        }
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let entry = (pid, key.to_string());
        if !map.contains_key(&entry)
            && map.keys().filter(|(p, _)| *p == pid).count() >= MAX_RECORDS_PER_PLAYER
        {
            tracing::warn!(
                pid,
                key,
                "a player holds as many records as it may; not kept"
            );
            return false;
        }
        map.insert(entry, fields);
        true
    }

    /// Keep several records of one player, all or none: refused, and nothing
    /// changes, when any value is longer than [`MAX_VALUE_LEN`] or the new
    /// keys would take the player past [`MAX_RECORDS_PER_PLAYER`]. For an
    /// action that changes several records at once (`crate::pes2021_myclub_book`).
    pub fn save_all(&self, pid: i64, records: &[(String, Fields)]) -> bool {
        if records
            .iter()
            .any(|(_, f)| f.iter().any(|(_, v)| v.len() > MAX_VALUE_LEN))
        {
            tracing::warn!(
                pid,
                "a player record is too large to keep; none of the batch kept"
            );
            return false;
        }
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let held = map.keys().filter(|(p, _)| *p == pid).count();
        let mut new_keys: Vec<&str> = records
            .iter()
            .map(|(k, _)| k.as_str())
            .filter(|k| !map.contains_key(&(pid, k.to_string())))
            .collect();
        new_keys.sort_unstable();
        new_keys.dedup();
        if held + new_keys.len() > MAX_RECORDS_PER_PLAYER {
            tracing::warn!(
                pid,
                "a player holds as many records as it may; none of the batch kept"
            );
            return false;
        }
        for (key, fields) in records {
            map.insert((pid, key.clone()), fields.clone());
        }
        true
    }

    /// What a player holds under `key`, if anything.
    pub fn get(&self, pid: i64, key: &str) -> Option<Fields> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(pid, key.to_string()))
            .cloned()
    }

    /// One field of a record.
    pub fn field(&self, pid: i64, key: &str, name: &str) -> Option<String> {
        self.get(pid, key)?
            .into_iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v)
    }

    /// The same as [`Self::every`], under the name the Master League readers
    /// use.
    pub fn records(&self, key: &str) -> Vec<(i64, Fields)> {
        self.every(key)
    }

    /// Every player's record under `key`, for a read that lists many players
    /// (a competition's table). Ordered by player, so equal inputs list the
    /// same way.
    pub fn every(&self, key: &str) -> Vec<(i64, Fields)> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<(i64, Fields)> = map
            .iter()
            .filter(|((_, k), _)| k == key)
            .map(|((pid, _), f)| (*pid, f.clone()))
            .collect();
        out.sort_by_key(|(pid, _)| *pid);
        out
    }

    /// Record that `pid` plays `title` (`pes_proto::Title::as_str`).
    pub fn tag_title(&self, pid: i64, title: &str) {
        let mut tags = self.1.lock().unwrap_or_else(|e| e.into_inner());
        if tags.get(&pid).is_none_or(|t| t != title) {
            tags.insert(pid, title.to_string());
        }
    }

    /// The title `pid` was last seen playing, if any.
    pub fn title_of(&self, pid: i64) -> Option<String> {
        self.1
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&pid)
            .cloned()
    }

    /// Put back the stored (profile, title) tags, each under the id its
    /// reader asks with (a profile is a `pid` cast to `i32`).
    pub fn restore_titles(&self, tags: impl IntoIterator<Item = (i32, String)>) {
        let mut map = self.1.lock().unwrap_or_else(|e| e.into_inner());
        for (profile, title) in tags {
            map.insert(i64::from(profile as u32), title);
        }
    }

    /// [`Self::every`] for the players of one title. A player with no tag is
    /// in no title (CHOSEN, the World's rule for its ranking pools).
    pub fn every_in(&self, key: &str, title: &str) -> Vec<(i64, Fields)> {
        let tags = self.1.lock().unwrap_or_else(|e| e.into_inner()).clone();
        self.every(key)
            .into_iter()
            .filter(|(pid, _)| tags.get(pid).is_some_and(|t| t == title))
            .collect()
    }

    /// [`Self::every`] for the players on the same title as `pid`. Players
    /// with no tag share a group only with each other, so a store that never
    /// learned a title (a bare handler) behaves as before.
    pub fn every_beside(&self, key: &str, pid: i64) -> Vec<(i64, Fields)> {
        let tags = self.1.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let mine = tags.get(&pid);
        self.every(key)
            .into_iter()
            .filter(|(other, _)| tags.get(other) == mine)
            .collect()
    }

    /// Put back what earlier processes stored, before any connection: each is
    /// the stored profile, key and fields, as storage lists them.
    ///
    /// Takes every stored record, including ones another store also reads
    /// (the quick-match filters): holding them costs a map entry and keeps
    /// seeding free of a list of whose key is whose.
    pub fn restore(&self, records: impl IntoIterator<Item = (i32, String, Fields)>) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for (profile, key, fields) in records {
            map.insert((stored_pid(&key, profile), key), fields);
        }
    }
}

/// Two stores are equal when they are the same store, as with
/// [`crate::matchmaking::MatchQueue`].
impl PartialEq for PlayerSettings {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for PlayerSettings {}

/// The id a stored record's reader asks with. See the module note on keys.
pub fn stored_pid(key: &str, profile: i32) -> i64 {
    if keyed_by_pid(key) {
        i64::from(profile as u32)
    } else {
        i64::from(profile)
    }
}

/// Whether a record's readers ask with the unsigned `pid` rather than a World
/// profile id: every record of PES 2014 and later (`pes2014.`, `pes2017.` to
/// `pes2021.`), whose handlers take the `pid` the client sends, the low 32 bits
/// of an account id. A PES 2014 or PES 2017 to PES 2020 record stored for an id
/// past `i32::MAX` came back under a negative id and its reader found nothing
/// (OBSERVED, PES 2014: the Master League game plan of a player whose `pid`
/// was 3901523541 read as never saved after a restart, and the client left).
fn keyed_by_pid(key: &str) -> bool {
    key.strip_prefix("pes20")
        .and_then(|rest| rest.get(..2))
        .and_then(|year| year.parse::<u32>().ok())
        .is_some_and(|year| year >= 14)
}

/// A record from name and value pairs.
pub fn fields(pairs: &[(&str, String)]) -> Fields {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

/// A request field as the text it goes back out as: text as sent, a number in
/// decimal. `None` for a field that is absent or is neither.
pub fn text_of(request: &pes_proto::KvMessage, key: &str) -> Option<String> {
    match request.get(key)? {
        pes_proto::KvValue::Text(t) => Some(t.clone()),
        pes_proto::KvValue::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The numbers of an array field. A field that is not an array has none.
pub fn numbers_of(request: &pes_proto::KvMessage, key: &str) -> Vec<i64> {
    match request.get(key) {
        Some(pes_proto::KvValue::Array(values)) => {
            values.iter().filter_map(|v| v.as_i64()).collect()
        }
        _ => Vec::new(),
    }
}

/// A list of numbers as one stored value, and back.
///
/// Comma-separated decimal, which is not a wire format anywhere: it only has
/// to survive storage, and it reads at a glance in the database.
pub fn join_numbers(values: &[i64]) -> String {
    values
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

pub fn split_numbers(text: &str) -> Vec<i64> {
    text.split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect()
}

/// A key part the client chose (a game plan's mode), kept only when it is a
/// short plain word, so a request cannot put anything else into a key.
pub fn key_word(text: &str) -> Option<&str> {
    (!text.is_empty()
        && text.len() <= 16
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    .then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_save_replaces_an_earlier_one() {
        let store = PlayerSettings::default();
        assert!(store.save(1, "pes2013.x", fields(&[("a", "1".into())])));
        assert!(store.save(1, "pes2013.x", fields(&[("a", "2".into())])));
        assert_eq!(store.field(1, "pes2013.x", "a").as_deref(), Some("2"));
        assert_eq!(
            store.get(2, "pes2013.x"),
            None,
            "another player holds nothing"
        );
    }

    #[test]
    fn a_player_cannot_grow_without_bound() {
        let store = PlayerSettings::default();
        for n in 0..MAX_RECORDS_PER_PLAYER {
            assert!(store.save(1, &format!("pes2021.k{n}"), Vec::new()));
        }
        assert!(!store.save(1, "pes2021.one_more", Vec::new()));
        assert!(
            store.save(1, "pes2021.k0", Vec::new()),
            "replacing a held record is still allowed"
        );
        assert!(
            store.save(2, "pes2021.one_more", Vec::new()),
            "the bound is per player"
        );
        assert!(!store.save(
            3,
            "pes2013.big",
            fields(&[("v", "x".repeat(MAX_VALUE_LEN + 1))])
        ));
    }

    #[test]
    fn a_batch_is_kept_whole_or_not_at_all() {
        let store = PlayerSettings::default();
        for n in 0..MAX_RECORDS_PER_PLAYER - 1 {
            assert!(store.save(1, &format!("pes2021.k{n}"), Vec::new()));
        }
        let two_new = vec![
            ("pes2021.k0".to_string(), fields(&[("a", "changed".into())])),
            ("pes2021.new1".to_string(), Vec::new()),
            ("pes2021.new2".to_string(), Vec::new()),
        ];
        assert!(!store.save_all(1, &two_new), "one new key fits, two do not");
        assert_eq!(
            store.field(1, "pes2021.k0", "a"),
            None,
            "and the record that did fit was not changed either"
        );
        assert!(store.save_all(1, &two_new[..2]));
        assert_eq!(
            store.field(1, "pes2021.k0", "a").as_deref(),
            Some("changed")
        );
    }

    #[test]
    fn a_pes2021_record_comes_back_under_its_unsigned_pid() {
        let store = PlayerSettings::default();
        let pid: u32 = 3_000_000_000;
        store.restore([(
            pid as i32,
            "pes2021.x".to_string(),
            fields(&[("a", "1".into())]),
        )]);
        store.restore([(7, "pes2013.x".to_string(), fields(&[("a", "2".into())]))]);
        assert_eq!(
            store.field(i64::from(pid), "pes2021.x", "a").as_deref(),
            Some("1")
        );
        assert_eq!(store.field(7, "pes2013.x", "a").as_deref(), Some("2"));
    }

    #[test]
    fn number_lists_survive_the_round_trip() {
        assert_eq!(
            split_numbers(&join_numbers(&[3, 0, 4294967295])),
            vec![3, 0, 4294967295]
        );
        assert_eq!(split_numbers(""), Vec::<i64>::new());
    }

    /// A stored profile id past `i32::MAX` is a negative `i32`; the readers of
    /// PES 2014 and later records ask with the unsigned `pid`.
    #[test]
    fn a_pid_past_i32_max_is_restored_under_its_unsigned_id() {
        let profile = 3_901_523_541_u32 as i32;
        assert!(profile < 0);
        for key in [
            "pes2014.ml_gameplan.LEAGUE_A",
            "pes2017.gameplan.ML",
            "pes2020.squad_gameplan.1",
            "pes2021.x",
        ] {
            assert_eq!(stored_pid(key, profile), 3_901_523_541, "{key}");
        }
        for key in ["pes2013.x", "pes2011.ml.gameplan", "pes2013.ml.club"] {
            assert_eq!(stored_pid(key, profile), i64::from(profile), "{key}");
        }
        let store = PlayerSettings::default();
        store.restore([(
            profile,
            "pes2014.ml_gameplan.LEAGUE_A".to_string(),
            fields(&[("a", "1".into())]),
        )]);
        assert!(store
            .get(3_901_523_541, "pes2014.ml_gameplan.LEAGUE_A")
            .is_some());
    }

    #[test]
    fn only_plain_words_become_key_parts() {
        assert_eq!(key_word("ML_COMPE"), Some("ML_COMPE"));
        assert_eq!(key_word(""), None);
        assert_eq!(key_word("a.b"), None);
        assert_eq!(key_word(&"x".repeat(17)), None);
    }
}
