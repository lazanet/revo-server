//! The server list: where a client goes after the gate.
//!
//! This is the reply that decides whether a client of this era can get anywhere.
//! It answers `CMD_GET_SVRLIST`, and everything after the gate depends on it,
//! because a client of this era discovers every other service from it and
//! reconnects rather than opening parallel connections.
//!
//! # What is known, and how well
//!
//! **The field names are established.** The client's real parser for this
//! response, `FUN_0076b2a0` in the PES 2010 binary, was decompiled and reads
//! exactly these:
//!
//! | Field | What it is |
//! |---|---|
//! | `server_num` | How many entries follow |
//! | `svrtype` | Which context this entry serves. See [`crate::context`] |
//! | `svrname` | Display name |
//! | `svraddr` | Address the client connects to |
//! | `svrport` | Port |
//! | `max_player_num` | Capacity |
//! | `player_num` | Current occupancy |
//! | `svrgid` | A group id. What it groups is not established |
//!
//! **The client drops entries it has no use for.** It forwards only those whose
//! `svrtype` is `MENU`, `ACCOUNT` or `VDPCHAT`. An entry for `GATE` or `LOBBY`
//! is parsed and discarded, so sending one is harmless and pointless.
//!
//! **The shape is verified too, and it replaces a guess.** This module used to
//! infer the per-entry encoding as an indexed key and offer three spellings as a
//! configuration choice, because the reverse engineering described those keys as
//! built at runtime. A recorded PES 2013 session showed all three were
//! wrong: the real form is a nested literal, `svrlist=[{k=v,...},{...}]`, which
//! `pes_proto::kv` now carries in its grammar.
//!
//! # Why this is now the default
//!
//! It was opt-in while the spelling was a guess, on the reasoning that a list
//! with the wrong syntax sends a client nowhere while looking like it worked,
//! where a refusal at least fails along a branch the client has code for. That
//! reasoning was right and no longer applies: the shape has been seen coming out
//! of a working server for this generation.

use pes_proto::KvMessage;

use crate::context::Context;

/// Field carrying the number of entries.
pub const SERVER_NUM: &str = "server_num";

/// How a list of records is spelled.
///
/// **Verified, and it replaces a guess.** This was an `IndexSyntax` enum offering
/// `svrlist[0].svrtype`, `svrlist.0.svrtype` and `svrlist0.svrtype` as a
/// configuration choice, because the reverse engineering described the per-entry
/// keys as built at runtime and nobody knew which spelling that produced.
///
/// A recorded PES 2013 session showed all three were wrong. The real
/// form is a nested literal, and `pes_proto::kv` now has it in the grammar:
///
/// ```text
/// server_num=6,svrlist=[{svrtype="GATE",svrname="Gate",svrport=28017,...},{...}]
/// ```
///
/// So there is nothing left to configure here, which is the best outcome a seam
/// can have.
/// One entry in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateServer {
    pub context: Context,
    pub name: String,
    /// The address a client on the far side of a NAT has to reach, so it is the
    /// deployment's advertised address and not anything read off a socket.
    pub address: String,
    pub port: u16,
    pub max_players: u32,
    pub players: u32,
    /// Grouping id. What it groups is not established, so it is carried and not
    /// interpreted; zero is what a deployment with one group sends.
    pub group: u32,
}

impl GateServer {
    pub fn new(context: Context, name: &str, address: &str, port: u16) -> Self {
        Self {
            context,
            name: name.to_string(),
            address: address.to_string(),
            port,
            max_players: 1000,
            players: 0,
            group: 0,
        }
    }

    pub fn with_occupancy(mut self, players: u32, max_players: u32) -> Self {
        self.players = players;
        self.max_players = max_players;
        self
    }

    /// Whether the client keeps this entry.
    ///
    /// It forwards only `MENU`, `ACCOUNT` and `VDPCHAT`. An entry for anything
    /// else is parsed and dropped, so this is not a rule we are imposing: it is
    /// one the client already has, named here so a deployment can be told its
    /// entry will be ignored rather than finding out from a client that goes
    /// quiet.
    pub fn is_forwarded(&self) -> bool {
        matches!(
            self.context,
            Context::Menu | Context::Account | Context::Chat
        )
    }
}

/// Field name suffixes, in the order the parser reads them.
const NAME: &str = "svrname";
const ADDR: &str = "svraddr";
const PORT: &str = "svrport";
const MAX_PLAYERS: &str = "max_player_num";
const PLAYERS: &str = "player_num";
const GROUP: &str = "svrgid";

/// The list this deployment serves, and how to spell it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerListReply {
    pub entries: Vec<GateServer>,
    /// The array's own name. Only used to build per-entry keys.
    pub list_name: String,
}

impl Default for ServerListReply {
    /// An empty list, still under the name the client reads.
    ///
    /// Deriving this gave an empty list name, so an empty reply wrote its
    /// entries under `""` and the client would have found no list at all.
    fn default() -> Self {
        Self::new(Vec::new())
    }
}

impl ServerListReply {
    pub fn new(entries: Vec<GateServer>) -> Self {
        Self {
            entries,
            list_name: "svrlist".into(),
        }
    }

    /// Entries the client will actually keep. See [`GateServer::is_forwarded`].
    pub fn forwarded(&self) -> impl Iterator<Item = &GateServer> {
        self.entries.iter().filter(|e| e.is_forwarded())
    }

