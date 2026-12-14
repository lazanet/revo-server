//! Every PES 2013 reply, checked against the field types read out of the
//! client, in one pass.
//!
//! The per-command tests each cover one reply, and each was written after a
//! retail client rejected that reply - one screen, one run, one fix. The
//! vocabulary extracted from the memory dump types 211 commands, so the same
//! check can be made against all of them at once, and a mismatch found here
//! costs nothing to fix instead of a boot and a drive to the screen that shows
//! it.
//!
//! **Only disagreement is a failure.** The extractor tags a field by which
//! setter the code hands it to, and says so: "a field with no side had no
//! helper call near it". `CMD_GET_BLOCKLIST` is the plain case - the client
//! demonstrably reads a list of blocks, and the schema records only a `sends:`
//! line for it. So a field the schema does not name proves nothing and is
//! reported rather than asserted on. A field it does name and we send as
//! another type is unambiguous, and that is what fails.

use pes_era_keyvalue::account::{AccountHandler, ACCOUNT_COMMANDS};
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::gate::{GateHandler, GATE_COMMANDS};
use pes_era_keyvalue::gateinfo::{GateInfo, InformationItem, UrlEntry};
use pes_era_keyvalue::menu::{MenuHandler, MENU_COMMANDS};
use pes_era_keyvalue::pes2013_menu::{Pes2013MenuHandler, PES2013_MENU_COMMANDS};
use pes_era_keyvalue::room::{RoomHandler, ROOM_COMMANDS};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::{KvMessage, KvValue};
use pes_proto::Title;
use std::collections::HashMap;

/// Every frame a handler produces for one command: the acknowledgement and the
/// frames that follow it.
///
/// A list command answers with a bare result and then sends the list in its own
/// frames, so checking only what `answer` returns misses every entry field in
/// the protocol - which is most of them.
fn frames_for(handler: &dyn ContextHandler, command: &str) -> Vec<KvMessage> {
    let request = request_for(command);
    let Some(reply) = handler.answer(&request) else {
        return Vec::new();
    };
    let mut out = handler.follow_up(&request, &reply);
    out.insert(0, reply);
    out
}

/// Every handler a PES 2013 client reaches, with the commands it declares.
///
/// The menu is where a client lands; the lobby is where it goes next, and its
/// replies are the ones a session exercises after the menu. Checking one
/// handler leaves the rest to be found a screen at a time, which is the loop
/// this file exists to shorten.
fn handlers() -> Vec<(Box<dyn ContextHandler>, &'static [&'static str])> {
    vec![
        (Box::new(MenuHandler::default()), MENU_COMMANDS),
        // This generation's own replies, whose field names and types were read
        // from the same binary this test checks against. See
        // `pes_era_keyvalue::pes2013_menu`.
        (
            Box::new(Pes2013MenuHandler::default()),
            PES2013_MENU_COMMANDS,
        ),
        // A player's own records, read back empty, which is every key a read
        // writes before anything is saved.
        (
            Box::new(
                pes_era_keyvalue::pes2013_settings::Pes2013Settings::enabled(
                    Default::default(),
                    Default::default(),
                ),
            ),
            pes_era_keyvalue::pes2013_settings::PES2013_SETTINGS_COMMANDS,
        ),
        (Box::new(RoomHandler::default()), ROOM_COMMANDS),
        (
            Box::new(AccountHandler::for_title(Title::Pes2013)),
            ACCOUNT_COMMANDS,
        ),
        // Filled rather than defaulted, because an empty list writes no keys and
        // a handler that answers nothing passes every check here. `present` sat
        // in the information list for as long as the gate was left out.
        (
            Box::new(
                GateHandler::for_title(Title::Pes2013).with_info(
                    GateInfo::default()
                        .with_information(vec![InformationItem::new(1, 0, "subject", "body")])
                        .with_urls(vec![UrlEntry::new("PATCH", "http://example.invalid/p")]),
                ),
            ),
            GATE_COMMANDS,
        ),
    ]
}

