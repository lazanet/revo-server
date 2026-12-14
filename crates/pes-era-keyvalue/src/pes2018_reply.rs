//! The value type PES 2018's client reads each reply field as.
//!
//! The gate body is MessagePack and the client's generated decoders walk the
//! reply map member by member (READ, the PES 2018 decompile).
//! A member is taken by name and then by one of four reads, and the reads are
//! not interchangeable:
//!
//! - a number is taken only when the value is a MessagePack integer, otherwise
//!   it is 0, silently;
//! - a string is copied out of the value's pointer and length without a type
//!   check (`std::string::assign`, `FUN_1404a4a30`), so a number in a string
//!   field is read as a length with a stale pointer: harmless at 0, a wild read
//!   at anything else;
//! - an array is walked as `count` elements of 24 bytes from the value's
//!   pointer, so a string in an array field is read as elements of whatever
//!   follows it in the message buffer;
//! - a nested record is walked as `count` key/value pairs of 48 bytes, so a
//!   list of records where the client wants one record (the `player_data` of
//!   `CMD_GET_PLAYERLIST`) is read as garbage pairs.
//!
//! PES 2017 and PES 2021 are served from handlers that were written against
//! those titles' decoders, where several of these fields have another type
//! (`useable_team_id` is text there, `warn_kind` is a number on this server).
//! Rather than fork every handler, a reply bound for PES 2018 is conformed to
//! the type its own decoder reads, on the way to the wire: a number in a text
//! field becomes its decimal text, text in a number field becomes the number
//! (empty is 0), and a scalar in an array field becomes an empty array.
//!
//! Only fields whose decoder was read are listed; anything not listed passes
//! through as the handler wrote it. The address is the decoder function in the
//! PES 2018 image (base 0x140000000). Tags: READ means the type is taken from
//! that function's code.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use pes_proto::{KvMessage, KvValue, Title};

use crate::schema;

/// What the client's decoder does with a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    /// A string.
    Text,
    /// An integer (MessagePack types positive and negative).
    Int,
    /// An array of integers.
    IntArray,
    /// Not read for any use this server has, and sent nowhere.
    Unsent,
}

use Reads::{Int, IntArray, Text, Unsent};

/// One command's fields, with nested records addressed as `record.field`.
pub struct Decoder {
    pub command: &'static str,
    /// The decoder function in the PES 2018 image.
    pub address: u64,
    pub fields: &'static [(&'static str, Reads)],
}

/// `CMD_GET_PLAYERLIST` (0x141a231e0). `player_data` is one map, not a list;
/// the handler already sends it that way for the 2017 dialect.
const GET_PLAYERLIST: &[(&str, Reads)] = &[
    ("player_count", Int),
    ("player_data.pid", Int),
    ("player_data.date", Int),
    ("player_data.point", Int),
    ("player_data.name", Text),
    ("player_data.match_num", Int),
    ("player_data.division", Text),
    ("player_data.rating", Int),
];

/// `CMD_SET_CURRENTPLAYER` (0x141a521a0). `key` carries the AES session key as
/// base64 and `key_size` its length; this server keeps the plain frame
/// (`docs/pes2018-aes.md`), so `key` is not sent.
const SET_CURRENTPLAYER: &[(&str, Reads)] = &[
    ("useable_team_size", Int),
    ("useable_team_id", IntArray),
    ("mailcount", Int),
    ("newmail", Text),
    ("chat_probi", Text),
    ("camera_probi", Text),
    ("voice_probi", Text),
    ("band_probi", Text),
    ("green_ping", Int),
    ("green_band", Int),
    ("green_loss", Int),
    ("yellow_ping", Int),
    ("yellow_band", Int),
    ("yellow_loss", Int),
    ("red_ping", Int),
    ("red_band", Int),
    ("red_loss", Int),
    ("green_delay", Int),
    ("yellow_delay", Int),
    ("red_delay", Int),
    ("p2ptimeout", Int),
    ("lossframe_match", Int),
    ("invite_num", Int),
    ("check_lobbygame_ping_diff", Int),
    ("check_game_ping_max", Int),
    ("delay_frame_2players", Int),
    ("delay_frame_4players", Int),
    ("max_input_delay_frames", Int),
    ("key", Unsent),
];

/// `CMD_GET_PLAYERINFO` (0x141afde30). `manner`, `hometown` and `psn_user_id`
/// are nested documents the handler leaves out.
const GET_PLAYERINFO: &[(&str, Reads)] = &[
    ("name", Text),
    ("intro", Text),
    ("disconnect_rate", Text),
    ("favoriteTeam", Text),
    ("favoritePlayer", Text),
    ("rankmatch_stats.division", Text),
    ("myclub_stats.division", Text),
    ("myclub_coach_stats.division", Text),
    ("regist_team_info.team_name", Text),
    ("regist_team_info.label", Text),
    ("regist_team_info.base_team_id", Int),
    ("regist_team_info.nation_id", Int),
];

