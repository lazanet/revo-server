//! The nation list the PES 2021 generation asks for before it will log in.
//!
//! Two commands, both sent from the gate and neither present in the older
//! titles' sequence:
//!
//! ```text
//! CMD_GET_EULA_NATION_LIST  -> nation_list=[{...}], nation_list_num=n
//! CMD_GET_EULA_NATION_CODE  -> nation_code="XX", area_code=...
//! ```
//!
//! # Where the shape comes from
//!
//! Observed, from a recorded session answering a retail client, in
//! `corpus/pes2021/raw/gate-session-2026-09-14.jsonl`. The field names, the
//! `nation_list_num` count beside the list, and the four keys of each entry are
//! all read off that reply. Refusing this command is what a client reports as
//! `C_JTMY_0096`, so the shape is load-bearing rather than cosmetic.
//!
//! # What is observed and what is chosen
//!
//! The structure is observed. *Which* nations to offer is not a fact about a
//! game binary - it is a deployment's choice, the same way its lobby names are,
//! and the server this was captured from offers a set that suits its own
//! players. So the default here is this project's own short list, and a
//! deployment replaces it.
//!
//! `has_area` is `"NO"` on every entry that has been seen. It plainly selects
//! whether the client asks a follow-up for a region within the nation, and
//! nothing observed says what a `"YES"` entry looks like, so this only writes
//! what has been watched working.

use pes_proto::{KvMessage, KvValue};

const NATION_LIST: &str = "nation_list";
const NATION_LIST_NUM: &str = "nation_list_num";
const NATION_CODE: &str = "nation_code";
const AREA_CODE: &str = "area_code";
const NAME: &str = "name";
const HAS_AREA: &str = "has_area";
const PRIVACY_KIND: &str = "privacy_kind";
const IS_GDPR: &str = "is_gdpr";

/// The privacy regime an entry is offered under. Only this one has been seen.
const PRIVACY_POLICY: &str = "PRIVACY_POLICY";

/// One country a player may pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nation {
    /// ISO 3166-1 alpha-2, as the observed reply uses.
    pub code: String,
    /// Shown in the client's picker.
    pub name: String,
}

impl Nation {
    pub fn new(code: &str, name: &str) -> Self {
        Self {
            code: code.to_string(),
            name: name.to_string(),
        }
    }

    /// PES 2019 reads `nation_code`, `is_gdpr` and `name` of each entry
    /// (READ, `docs/pes2019-bringup.md`; the decoder compares the key and
    /// copies the value as text). Whether the flag is `NO`/`YES` or `0`/`1` is
    /// not read; `NO` is CHOSEN, a text value being the safe side of a decoder
    /// that reads a number only from an integer.
    fn to_record_2019(&self) -> KvMessage {
        let mut record = KvMessage::new();
        record
            .set_text(NAME, &self.name)
            .set_text(NATION_CODE, &self.code)
            .set_text(IS_GDPR, "NO");
        record
    }

    fn to_record(&self) -> KvMessage {
        let mut record = KvMessage::new();
        record
            .set_text(HAS_AREA, "NO")
            .set_text(NAME, &self.name)
            .set_text(NATION_CODE, &self.code)
            .set_text(PRIVACY_KIND, PRIVACY_POLICY);
        record
    }
}

/// What this deployment answers the two nation commands with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NationList {
    nations: Vec<Nation>,
    /// Returned by `CMD_GET_EULA_NATION_CODE` as the client's own nation.
    ///
    /// A real deployment derives this from the connecting address. Serving a
    /// fixed one is honest for a server with no geolocation, and the client
    /// treats it as a default it may change rather than as a verdict.
    default_code: String,
}

impl Default for NationList {
    fn default() -> Self {
        Self::new(
            vec![
                Nation::new("GB", "United Kingdom"),
                Nation::new("DE", "Germany"),
                Nation::new("FR", "France"),
                Nation::new("IT", "Italy"),
                Nation::new("ES", "Spain"),
                Nation::new("BR", "Brazil"),
                Nation::new("JP", "Japan"),
                Nation::new("US", "United States"),
            ],
            "GB",
        )
    }
}

impl NationList {
    pub fn new(nations: Vec<Nation>, default_code: &str) -> Self {
        Self {
            nations,
            default_code: default_code.to_string(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nations.is_empty()
    }

    pub fn len(&self) -> usize {
        self.nations.len()
    }

    /// `CMD_GET_EULA_NATION_LIST`.
    pub fn write_list(&self, reply: &mut KvMessage) {
        let records: Vec<KvMessage> = self.nations.iter().map(Nation::to_record).collect();
        reply.set_num(NATION_LIST_NUM, records.len() as i64);
        reply.set_list(NATION_LIST, records);
    }

    /// `CMD_GET_EULA_NATION_LIST` in PES 2019's record shape.
    pub fn write_list_2019(&self, reply: &mut KvMessage) {
        let records: Vec<KvMessage> = self.nations.iter().map(Nation::to_record_2019).collect();
        reply.set_num(NATION_LIST_NUM, records.len() as i64);
        reply.set_list(NATION_LIST, records);
    }

    /// `CMD_GET_EULA_NATION_CODE`.
    ///
    /// `area_code` is written as an empty string because every observed entry
    /// says `has_area="NO"`, so there is no area to name.
    pub fn write_code(&self, reply: &mut KvMessage) {
        reply.set_text(NATION_CODE, &self.default_code);
        reply.set_text(AREA_CODE, "");
    }

    /// Whether a code the client sent back is one this server offered.
    pub fn offers(&self, code: &str) -> bool {
        self.nations.iter().any(|n| n.code == code)
    }
}

/// The value written for each list entry, for a caller inspecting a reply.
pub fn entry_of(reply: &KvMessage, index: usize) -> Option<&KvMessage> {
    match reply.get(NATION_LIST)? {
        KvValue::List(entries) => entries.get(index),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_carries_its_own_count() {
        let list = NationList::default();
        let mut reply = KvMessage::new();
        list.write_list(&mut reply);
        assert_eq!(reply.num(NATION_LIST_NUM), Some(list.len() as i64));
        assert_eq!(reply.list(NATION_LIST).map(<[_]>::len), Some(list.len()));
    }

    /// Every key the observed reply carries, on every entry.
    #[test]
    fn an_entry_carries_the_four_keys_that_were_observed() {
        let mut reply = KvMessage::new();
        NationList::default().write_list(&mut reply);
        let entry = entry_of(&reply, 0).expect("a first entry");
        assert_eq!(entry.text(HAS_AREA), Some("NO"));
        assert_eq!(entry.text(PRIVACY_KIND), Some(PRIVACY_POLICY));
        assert!(entry.text(NAME).is_some());
        assert!(entry.text(NATION_CODE).is_some());
    }

    #[test]
    fn the_default_code_is_one_the_list_actually_offers() {
        let list = NationList::default();
        let mut reply = KvMessage::new();
        list.write_code(&mut reply);
        let code = reply.text(NATION_CODE).expect("a nation code");
        assert!(list.offers(code), "{code} is not in the offered list");
    }

    #[test]
    fn a_deployment_can_replace_the_whole_list() {
        let list = NationList::new(vec![Nation::new("PL", "Poland")], "PL");
        let mut reply = KvMessage::new();
        list.write_list(&mut reply);
        assert_eq!(reply.num(NATION_LIST_NUM), Some(1));
        assert!(list.offers("PL"));
        assert!(!list.offers("GB"));
    }
}