/// Commands whose `reads:` set is shared with another command's, dropped.
///
/// The gate parses several commands in one function, and the extractor
/// attributes by proximity, so each of those commands gets the whole function's
/// field set. `CMD_GET_SVRVERSION` and `CMD_GET_URLLIST` come out with identical
/// `reads:` blocks, both claiming `svrlist`, which neither reply carries. Half
/// the commands with a `reads:` set share it with at least one other, and a set
/// that describes several commands describes none of them.
///
/// This costs real coverage. It is still the only honest reading, because the
/// alternative is asserting a type the extractor never established.
fn drop_shared_attributions(
    mut schema: HashMap<String, HashMap<String, String>>,
) -> HashMap<String, HashMap<String, String>> {
    let mut seen: HashMap<Vec<(String, String)>, Vec<String>> = HashMap::new();
    for (command, fields) in &schema {
        let mut key: Vec<(String, String)> =
            fields.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        key.sort();
        seen.entry(key).or_default().push(command.clone());
    }
    for commands in seen.values() {
        if commands.len() > 1 {
            for command in commands {
                schema.remove(command);
            }
        }
    }
    schema
}

/// The dump schema, as `command -> field -> text|number|record`.
///
/// A different shape from `corpus/pes2021/reference/command-schema.txt`, which
/// puts a command's fields on one line: this one is a block per command with
/// `sends:`, `reads:` and `unclassified:` sections, one field per line. Only
/// `reads:` is consulted, because `sends:` describes the request encoder and
/// says nothing about what a reply may carry.
fn reply_types() -> HashMap<String, HashMap<String, String>> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/pes2013/reference/command-schema-from-dump.txt"
    );
    let text = std::fs::read_to_string(path).expect("the corpus file is tracked in git");

    let mut out: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut command = String::new();
    let mut in_reads = false;
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if !line.starts_with(' ') {
            command = line.trim_end().to_string();
            in_reads = false;
            continue;
        }
        let trimmed = line.trim();
        if trimmed.ends_with(':') && !trimmed.contains(' ') {
            in_reads = trimmed == "reads:";
            continue;
        }
        if in_reads {
            if let Some((name, kind)) = trimmed.split_once(':') {
                out.entry(command.clone())
                    .or_default()
                    .insert(name.to_string(), kind.to_string());
            }
        }
    }
    out
}