/// `CMD_GET_SERVER_ENV` (0x141b0f160).
const GET_SERVER_ENV: &[(&str, Reads)] = &[
    ("normalend_all_rate_level", Int),
    ("normalend_10_rate_level", Int),
    ("manner_warning_at_login", Text),
    ("manner_warning_at_result", Text),
    ("ntl_allow_rtt_peak", Int),
    ("ntl_allow_rtt_avg", Int),
    ("proto_opt", Text),
    ("max_division", Text),
    ("teamlobby_game_rating_border_normal", Int),
    ("teamlobby_game_rating_border_hard", Int),
    ("matching_retry_max", Int),
    ("ps3_use_http_only", Text),
    ("cheat_border_time", Int),
    ("is_revision_check", Text),
    ("quality_check_wait_sec", Int),
    ("trigger_keep_alive", Int),
    ("matchrejectpid_max", Int),
    ("match_client_timeout_load_timeout", Int),
    ("match_client_timeout_long_outofplay", Int),
    ("match_client_timeout_init_not_end", Int),
    ("match_client_timeout_cmd_lack", Int),
    ("is_check_myclub_level", Text),
    ("log_update_level", Int),
];

/// `CMD_GET_MANNER_WARN` (0x141a21450): `warn_kind` is copied as a string.
const GET_MANNER_WARN: &[(&str, Reads)] = &[("warn_kind", Text)];

/// `CMD_GET_MATCH_ANALYZE_ENV` (0x1418f91c0): five arrays, where PES 2017's
/// decoder has scalars.
const GET_MATCH_ANALYZE_ENV: &[(&str, Reads)] = &[
    ("posession", IntArray),
    ("passtype", IntArray),
    ("deffence", IntArray),
    ("match_up", IntArray),
    ("favorite_play", IntArray),
    ("favorite_play_rate", Int),
];

/// `CMD_GET_STORE_TRANSACTION_STATE` (0x141b059d0). The three ids are 64-bit
/// integers here.
const GET_STORE_TRANSACTION_STATE: &[(&str, Reads)] = &[
    ("state", Text),
    ("product_id", Int),
    ("use_num", Int),
    ("possession_num", Int),
    ("live_transaction_id", Text),
    ("transaction_id", Int),
    ("used_present_product_id_list", IntArray),
    ("used_present_product_id_list_num", Int),
    ("steam_order_id", Int),
];

/// `CMD_GET_GP_ACHIEVEMENT` (0x1419bd0b0).
const GET_GP_ACHIEVEMENT: &[(&str, Reads)] = &[
    ("all_gp", Int),
    ("all_achievement_bit_array", IntArray),
    ("pes_point", Int),
];

/// `CMD_GET_QUICKMATCHOPTION` (0x141a246b0): six strings.
const GET_QUICKMATCHOPTION: &[(&str, Reads)] = &[
    ("is_pass_level", Text),
    ("rating_level", Text),
    ("ping_level", Text),
    ("team_class", Text),
    ("is_league", Text),
    ("is_team_power_lv", Text),
];

/// `CMD_GET_MATCHID` (0x1418c8c70).
const GET_MATCHID: &[(&str, Reads)] = &[("match_id", Text)];

pub const DECODERS: &[Decoder] = &[
    Decoder {
        command: "CMD_GET_PLAYERLIST",
        address: 0x141a231e0,
        fields: GET_PLAYERLIST,
    },
    Decoder {
        command: "CMD_SET_CURRENTPLAYER",
        address: 0x141a521a0,
        fields: SET_CURRENTPLAYER,
    },
    Decoder {
        command: "CMD_GET_PLAYERINFO",
        address: 0x141afde30,
        fields: GET_PLAYERINFO,
    },
    Decoder {
        command: "CMD_GET_SERVER_ENV",
        address: 0x141b0f160,
        fields: GET_SERVER_ENV,
    },
    Decoder {
        command: "CMD_GET_MANNER_WARN",
        address: 0x141a21450,
        fields: GET_MANNER_WARN,
    },
    Decoder {
        command: "CMD_GET_MATCH_ANALYZE_ENV",
        address: 0x1418f91c0,
        fields: GET_MATCH_ANALYZE_ENV,
    },
    Decoder {
        command: "CMD_GET_STORE_TRANSACTION_STATE",
        address: 0x141b059d0,
        fields: GET_STORE_TRANSACTION_STATE,
    },
    Decoder {
        command: "CMD_GET_GP_ACHIEVEMENT",
        address: 0x1419bd0b0,
        fields: GET_GP_ACHIEVEMENT,
    },
    Decoder {
        command: "CMD_GET_QUICKMATCHOPTION",
        address: 0x141a246b0,
        fields: GET_QUICKMATCHOPTION,
    },
    Decoder {
        command: "CMD_GET_MATCHID",
        address: 0x1418c8c70,
        fields: GET_MATCHID,
    },
];

