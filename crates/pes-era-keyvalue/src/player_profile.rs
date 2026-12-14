//! The profile a PES 2013 player sets and reads back: birthday, country,
//! favourites, the introduction line, the title shown beside the name.
//!
//! `CMD_SET_PLAYERPROFILE` carries it as one nested record, `profile={...}`,
//! with `date`, `birthmonth`, `birthday`, `country`, `area`, `nickname_id`,
//! `favorite_team`, `favorite_player`, `intro` and `is_enable_myPES`
//! (**observed**, a retail client's request on the menu context).
//! `CMD_GET_PLAYERINFO` is where it comes back.
//!
//! The record is kept as the client sent it, every field as text, because the
//! server does not interpret it and storage keeps it whole. Which request
//! field feeds which reply field is **inferred** from the names: the reply's
//! own table (`corpus/pes2013/reference/command-schema.txt`) spells two of
//! them differently, `favoriteTeam` and `favoritePlayer`, and nothing has
//! checked a saved value coming back on a client's screen.
//!
//! Durable the same way the quick-match filters are: the request also reaches
//! the World as `Command::SaveProfileData` under [`PES2013_PLAYER_PROFILE_KEY`],
//! whose event is stored, and a new process seeds this store from it with
//! [`PlayerProfiles::restore`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_proto::kv::KvValue;
use pes_proto::KvMessage;

use crate::playerinfo::PlayerInfo;

type ProfileFields = Vec<(String, String)>;

/// The `Command::SaveProfileData` key the record is stored under. **Chosen**.
pub const PES2013_PLAYER_PROFILE_KEY: &str = "pes2013.playerprofile";

/// The record's fields as text, by name. A parsed message keeps its fields
/// sorted, so the client's own order is not recoverable, and nothing reads it.
///
/// Empty when the request has no `profile` record, which is a request with
/// nothing to keep. A field that is itself a list or a record is left out:
/// none is expected, and a nested value has no text form the reply could use.
pub fn fields_of(request: &KvMessage) -> Vec<(String, String)> {
    let Some(record) = request.record("profile") else {
        return Vec::new();
    };
    record
        .iter()
        .filter_map(|(name, value)| {
            let text = match value {
                KvValue::Text(t) => t.clone(),
                KvValue::Number(n) => n.to_string(),
                KvValue::Bool(b) => if *b { "1" } else { "0" }.to_string(),
                KvValue::List(_) | KvValue::Record(_) | KvValue::Array(_) => return None,
            };
            Some((name.to_string(), text))
        })
        .collect()
}

/// Every player's saved profile, shared by every connection and by the copy
/// of the chain that renders the World's replies.
#[derive(Debug, Clone, Default)]
pub struct PlayerProfiles(Arc<Mutex<HashMap<i64, ProfileFields>>>);

impl PlayerProfiles {
    /// Keep what a player just saved. Replaces the earlier record: the client
    /// sends the whole profile every time.
    pub fn save(&self, pid: i64, fields: Vec<(String, String)>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(pid, fields);
    }

    /// What a player last saved, if they ever have.
    pub fn get(&self, pid: i64) -> Option<Vec<(String, String)>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&pid)
            .cloned()
    }

    /// Put back what earlier processes stored, before any connection.
    pub fn restore(&self, records: impl IntoIterator<Item = (i64, Vec<(String, String)>)>) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for (pid, fields) in records {
            map.insert(pid, fields);
        }
    }

    /// Lay a player's saved profile over the record `CMD_GET_PLAYERINFO`
    /// sends. Fields the player never saved, and values that do not read as
    /// the type the reply sends, keep what `info` already had.
    pub fn merge_into(&self, pid: i64, info: &mut PlayerInfo) {
        let Some(fields) = self.get(pid) else { return };
        for (name, value) in &fields {
            let number = || value.trim().parse::<i64>().ok();
            match name.as_str() {
                "birthmonth" => info.birth_month = number().unwrap_or(info.birth_month),
                "birthday" => info.birth_day = number().unwrap_or(info.birth_day),
                "country" => info.country = number().unwrap_or(info.country),
                "area" => info.area = number().unwrap_or(info.area),
                "nickname_id" => info.nickname_id = number().unwrap_or(info.nickname_id),
                "favorite_team" => info.favorite_team = number().unwrap_or(info.favorite_team),
                "favorite_player" => {
                    info.favorite_player = number().unwrap_or(info.favorite_player)
                }
                "intro" => info.intro = value.clone(),
                // `date` and `is_enable_myPES` have no field in the reply.
                _ => {}
            }
        }
    }
}

/// Two stores are equal when they are the same store, as with
/// [`crate::matchmaking::MatchQueue`].
impl PartialEq for PlayerProfiles {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for PlayerProfiles {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nested_record_is_read_as_text() {
        let mut profile = KvMessage::new();
        profile
            .set_num("birthmonth", 4)
            .set_text("intro", "hello")
            .set_num("favorite_team", 101);
        let mut request = KvMessage::new();
        request
            .set_text("msg", "CMD_SET_PLAYERPROFILE")
            .set_record("profile", profile);
        assert_eq!(
            fields_of(&request),
            vec![
                ("birthmonth".to_string(), "4".to_string()),
                ("favorite_team".to_string(), "101".to_string()),
                ("intro".to_string(), "hello".to_string()),
            ],
        );
    }

    #[test]
    fn a_saved_profile_is_laid_over_the_reply() {
        let store = PlayerProfiles::default();
        let pairs = |p: &[(&str, &str)]| {
            p.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        store.save(
            9,
            pairs(&[
                ("birthday", "12"),
                ("intro", "hi"),
                ("country", "not a number"),
            ]),
        );
        let mut info = PlayerInfo {
            country: 7,
            ..PlayerInfo::default()
        };
        store.merge_into(9, &mut info);
        assert_eq!(info.birth_day, 12);
        assert_eq!(info.intro, "hi");
        assert_eq!(
            info.country, 7,
            "a value that does not parse keeps what was there"
        );

        let mut other = PlayerInfo::default();
        store.merge_into(10, &mut other);
        assert_eq!(
            other,
            PlayerInfo::default(),
            "another player's record is untouched"
        );
    }
}