/// Walk a message and its nested records, reporting the wire type of each key.
fn wire_types(message: &KvMessage, into: &mut Vec<(String, &'static str)>) {
    for (key, value) in message.iter() {
        let kind = match value {
            KvValue::Text(_) => "text",
            KvValue::Number(_) => "number",
            KvValue::Bool(_) => "bool",
            KvValue::Record(nested) => {
                into.push((key.to_string(), "nested"));
                wire_types(nested, into);
                continue;
            }
            KvValue::List(records) => {
                into.push((key.to_string(), "nested"));
                for record in records {
                    wire_types(record, into);
                }
                continue;
            }
            _ => "other",
        };
        into.push((key.to_string(), kind));
    }
}

/// A request with every key any of these handlers looks for.
///
/// Handlers that need a player read `pid` or `my_pid`; a reply that is never
/// produced checks nothing, so the request is generous rather than minimal.
fn request_for(command: &str) -> KvMessage {
    let mut request = KvMessage::new();
    request
        .set_text("msg", command)
        .set_num("rqid", 1)
        .set_num("pid", 7)
        .set_num("my_pid", 7)
        .set_text("lang", "EN")
        .set_text("name", "tester");
    request
}

/// Fields whose type the schema gets wrong, settled by reading the parser.
///
/// The schema is built by attributing a field to the reader it sits near, and
/// for a field inside a grouped sub-parse that attribution comes out as
/// `record`. Decompiling the parser the command's own state machine calls
/// settles it instead, and these two are not records:
///
/// `CMD_GET_PLAYERINFO`'s state machine at `0x5a9a60` calls `FUN_005a8970`.
/// Run under emulation on our reply (tools/pes13/emu), it reads `manner` as
/// text, parses that as a record, and reads `fairplay_num`, `manner` and
/// `disconnect_rate` from inside it - so on the wire `manner` is a nested
/// record and the other two are its fields. It reads `area` through the number
/// getter, and `rank` too. The schema calls both text, attributed by proximity.
///
/// An entry here is a claim that the parser was read or run. Nothing else
/// belongs in it.
const PARSER_OVERRULES_THE_SCHEMA: &[(&str, &str)] = &[
    ("CMD_GET_PLAYERINFO", "fairplay_num"),
    ("CMD_GET_PLAYERINFO", "disconnect_rate"),
    ("CMD_GET_PLAYERINFO", "manner"),
    ("CMD_GET_PLAYERINFO", "area"),
    ("CMD_GET_PLAYERINFO", "rank"),
];

#[test]
fn no_pes2013_reply_contradicts_the_clients_own_field_types() {
    let schema = drop_shared_attributions(reply_types());

    let mut wrong: Vec<String> = Vec::new();
    let mut answered = 0usize;
    for (handler, commands) in handlers() {
        for command in commands {
            let frames = frames_for(handler.as_ref(), command);
            if frames.is_empty() {
                continue;
            }
            answered += 1;
            let Some(expected) = schema.get(*command) else {
                continue;
            };

            let mut ours = Vec::new();
            for frame in &frames {
                wire_types(frame, &mut ours);
            }
            for (key, kind) in &ours {
                if PARSER_OVERRULES_THE_SCHEMA.contains(&(command, key.as_str())) {
                    continue;
                }
                if let Some(want) = expected.get(key) {
                    // The schema calls every nested document `record`, so a list
                    // and a single record are one type to it.
                    let want = if want == "record" {
                        "nested"
                    } else {
                        want.as_str()
                    };
                    if want != *kind {
                        wrong.push(format!(
                            "{command}.{key}: client reads {want}, we send {kind}"
                        ));
                    }
                }
            }
        }
    }

    assert!(
        answered > 0,
        "no command produced a reply; the request is missing something"
    );
    assert!(
        wrong.is_empty(),
        "PES 2013 replies typed against the client's own readers:\n  {}",
        wrong.join("\n  "),
    );
}

/// Every name in the client's `.rdata`, which is the complete half of the
/// question the command schema answers only partly.
fn known_names() -> std::collections::HashSet<String> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/pes2013/reference/field-names.txt"
    );
    std::fs::read_to_string(path)
        .expect("the corpus file is tracked in git")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Names this server sends that PES 2013 does not have anywhere in its image.
///
/// **Observed absent**, by scanning `.rdata` - see
/// `tools/pes2013-field-names.py`. They are kept rather than deleted because
/// this profile serves PES 2010 through 2013 and only the 2013 executable is in
/// hand: a name absent from that one may still be a name PES 2010 reads. An
/// unknown key leaves the client's own field at its default, so sending one is
/// inert where sending a known key with the wrong type is not.
///
/// Anything that joins this list is a name nobody has evidence for. Shrinking
/// it wants the older executables, or a capture of one of those titles.
const NOT_IN_PES2013: [&str; 17] = [
    // Written into CMD_GET_PLAYERINFO and CMD_SET_CURRENTPLAYER from the PES
    // 2010 field documentation.
    "automatch_want",
    "avg_max_combination",
    "avg_total_combination",
    "beginnermark",
    "desired_position",
    "max_combination",
    "mcount10flg",
    "position_want",
    "selfreport_level",
    "total_combination",
    // `div` is the sharper case: PES 2013 has `division`, and the schema puts it
    // on CMD_GET_TOPMENU_INFO. Neither spelling appears under
    // CMD_GET_PLAYERINFO, so which of the two that reply wants is open.
    "div",
    // The quick match tolerances, taken from a recorded session. It
    // carries six and this client knows three: `tryCount`, `ping` and
    // `pingAdd` are all in its image and these three are in none of it. What
    // a recorded session carries is not the same thing as what a retail
    // client reads, and this is what that difference looks like.
    "band",
    "bandAdd",
    "bandTryCount",
    // The room list's entries, still from that captured session and the last of
    // the list names not read from the client. `roomList` is nowhere in the
    // image, so the client does not read it under this name, and no candidate in
    // the image is close enough to swap in. The rest of this group - the block
    // player list's two names and the room member list's `list` - came off this
    // list once the client's own `blockplayer_list[` and `roomplayer_list[` were
    // read out of a dump.
    "roomList",
    // The entry game watches, from the same capture. `gameNum` is not here:
    // the image has it as `].gameNum`, the second half of an indexed key, which
    // is how the client reads it, and the roster is now written that way.
    // `entryNum` was on this list until then; it turned out to be the slot index
    // the indexed key already carries, so nothing needs the name. These two have
    // no entry either whole or suffixed - `video` is in the image only as the
    // URL list's `VIDEO`.
    "sideinfo",
    "video",
];