    /// Write the list into a reply.
    ///
    /// Every entry is written, including ones the client drops. Filtering them
    /// out here would make `server_num` disagree with what a deployment
    /// configured, and the client's own filter already handles it.
    /// Write the list in the 2021 generation's form.
    ///
    /// Observed differences from the older form, in the recorded session's reply:
    /// there is no `svrname`, and every entry names the same port, because that
    /// generation multiplexes its contexts onto one listener instead of giving
    /// each its own. See `corpus/pes2021/raw/gate-session-2026-09-14.jsonl`.
    pub fn write_into_2021(&self, reply: &mut KvMessage) {
        self.write_entries(reply, false)
    }

    pub fn write_into(&self, reply: &mut KvMessage) {
        self.write_entries(reply, true)
    }

    fn write_entries(&self, reply: &mut KvMessage, with_name: bool) {
        reply.set_num(SERVER_NUM, self.entries.len() as i64);
        let records = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let mut record = KvMessage::new();
                record.set_text(crate::envelope::SVRTYPE, entry.context.svrtype());
                if with_name {
                    record.set_text(NAME, &entry.name);
                }
                record.set_text(ADDR, &entry.address);
                record.set_num(PORT, entry.port as i64);
                record.set_num(MAX_PLAYERS, entry.max_players as i64);
                record.set_num(PLAYERS, entry.players as i64);
                // One-based and sequential in the recorded session's output,
                // which is the only evidence anyone has for what this groups.
                record.set_num(
                    GROUP,
                    if entry.group == 0 {
                        i as u32 + 1
                    } else {
                        entry.group
                    } as i64,
                );
                record
            })
            .collect();
        reply.set_list(&self.list_name, records);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn three() -> ServerListReply {
        ServerListReply::new(vec![
            GateServer::new(Context::Account, "ACCOUNT", "10.0.0.1", 28011),
            GateServer::new(Context::Menu, "Rust", "10.0.0.1", 28012).with_occupancy(3, 500),
            GateServer::new(Context::Chat, "CHAT", "10.0.0.1", 28013),
        ])
    }

    #[test]
    fn every_field_the_client_parser_reads_is_written() {
        let mut reply = KvMessage::new();
        three().write_into(&mut reply);
        assert_eq!(reply.num(SERVER_NUM), Some(3));
        let list = reply.list("svrlist").expect("a list of records");
        assert_eq!(list.len(), 3);
        for field in [
            NAME,
            ADDR,
            PORT,
            MAX_PLAYERS,
            PLAYERS,
            GROUP,
            crate::envelope::SVRTYPE,
        ] {
            assert!(
                list[1].get(field).is_some(),
                "{field} missing; the client reads it"
            );
        }
    }

    #[test]
    fn an_entry_carries_the_values_it_was_configured_with() {
        let mut reply = KvMessage::new();
        three().write_into(&mut reply);
        let list = reply.list("svrlist").expect("a list");
        assert_eq!(list[1].text("svrtype"), Some("MENU"));
        assert_eq!(list[1].text("svrname"), Some("Rust"));
        assert_eq!(list[1].text("svraddr"), Some("10.0.0.1"));
        assert_eq!(list[1].num("svrport"), Some(28012));
        assert_eq!(list[1].num("player_num"), Some(3));
        assert_eq!(list[1].num("max_player_num"), Some(500));
        // One-based and sequential, which is what the recorded session carries.
        assert_eq!(list[1].num("svrgid"), Some(2));
    }

    /// The shape, verified against a recorded session. This replaces a
    /// test that asserted three possible index spellings, all of which were wrong.
    #[test]
    fn the_list_is_a_nested_literal_and_not_an_indexed_key() {
        let mut reply = KvMessage::new();
        three().write_into(&mut reply);
        let payload = reply.to_payload();
        assert!(payload.contains("svrlist=[{"), "{payload}");
        assert!(!payload.contains("svrlist[0]"), "{payload}");
        assert!(
            payload.contains("server_num=3"),
            "the count sits outside the list"
        );
    }

    /// The client keeps three of the five contexts and drops the rest. This is
    /// its rule, not ours.
    #[test]
    fn only_the_three_contexts_the_client_keeps_are_forwarded() {
        for context in [Context::Menu, Context::Account, Context::Chat] {
            assert!(
                GateServer::new(context, "n", "a", 1).is_forwarded(),
                "{context} is one the client keeps",
            );
        }
        for context in [Context::Gate, Context::Lobby] {
            assert!(
                !GateServer::new(context, "n", "a", 1).is_forwarded(),
                "{context} is one the client drops",
            );
        }
    }

    /// An entry the client drops is still written, so `server_num` agrees with
    /// what the deployment configured.
    #[test]
    fn a_dropped_entry_is_still_counted_and_written() {
        let list = ServerListReply::new(vec![
            GateServer::new(Context::Lobby, "LOBBY", "10.0.0.1", 28014),
            GateServer::new(Context::Menu, "Rust", "10.0.0.1", 28012),
        ]);
        assert_eq!(list.forwarded().count(), 1);
        let mut reply = KvMessage::new();
        list.write_into(&mut reply);
        assert_eq!(reply.num(SERVER_NUM), Some(2));
        assert_eq!(
            reply.list("svrlist").unwrap()[0].text("svrtype"),
            Some("LOBBY")
        );
    }

    #[test]
    fn an_empty_list_is_a_count_of_zero_and_no_entries() {
        let mut reply = KvMessage::new();
        ServerListReply::default().write_into(&mut reply);
        assert_eq!(reply.num(SERVER_NUM), Some(0));
        assert_eq!(reply.list("svrlist"), Some(&[][..]));
    }
}