fn decoder_of(command: &str) -> Option<&'static Decoder> {
    DECODERS.iter().find(|d| d.command == command)
}

/// The value as the field's type wants it. `None` removes the field.
fn conform_value(value: &KvValue, reads: Reads) -> Option<KvValue> {
    match (reads, value) {
        (Unsent, _) => None,
        (Text, KvValue::Number(n)) => Some(KvValue::Text(n.to_string())),
        (Text, KvValue::Bool(b)) => Some(KvValue::Text(u8::from(*b).to_string())),
        (Int, KvValue::Text(s)) => Some(KvValue::Number(s.trim().parse().unwrap_or(0))),
        (Int, KvValue::Bool(b)) => Some(KvValue::Number(i64::from(*b))),
        (IntArray, KvValue::Text(_) | KvValue::Number(_) | KvValue::Bool(_) | KvValue::List(_)) => {
            Some(KvValue::Array(Vec::new()))
        }
        _ => Some(value.clone()),
    }
}

fn conform_record(record: &KvMessage, prefix: &str, fields: &[(&str, Reads)]) -> KvMessage {
    let mut out = KvMessage::new();
    for (key, value) in record.iter() {
        let path = if prefix.is_empty() {
            key.to_string()
        } else {
            format!("{prefix}.{key}")
        };
        let reads = fields.iter().find(|(f, _)| *f == path).map(|(_, r)| *r);
        let nested = fields.iter().any(|(f, _)| {
            f.strip_prefix(path.as_str())
                .is_some_and(|r| r.starts_with('.'))
        });
        let kept = match (value, reads) {
            (KvValue::Record(inner), None) if nested => {
                Some(KvValue::Record(conform_record(inner, &path, fields)))
            }
            (_, Some(reads)) => conform_value(value, reads),
            (_, None) => Some(value.clone()),
        };
        if let Some(kept) = kept {
            insert(&mut out, key, kept);
        }
    }
    out
}

fn insert(message: &mut KvMessage, key: &str, value: KvValue) {
    match value {
        KvValue::Number(n) => message.set_num(key, n),
        KvValue::Bool(b) => message.set_bool(key, b),
        KvValue::Text(s) => message.set_text(key, &s),
        KvValue::List(l) => message.set_list(key, l),
        KvValue::Record(r) => message.set_record(key, r),
        KvValue::Array(a) => message.set_array(key, a),
    };
}

/// A reply bound for a PES 2018 client, with every listed field in the type its
/// decoder reads. Replies to commands without a listed decoder are unchanged.
pub fn conform(reply: &KvMessage) -> KvMessage {
    let Some(command) = reply.command() else {
        return reply.clone();
    };
    match decoder_of(command) {
        Some(decoder) => conform_record(reply, "", decoder.fields),
        None => reply.clone(),
    }
}

/// The derived storage types of every PES 2018 reply field, one table per
/// command. INFERRED from call patterns in the decoders
/// (`tools/pes2018-decoder-types.py`), verified against the decompiled
/// decoders above (97 of 98 fields agree; the miss is a one-key decoder).
const DECODER_TYPES: &str = include_str!("../../../corpus/pes2018/reference/decoder-types.txt");

/// A field name's type within one command, nested records included. A name
/// that two branches of one command read as different types is left out, and
/// so is every record or list: those are never converted.
type NameTypes = BTreeMap<String, Reads>;

fn derived() -> &'static BTreeMap<String, NameTypes> {
    static TABLE: OnceLock<BTreeMap<String, NameTypes>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut out = BTreeMap::new();
        for (command, schema) in schema::parse(DECODER_TYPES) {
            let mut kinds: BTreeMap<String, Option<Reads>> = BTreeMap::new();
            for (name, ty) in schema.reads {
                if ["msgid", "rqid", "result"].contains(&name.as_str()) {
                    continue;
                }
                let kind = match ty.as_deref() {
                    Some("text") => Some(Text),
                    Some("number") => Some(Int),
                    Some("int-array") => Some(IntArray),
                    _ => None,
                };
                // A name seen twice with different kinds is ambiguous.
                kinds
                    .entry(name)
                    .and_modify(|k| {
                        if *k != kind {
                            *k = None;
                        }
                    })
                    .or_insert(kind);
            }
            let types: NameTypes = kinds
                .into_iter()
                .filter_map(|(n, k)| k.map(|k| (n, k)))
                .collect();
            out.insert(command, types);
        }
        out
    })
}