/// No reply may carry a name invented here.
///
/// The per-command types catch a field the client reads differently. This
/// catches the other half: a field it has no name for at all, which no schema
/// entry can reveal because the extractor only attributes names it finds beside
/// a command.
#[test]
fn no_pes2013_reply_invents_a_field_name() {
    let known = known_names();

    let mut invented: Vec<String> = Vec::new();
    for (handler, commands) in handlers() {
        for command in commands {
            // These handlers serve more than one title. A command PES 2013 does not
            // have - CMD_GET_CHALLENGECODE and CMD_GET_PLAYER_DATA are PES 2021's -
            // is not evidence about PES 2013's field names, and checking one
            // reports every field of it as invented.
            if !known.contains(*command) {
                continue;
            }
            let mut ours = Vec::new();
            for frame in frames_for(handler.as_ref(), command) {
                wire_types(&frame, &mut ours);
            }
            for (key, _) in &ours {
                if matches!(key.as_str(), "msg" | "result" | "rqid") {
                    continue;
                }
                // An indexed key is built from a name ending in `[`, which is how
                // the literal appears in the image.
                let base = key.split('[').next().unwrap_or(key);
                if known.contains(key.as_str())
                    || known.contains(&format!("{base}["))
                    || known.contains(base)
                    || NOT_IN_PES2013.contains(&base)
                {
                    continue;
                }
                invented.push(format!("{command}.{key}"));
            }
        }
    }
    invented.sort();
    invented.dedup();
    assert!(
        invented.is_empty(),
        "names PES 2013 has nowhere in its image, and which no title is known to read:\n  {}",
        invented.join("\n  "),
    );
}

/// Lists this server sends as a nested literal under a name the client only
/// ever builds with an index.
///
/// The structural half, which neither the command schema nor the field names
/// answer on their own. The schema types a value and says nothing about how the
/// key is spelled; the name list says which names exist and not how they are
/// used. Putting the two together does answer it, from the image alone:
///
/// * a client that reads `bklist=[{...}]` needs the literal `bklist`;
/// * a client that reads `bklist[0].name` needs the literal `bklist[`, because
///   that is the prefix it concatenates an index onto.
///
/// So a name present only with the bracket is one this client cannot read as a
/// nested literal. That is consistent with both forms this project has already
/// settled by other means: `svrlist` and `ulist` each have a bare literal in the
/// image, and the nested literal was verified correct for both against a running
/// reference. The machinery for both spellings exists in the client and which
/// one a command uses is decided by its own code, so this check reports rather
/// than asserts - it names the lists worth reading a parser for, and does not
/// claim to have read one.
#[test]
fn report_lists_sent_nested_under_an_index_only_name() {
    let known = known_names();

    let mut suspect: Vec<String> = Vec::new();
    for (handler, commands) in handlers() {
        for command in commands {
            if !known.contains(*command) {
                continue;
            }
            for frame in frames_for(handler.as_ref(), command) {
                for (key, value) in frame.iter() {
                    if !matches!(value, KvValue::List(_)) {
                        continue;
                    }
                    let bare = known.contains(key);
                    let indexed = known.contains(&format!("{key}["));
                    if indexed && !bare {
                        suspect.push(format!(
                            "{command}.{key}: image has `{key}[` and no bare `{key}`"
                        ));
                    }
                }
            }
        }
    }
    suspect.sort();
    suspect.dedup();
    eprintln!(
        "lists whose name the client only builds with an index ({}):",
        suspect.len()
    );
    for line in &suspect {
        eprintln!("  {line}");
    }
}