/// A scalar value moved to the type the field is read as. A list or a record
/// is left alone: the table cannot tell a list of records from a scalar array
/// in every case, and replacing a container loses its content.
fn conform_scalar(value: &KvValue, reads: Reads) -> Option<KvValue> {
    match (reads, value) {
        (Text, KvValue::Number(_) | KvValue::Bool(_))
        | (Int, KvValue::Text(_) | KvValue::Bool(_))
        | (IntArray, KvValue::Text(_) | KvValue::Number(_) | KvValue::Bool(_)) => {
            conform_value(value, reads)
        }
        _ => Some(value.clone()),
    }
}

fn conform_derived(record: &KvMessage, types: &NameTypes) -> KvMessage {
    let mut out = KvMessage::new();
    for (key, value) in record.iter() {
        let kept = match (value, types.get(key)) {
            (KvValue::Record(inner), _) => Some(KvValue::Record(conform_derived(inner, types))),
            (KvValue::List(items), _) => Some(KvValue::List(
                items.iter().map(|i| conform_derived(i, types)).collect(),
            )),
            (_, Some(reads)) => conform_scalar(value, *reads),
            (_, None) => Some(value.clone()),
        };
        if let Some(kept) = kept {
            insert(&mut out, key, kept);
        }
    }
    out
}

/// The envelope fields every reply carries; never dropped.
const ENVELOPE: &[&str] = &[
    "msg",
    "msgid",
    "rqid",
    "result",
    "svrtype",
    "client",
    crate::service::ANSWERS,
];

/// The field names PES 2018's decoder for `command` reads, at any depth, or
/// `None` when the schema lists nothing beyond the envelope: such a command's
/// decoder may be a shared helper the extractor skipped, and pruning against
/// an empty list would remove everything.
fn read_names(command: &str) -> Option<Vec<&'static str>> {
    read_names_for(Title::Pes2018, command)
}

/// [`read_names`] for another title's decoders.
fn read_names_for(title: Title, command: &str) -> Option<Vec<&'static str>> {
    let schema = schema::for_title(title)?.get(command)?;
    let names: Vec<&'static str> = schema.reads.iter().map(|(n, _)| n.as_str()).collect();
    if names.iter().all(|n| ENVELOPE.contains(n)) {
        None
    } else {
        Some(names)
    }
}

/// `record` without the fields (at any depth) that `reads` does not name. A
/// field no decoder of the command names is never read, so sending it only
/// costs bytes and, if the client's walker meets it where it expects another
/// key, a wrong turn.
fn prune(record: &KvMessage, reads: &[&str], path: &str, dropped: &mut Vec<String>) -> KvMessage {
    let mut out = KvMessage::new();
    for (key, value) in record.iter() {
        let here = if path.is_empty() {
            key.to_string()
        } else {
            format!("{path}.{key}")
        };
        if !ENVELOPE.contains(&key) && !reads.contains(&key) {
            dropped.push(here);
            continue;
        }
        let kept = match value {
            KvValue::Record(inner) => KvValue::Record(prune(inner, reads, &here, dropped)),
            KvValue::List(items) => KvValue::List(
                items
                    .iter()
                    .map(|i| prune(i, reads, &here, dropped))
                    .collect(),
            ),
            other => other.clone(),
        };
        insert(&mut out, key, kept);
    }
    out
}

/// The paths of the fields of `reply` that PES 2018's decoder for the command
/// does not read. Empty for a command the schema lists no fields for.
pub fn unread_fields(reply: &KvMessage) -> Vec<String> {
    let mut dropped = Vec::new();
    if let Some(reads) = reply.command().and_then(read_names) {
        prune(reply, &reads, "", &mut dropped);
    }
    dropped
}

/// A reply bound for `title`. PES 2018 gets the audited decoders, the derived
/// type table for every other command, and no field its decoder does not
/// read. PES 2019 keeps the audited decoders only: its own decoders have not
/// been typed.
///
/// PES 2014 gets the same pruning against its own schema and nothing else:
/// the generated decoders of its image are the ones its schema lists, and none
/// has been typed, so no value is converted (the JSON body carries the value
/// types the handlers chose).
pub fn conform_for(title: Title, reply: &KvMessage) -> KvMessage {
    if title == Title::Pes2014 {
        let Some(command) = reply.command() else {
            return reply.clone();
        };
        let Some(reads) = read_names_for(title, command) else {
            return reply.clone();
        };
        let mut out = prune(reply, &reads, "", &mut Vec::new());
        // A list the decoder reads beside its count (`x_num` and `x`) is
        // written as an empty list and a zero when the handler had nothing,
        // so a command that is only acknowledged still has the shape its
        // decoder walks. INFERRED: the pairing is the naming convention of the
        // generated decoders in every title of the family; an absent key and
        // an empty list both leave the client with nothing to show.
        if out.text(crate::envelope::RESULT) == Some("NOERR") {
            for count in reads.iter().filter(|n| n.ends_with("_num")) {
                let list = &count[..count.len() - 4];
                if reads.contains(&list) && out.get(count).is_none() && out.get(list).is_none() {
                    out.set_num(count, 0);
                    out.set_list(list, Vec::new());
                }
            }
        }
        return out;
    }
    let audited = conform(reply);
    if title != Title::Pes2018 {
        return audited;
    }
    let typed = match reply.command().and_then(|c| derived().get(c)) {
        Some(types) => conform_derived(&audited, types),
        None => audited,
    };
    match reply.command().and_then(read_names) {
        Some(reads) => prune(&typed, &reads, "", &mut Vec::new()),
        None => typed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_text("msg", command).set_text("result", "NOERR");
        m
    }

    #[test]
    fn a_number_in_a_string_field_becomes_its_text() {
        let mut m = reply("CMD_GET_MANNER_WARN");
        m.set_num("warn_kind", 0);
        assert_eq!(conform(&m).text("warn_kind"), Some("0"));
    }

    #[test]
    fn text_in_an_array_field_becomes_an_empty_array() {
        let mut m = reply("CMD_SET_CURRENTPLAYER");
        m.set_text("useable_team_id", "0");
        assert_eq!(conform(&m).array("useable_team_id"), Some(&[][..]));
    }

    #[test]
    fn the_session_key_is_not_sent() {
        let mut m = reply("CMD_SET_CURRENTPLAYER");
        m.set_text("key", "0");
        assert!(conform(&m).get("key").is_none());
    }

    #[test]
    fn empty_text_in_a_number_field_is_zero() {
        let mut m = reply("CMD_GET_STORE_TRANSACTION_STATE");
        m.set_text("transaction_id", "")
            .set_text("steam_order_id", " 42 ");
        let c = conform(&m);
        assert_eq!(c.num("transaction_id"), Some(0));
        assert_eq!(c.num("steam_order_id"), Some(42));
    }

    #[test]
    fn nested_fields_are_conformed_by_path() {
        let mut team = KvMessage::new();
        team.set_num("label", 0).set_text("name", "kept");
        let mut m = reply("CMD_GET_PLAYERINFO");
        m.set_record("regist_team_info", team);
        let c = conform(&m);
        let t = c.record("regist_team_info").expect("record");
        assert_eq!(t.text("label"), Some("0"));
        assert_eq!(t.text("name"), Some("kept"));
    }

    #[test]
    fn pes2014_replies_keep_only_what_its_decoder_reads_and_walk_an_empty_list() {
        let mut m = reply("CMD_GET_BEGINNERRATING");
        m.set_num("not_a_field", 3);
        let c = conform_for(Title::Pes2014, &m);
        assert!(c.get("not_a_field").is_none());
        assert_eq!(c.num("rating_list_num"), Some(0));
        assert_eq!(c.list("rating_list"), Some(&[][..]));
        // A refusal is not shaped, and a list the handler filled is kept.
        let mut refused = reply("CMD_GET_BEGINNERRATING");
        refused.set_text("result", "ERR_REFUSED");
        assert!(conform_for(Title::Pes2014, &refused)
            .get("rating_list")
            .is_none());
        let mut full = reply("CMD_GET_BEGINNERRATING");
        full.set_num("rating_list_num", 1)
            .set_list("rating_list", vec![KvMessage::new()]);
        assert_eq!(
            conform_for(Title::Pes2014, &full).num("rating_list_num"),
            Some(1)
        );
    }

    #[test]
    fn unlisted_commands_and_fields_pass_through() {
        let mut m = reply("CMD_SEND_HEARTBEAT");
        m.set_num("whatever", 3);
        assert_eq!(conform(&m), m);
        let mut p = reply("CMD_GET_MANNER_WARN");
        p.set_num("other", 3);
        assert_eq!(conform(&p).num("other"), Some(3));
    }
}