/// What the schema cannot vouch for, named rather than left implicit.
///
/// Not an assertion. It prints the fields this server sends that the extracted
/// vocabulary has no entry for, which is the list of places where the type is
/// still this project's choice rather than the client's. Shrinking it is the
/// work; knowing its size is what says how much is left.
#[test]
fn report_the_fields_the_extracted_vocabulary_cannot_vouch_for() {
    let schema = reply_types();

    let mut unvouched: Vec<String> = Vec::new();
    for (handler, commands) in handlers() {
        for command in commands {
            let expected = schema.get(*command);
            let mut ours = Vec::new();
            for frame in frames_for(handler.as_ref(), command) {
                wire_types(&frame, &mut ours);
            }
            for (key, _) in &ours {
                // The envelope's own three are on every reply this project builds
                // and are not part of any command's field table.
                if matches!(key.as_str(), "msg" | "result" | "rqid") {
                    continue;
                }
                if expected.is_none_or(|fields| !fields.contains_key(key)) {
                    unvouched.push(format!("{command}.{key}"));
                }
            }
        }
    }
    unvouched.sort();
    unvouched.dedup();
    eprintln!(
        "fields with no entry in the extracted vocabulary ({}):",
        unvouched.len()
    );
    for field in &unvouched {
        eprintln!("  {field}");
    }
}

/// Every field the client reads for `CMD_GET_PLAYERINFO` actually goes out.
///
/// The type guard above catches a field sent as the wrong shape and the
/// invention guard catches a name the client cannot read, but neither catches a
/// name the client reads and this server simply never sends - which is the
/// quieter failure, because the reply still decodes.
///
/// `base_team_id` and `team_name` went missing that way for as long as they
/// did: both names appear in `crate::playerinfo`, in
/// `write_player_info_2017`'s nested `regist_team_info` record, so searching
/// the file for them found them while a PES 2013 client received neither.
#[test]
fn the_player_record_sends_every_field_its_own_table_lists() {
    let schema = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/pes2013/reference/command-schema.txt"
    ));
    let (mut current, mut in_reply) = ("", false);
    let mut want: Vec<&str> = Vec::new();
    for line in schema.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            current = line.trim();
            in_reply = false;
        } else if line.trim() == "reply:" {
            in_reply = current == "CMD_GET_PLAYERINFO";
        } else if line.trim().starts_with("request") || line.trim().starts_with("reply (") {
            in_reply = false;
        } else if in_reply {
            if let Some(name) = line.split_whitespace().next() {
                want.push(name);
            }
        }
    }
    assert!(
        want.len() > 40,
        "the table should list about forty-five fields"
    );

    // Six of the table's names are not sent, and deliberately. This table is
    // the string-pool extractor's, which attributes a field to a command by how
    // close the two sit in the image; `CMD_GET_PLAYERINFO`'s real field list
    // comes from `FUN_005a8970`, the function the client hands the reply to,
    // and none of these six appear in it. The consumer is the client being
    // read, so it wins - and sending them put the frame over this family's
    // 1024-byte limit, which a retail client answered by closing the
    // connection. See `PlayerInfo::write_into` and
    // `corpus/pes2013/reference/reply-fields.txt`.
    const NOT_IN_THE_CONSUMER: &[&str] = &["area", "goal", "kind", "name", "rank", "xuid"];

    let mut reply = KvMessage::new();
    pes_era_keyvalue::playerinfo::PlayerInfo::default().write_into(&mut reply);
    let sent: Vec<&str> = reply.iter().map(|(k, _)| k).collect();
    let missing: Vec<&&str> = want
        .iter()
        .filter(|f| !sent.contains(f) && !NOT_IN_THE_CONSUMER.contains(f))
        .collect();
    assert!(
        missing.is_empty(),
        "read by the client and never sent: {missing:?}"
    );
}

/// No reply may carry a field the command's own consumer does not read.
///
/// `corpus/pes2013/reference/reply-fields.txt` pairs each command's send
/// builder with the function the client's request template hands the reply to,
/// and lists that function's field names. Where such a pairing exists it is the
/// client's own answer for that command, which is stronger than the
/// image-wide vocabulary the test above checks: a name can be real everywhere
/// else in the binary and still be ignored on this command.
///
/// Only commands with a resolved consumer are checked. The asynchronous shape
/// reaches its parser through vtable slot 0, where this pairing sees nothing,
/// and a command with no entry proves nothing either way.
/// Fields `PlayerInfo::write_into` sends that PES 2013's own consumer does not
/// read.
///
/// That builder serves 2010 through 2013 from one shape, and these names are
/// evidenced for the earlier titles only by a recorded session, which does not show
/// what a client reads. PES 2013 has now been read directly and reads none of them, so for
/// this title they are inert.
///
/// They stay until the builder is split per title, because removing them here
/// would change 2010-2012 on no evidence at all. Splitting it is the fix; this
/// list is what that work would delete.
const UNREAD_BY_2013: &[&str] = &[
    "area",
    "automatch_want",
    "beginnermark",
    "div",
    "goal",
    "kind",
    "lang",
    "max_combination",
    "name",
    "point",
    "position_want",
    "rank",
    "selfreport_level",
    "total_combination",
    "xuid",
];

/// Framing, not payload: every reply carries these and no consumer lists them.
const ENVELOPE_KEYS: &[&str] = &[
    envelope::MSG,
    envelope::RQID,
    envelope::RESULT,
    envelope::MSGID,
];

/// Fields a consumer reads that `tools/pes2013-reply-fields.py` does not see,
/// each with where it was read instead. The extractor pairs a literal name with
/// the accessor call after it; these names reach their getter another way.
const READ_OUTSIDE_THE_EXTRACTOR: &[(&str, &str)] = &[
    // FUN_00550150's loop at 0x54d680, bounded by `useable_team_size`, reads
    // each element through FUN_00ce5f80, which builds `useable_team_id[i]`
    // from the name and the index rather than pushing a literal per field.
    ("CMD_SET_CURRENTPLAYER", "useable_team_id"),
    // The command has two readers; the extractor saw the scene's (0x620d30).
    // The Master League data object's, 0x5c9690, reads these two.
    ("CMD_GET_QUICKMATCHNUMBERS", "ml_match_num"),
    ("CMD_GET_QUICKMATCHNUMBERS", "ml_coach_num"),
];

#[test]
fn no_reply_invents_a_field_its_consumer_does_not_read() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/pes2013/reference/reply-fields.txt"
    ))
    .expect("reply-fields.txt is tracked; regenerate with tools/pes2013-reply-fields.py");

    let mut reads: HashMap<String, Vec<String>> = HashMap::new();
    let mut command = String::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("CMD_") {
            command = format!("CMD_{rest}");
        } else if let Some(rest) = line.trim().strip_prefix("reads:") {
            let fields = rest
                .split_whitespace()
                .map(|f| f.split(':').next().unwrap_or(f).to_string())
                .collect();
            reads.insert(command.clone(), fields);
        }
    }
    assert!(
        !reads.is_empty(),
        "no command in the reference has a resolved consumer"
    );

    let mut wrong = Vec::new();
    for (handler, commands) in handlers() {
        for command in commands {
            let Some(known) = reads.get(*command) else {
                continue;
            };
            for frame in frames_for(handler.as_ref(), command) {
                for (key, _) in frame.iter() {
                    // Never a key: the client's record builder requires `=`
                    // after every key and drops the whole reply otherwise.
                    if key.contains('[') {
                        wrong.push(format!(
                            "{command} sends `{key}`, which the client cannot parse"
                        ));
                        continue;
                    }
                    if ENVELOPE_KEYS.contains(&key)
                        || UNREAD_BY_2013.contains(&key)
                        || READ_OUTSIDE_THE_EXTRACTOR.contains(&(*command, key))
                    {
                        continue;
                    }
                    // A list is read element by element through a path its
                    // getter builds, `name[i]`, which the extractor records as
                    // `name[`.
                    let as_list = format!("{key}[");
                    if !known.iter().any(|k| k == key || *k == as_list) {
                        wrong.push(format!(
                            "{command} sends `{key}`, which its consumer never reads"
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `first_login` is a fact about the account, not a deployment setting.
///
/// It is true exactly when the account owns no profile yet, which is the
/// condition the client uses it for: whether to run the registration flow. A
/// handler with no store keeps its configured flag, which is what every
/// account got before there was anywhere to look one up.
#[test]
fn first_login_follows_whether_the_account_has_a_profile() {
    use pes_era_keyvalue::handshake::Handshake;

    let mut request = KvMessage::new();
    request.set_text(envelope::MSG, "MSG_REQAUTH");
    request.set_text("uname", "someone");
    request.set_num(envelope::RQID, 2);

    let handshake = Handshake::default();
    let first = |flag: Option<bool>| {
        handshake
            .follow_up_for(&request, flag)
            .into_iter()
            .find(|f| f.text(envelope::MSG) == Some("MSG_AUTHRESULT"))
            .and_then(|f| f.text("first_login").map(str::to_string))
    };

    assert_eq!(first(Some(true)).as_deref(), Some("YES"), "no profile yet");
    assert_eq!(
        first(Some(false)).as_deref(),
        Some("NO"),
        "a profile exists"
    );
    // No store: the configured default, which is "not the first time".
    assert_eq!(first(None).as_deref(), Some("NO"));
}

/// The player record echoes what the client said it is running.
///
/// A client told a data-pack version above its own parks on "There is a new
/// Data Pack available", showing only a spinner. Nothing this server picks can
/// be right for every client, and the client says so itself in `MSG_REQAUTH`
/// on the same connection that later asks for the record.
#[test]
fn the_player_record_echoes_the_client_reported_versions() {
    use pes_era_keyvalue::handshake::{ClientVersions, SharedVersions};

    let mut auth = KvMessage::new();
    auth.set_text(envelope::MSG, "MSG_REQAUTH");
    auth.set_text("ver", "PC  1.00");
    auth.set_text("szPatchVersion", "1.04");
    auth.set_text("szDLContentsVersion", "0.00");
    let seen = ClientVersions::of(&auth).expect("the handshake carries them");
    assert_eq!(seen.dlc, "0.00");
    assert_eq!(seen.patch, "1.04");

    // A request with none is not a report of "0.00"; it is no report at all.
    let mut bare = KvMessage::new();
    bare.set_text(envelope::MSG, "MSG_REQAUTH");
    assert!(ClientVersions::of(&bare).is_none());

    let shared: SharedVersions = Default::default();
    *shared.lock().unwrap() = Some(seen);
    let bridge = pes_era_keyvalue::bridge::WorldBridge::default().with_versions(shared);
    let replies = bridge.render(&pes_world::command::Message::ProfileDetail(
        pes_world::model::Profile::new(
            pes_world::ids::ProfileId(1),
            pes_world::ids::UserId(1),
            pes_world::model::Name::new("someone"),
        ),
    ));
    let record = replies.first().expect("a player record");
    assert_eq!(
        record.text("dlcontent"),
        Some("0.00"),
        "the client's own, not ours"
    );
    assert_eq!(record.text("patch_version"), Some("1.04"));
}
