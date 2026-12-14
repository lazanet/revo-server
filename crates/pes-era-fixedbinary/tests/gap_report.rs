//! Every packet id the PES6 client's own code sends or reads, held against what
//! this server does with it.
//!
//! The table is `corpus/pes6/reference/message-table.txt`, read from a dump of
//! the running client by `tools/pes6/message-table.py` (READ: each id is a
//! literal in the client's sender, parser or reply dispatcher). PES6 and WE2007
//! share it. PES5's own table, read from `pes5.exe`, holds the PES5 profile
//! the same way in [`pes5`] below. No WE9-only client image has been read.
//! PES 2009 has a table of its own, read from its executable, and
//! [`pes2009`] below holds that profile to it; PES 2008's, read from a dump,
//! holds its profile in [`pes2008`].
//!
//! Three guards and a report:
//!
//! - `every_pes6_request_is_answered_or_a_named_seam`: each id the client sends
//!   reaches a World command, a direct reply, or the default reply, and the
//!   default reply is only acceptable where [`SEAMS`] says why.
//! - `every_reply_this_server_sends_pes6_is_one_the_client_reads`: a packet the
//!   client has no dispatcher case for is dropped on arrival, which is silence
//!   with extra steps. Ids sent anyway are in [`UNROUTED`], which may only
//!   shrink.
//! - `the_default_reply_lands_on_an_id_the_client_reads`: the `id + 1` status
//!   a seam answers with is only an answer if the client routes `id + 1`.
//! - `gap_report` (ignored; `--ignored --nocapture`): every id, classified,
//!   and the ids the client reads that no rendered sample produced. That last
//!   list overstates: one sample per `Message` variant does not reach every
//!   branch of a renderer (a room creation's reply, a non-empty history).

use std::collections::{BTreeMap, BTreeSet};

use pes_era_fixedbinary::Pes6Profile;
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile};
use pes_world::ConnId;

mod support;

const TABLE: &str = include_str!("../../../corpus/pes6/reference/message-table.txt");

/// Requests the news service answers (`pes-service-gate`'s `NewsProfile`,
/// covered by its `e2e.rs`), not the game services this profile serves.
const GATE: &[u16] = &[0x2005, 0x2006, 0x2008, 0x2200];

/// Requests answered only by the default `id + 1` status, each with why that
/// is what they get.
///
/// Nothing known establishes a reply body for any of these; the client's
/// dispatcher routes `id + 1` for each, which
/// `the_default_reply_lands_on_an_id_the_client_reads` checks.
const SEAMS: &[(u16, &str)] = &[
    (0x308c, "one byte, the value of a two-way option chosen on a settings screen (0xaee080 asks for confirmation when the choice differs from the stored one, then sends it through 0xa85b80); READ: 0x308d sets the router flag the sender waits on (op 0x12) and its u32 status 0 is success. The option lives in the client's selected-profile block (+0x505) and is reset by the client itself (0xa94a6d), so the server has nothing to store or send back"),
    (0x4387, "one byte, 1 when this client plays the home side (0x3be0e69 == 0); READ: sent once from the match step machine (0xa5a318, step 0xc) after the match engine reports a normal end (0x5d1330 == 1). The router (0xa56000) has no case for 0x4388 or 0x4389, so the status is not read; the match is recorded from 0x4377 state 10 and 0x4383"),
    (0x6110, "the quick match's 0x4387 (0xa63980 picks 0xb6e010 in mode 5); the router has no case for 0x6111"),
];

/// Seams whose default `id + 1` reply is an id the client does not route, so
/// the client is left waiting. May only shrink.
const DEFAULT_UNROUTED: &[(u16, &str)] = &[];

/// Ids this server sends PES6 that the client's dispatchers have no case for,
/// with the reason each is still sent. May only shrink.
const UNROUTED: &[(u16, &str)] = &[
    (0x3032, "answers 0x3030, profile deletion, which the PES6 client never sends"),
    (0x4505, "the usual answer to 0x4504; the client drops it and waits for 0x4506 or 0x450a, which follow it"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Gate,
    Direct(Vec<u16>),
    World(String),
    Consumed,
    Default(Vec<u16>),
    Malformed,
    Silent,
}

struct Table {
    sends: Vec<u16>,
    recv: BTreeSet<u16>,
}

fn table() -> Table {
    table_from(TABLE)
}

fn table_from(text: &str) -> Table {
    let mut sends = Vec::new();
    let mut recv = BTreeSet::new();
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let mut parts = line.split_whitespace();
        let (Some(kind), Some(id)) = (parts.next(), parts.next()) else {
            continue;
        };
        let id = u16::from_str_radix(id.trim_start_matches("0x"), 16).expect("hex id");
        match kind {
            "send" => sends.push(id),
            "recv" => {
                recv.insert(id);
            }
            other => panic!("unknown row kind {other}"),
        }
    }
    Table { sends, recv }
}

/// Bodies a request is tried with: the parsers take the first that yields a
/// command, so an id whose handler needs a longer body is not mistaken for a
/// malformed one.
const BODIES: &[usize] = &[0, 1, 4, 8, 32, 64, 128, 512, 1024];

fn answer<P: TitleProfile>(profile: &P, id: u16) -> Answer {
    answer_with_gate(profile, id, GATE)
}

fn answer_with_gate<P: TitleProfile>(profile: &P, id: u16, gate: &[u16]) -> Answer {
    if gate.contains(&id) {
        return Answer::Gate;
    }
    let mut best = Answer::Silent;
    for &len in BODIES {
        let packet = Packet {
            id,
            count: 1,
            body: vec![0; len],
        };
        let mut out = PacketBuf::new();
        if profile.handle_directly(&packet, &mut out) {
            return Answer::Direct(out.iter().map(|(id, _)| id).collect());
        }
        match profile.parse(ConnId(1), &packet) {
            Parsed::Command(command) => {
                let debug = format!("{command:?}");
                let name = debug
                    .split([' ', '{', '('])
                    .next()
                    .unwrap_or_default()
                    .to_string();
                return Answer::World(name);
            }
            Parsed::Consumed => return Answer::Consumed,
            Parsed::Malformed => best = Answer::Malformed,
            Parsed::Unhandled(key) => {
                return match profile.unhandled_reply(&key) {
                    Some(reply) => {
                        Answer::Default(reply.packets.iter().map(|(id, _)| *id).collect())
                    }
                    None => Answer::Silent,
                };
            }
        }
    }
    best
}

/// Every packet id this profile can put on the wire: each `Message` variant's
/// sample rendered, every direct reply, every default reply.
fn emitted<P: TitleProfile>(profile: &P, sends: &[u16]) -> BTreeMap<u16, String> {
    emitted_with_gate(profile, sends, GATE)
}

fn emitted_with_gate<P: TitleProfile>(
    profile: &P,
    sends: &[u16],
    gate: &[u16],
) -> BTreeMap<u16, String> {
    let mut ids = BTreeMap::new();
    for message in support::samples::samples() {
        let mut out = PacketBuf::new();
        profile.render(&message, &mut out);
        let debug = format!("{message:?}");
        let name = debug
            .split([' ', '{', '('])
            .next()
            .unwrap_or_default()
            .to_string();
        for (id, _) in out.iter() {
            ids.entry(id).or_insert_with(|| format!("Message::{name}"));
        }
    }
    for &id in sends {
        match answer_with_gate(profile, id, gate) {
            Answer::Direct(replies) => {
                for r in replies {
                    ids.entry(r)
                        .or_insert_with(|| format!("direct reply to {id:#06x}"));
                }
            }
            Answer::Default(replies) => {
                for r in replies {
                    ids.entry(r)
                        .or_insert_with(|| format!("default reply to {id:#06x}"));
                }
            }
            _ => {}
        }
    }
    ids
}

#[test]
fn the_table_is_the_one_the_tool_writes() {
    let t = table();
    assert_eq!(t.sends.len(), 136, "send rows");
    assert_eq!(t.recv.len(), 275, "recv rows");
}

#[test]
fn every_pes6_request_is_answered_or_a_named_seam() {
    let profile = Pes6Profile::new();
    let t = table();
    let mut unexplained = Vec::new();
    for &id in &t.sends {
        let seam = SEAMS.iter().any(|(s, _)| *s == id);
        match answer(&profile, id) {
            Answer::Default(_) if !seam => {
                unexplained.push(format!("{id:#06x}: default reply only"))
            }
            Answer::Silent if !seam => unexplained.push(format!("{id:#06x}: no answer at all")),
            Answer::Malformed => unexplained.push(format!("{id:#06x}: no body parses")),
            Answer::Default(_) | Answer::Silent => {}
            _ if seam => unexplained.push(format!("{id:#06x}: answered now; strike it from SEAMS")),
            _ => {}
        }
    }
    for (id, _) in SEAMS {
        assert!(
            t.sends.contains(id),
            "{id:#06x} is in SEAMS and the client never sends it"
        );
    }
    assert!(unexplained.is_empty(), "{}", unexplained.join("\n"));
}

#[test]
fn every_reply_this_server_sends_pes6_is_one_the_client_reads() {
    let profile = Pes6Profile::new();
    let t = table();
    let emitted = emitted(&profile, &t.sends);
    let unrouted: Vec<String> = emitted
        .iter()
        .filter(|(id, _)| !t.recv.contains(id) && !UNROUTED.iter().any(|(u, _)| u == *id))
        .map(|(id, from)| format!("{id:#06x} ({from})"))
        .collect();
    assert!(
        unrouted.is_empty(),
        "the client has no case for: {}",
        unrouted.join(", ")
    );
    let stale: Vec<String> = UNROUTED
        .iter()
        .filter(|(id, _)| !emitted.contains_key(id) || t.recv.contains(id))
        .map(|(id, _)| format!("{id:#06x}"))
        .collect();
    assert!(
        stale.is_empty(),
        "strike from UNROUTED: {}",
        stale.join(", ")
    );
}

#[test]
fn the_default_reply_lands_on_an_id_the_client_reads() {
    let profile = Pes6Profile::new();
    let t = table();
    let mut unrouted = BTreeSet::new();
    for (id, _) in SEAMS {
        let key = RequestKey::Id(*id);
        if let Some(reply) = profile.unhandled_reply(&key) {
            if reply.packets.iter().any(|(r, _)| !t.recv.contains(r)) {
                unrouted.insert(*id);
            }
        }
    }
    let listed: BTreeSet<u16> = DEFAULT_UNROUTED.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        unrouted, listed,
        "seams whose default reply the client does not route"
    );
}

#[test]
#[ignore = "report: run with --ignored --nocapture"]
fn gap_report() {
    let profile = Pes6Profile::new();
    let t = table();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    println!("PES6 requests ({}):", t.sends.len());
    for &id in &t.sends {
        let a = answer(&profile, id);
        let kind = match &a {
            Answer::Gate => "gate",
            Answer::Direct(_) => "direct",
            Answer::World(_) => "world",
            Answer::Consumed => "consumed",
            Answer::Default(_) => "default",
            Answer::Malformed => "malformed",
            Answer::Silent => "silent",
        };
        *counts.entry(kind).or_default() += 1;
        let reason = SEAMS
            .iter()
            .find(|(s, _)| *s == id)
            .map(|(_, r)| *r)
            .unwrap_or("");
        println!("  {id:#06x} {:<18} {a:?} {reason}", profile.describe(id));
    }
    println!("{counts:?}");
    let emitted = emitted(&profile, &t.sends);
    let never: Vec<String> = t
        .recv
        .iter()
        .filter(|id| !emitted.contains_key(id) && !t.sends.contains(id))
        .map(|id| format!("{id:#06x}"))
        .collect();
    println!(
        "client reads, this server never sends ({}): {}",
        never.len(),
        never.join(" ")
    );
    let unrouted: Vec<String> = emitted
        .iter()
        .filter(|(id, _)| !t.recv.contains(id))
        .map(|(id, f)| format!("{id:#06x} ({f})"))
        .collect();
    println!(
        "sent, client has no case ({}): {}",
        unrouted.len(),
        unrouted.join(", ")
    );
}

/// The same guards for PES5, held against `corpus/pes5/reference/message-table.txt`.
///
/// That table is read from `pes5.exe` itself (the "Original Season v8" patch
/// build is not packed) by `tools/pes5/message-table.py`: READ, each id is a
/// literal in the client's sender, parser or reply dispatcher. WE9 and WE9 LE
/// share the profile and have no table of their own.
mod pes5 {
    use super::*;
    use pes_era_fixedbinary::profile_pes5::Pes5Profile;

    const TABLE: &str = include_str!("../../../corpus/pes5/reference/message-table.txt");

    /// The news service's requests, answered by `pes-service-gate`'s
    /// `NewsProfile` (its `e2e.rs`), not by this profile.
    const GATE: &[u16] = &[0x2005, 0x2006, 0x2008];

    /// Requests answered only by the default `id + 1` status, each with why.
    ///
    /// Nothing known establishes a reply body or a meaning for any of these; the client routes `id + 1` for
    /// each, which `the_default_reply_lands_on_an_id_the_client_reads` checks.
    const SEAMS: &[(u16, &str)] = &[];

    /// Seams whose default `id + 1` reply the client does not route. May only
    /// shrink.
    const DEFAULT_UNROUTED: &[(u16, &str)] = &[];

    /// Ids this server sends PES5 that the client has no case for. May only
    /// shrink.
    const UNROUTED: &[(u16, &str)] = &[];

    fn table() -> Table {
        table_from(TABLE)
    }

    fn answer(profile: &Pes5Profile, id: u16) -> Answer {
        answer_with_gate(profile, id, GATE)
    }

    fn emitted(profile: &Pes5Profile, sends: &[u16]) -> BTreeMap<u16, String> {
        emitted_with_gate(profile, sends, GATE)
    }

    #[test]
    fn the_table_is_the_one_the_tool_writes() {
        let t = table();
        assert_eq!(t.sends.len(), 66, "send rows");
        assert_eq!(t.recv.len(), 140, "recv rows");
    }

    #[test]
    fn every_pes5_request_is_answered_or_a_named_seam() {
        let profile = Pes5Profile::new();
        let t = table();
        let mut unexplained = Vec::new();
        for &id in &t.sends {
            let seam = SEAMS.iter().any(|(s, _)| *s == id);
            match answer(&profile, id) {
                Answer::Default(_) if !seam => {
                    unexplained.push(format!("{id:#06x}: default reply only"))
                }
                Answer::Silent if !seam => unexplained.push(format!("{id:#06x}: no answer at all")),
                Answer::Malformed => unexplained.push(format!("{id:#06x}: no body parses")),
                Answer::Default(_) | Answer::Silent => {}
                _ if seam => {
                    unexplained.push(format!("{id:#06x}: answered now; strike it from SEAMS"))
                }
                _ => {}
            }
        }
        for (id, _) in SEAMS {
            assert!(
                t.sends.contains(id),
                "{id:#06x} is in SEAMS and the client never sends it"
            );
        }
        assert!(unexplained.is_empty(), "{}", unexplained.join("\n"));
    }

    #[test]
    fn every_reply_this_server_sends_pes5_is_one_the_client_reads() {
        let profile = Pes5Profile::new();
        let t = table();
        let emitted = emitted(&profile, &t.sends);
        let unrouted: Vec<String> = emitted
            .iter()
            .filter(|(id, _)| !t.recv.contains(id) && !UNROUTED.iter().any(|(u, _)| u == *id))
            .map(|(id, from)| format!("{id:#06x} ({from})"))
            .collect();
        assert!(
            unrouted.is_empty(),
            "the client has no case for: {}",
            unrouted.join(", ")
        );
        let stale: Vec<String> = UNROUTED
            .iter()
            .filter(|(id, _)| !emitted.contains_key(id) || t.recv.contains(id))
            .map(|(id, _)| format!("{id:#06x}"))
            .collect();
        assert!(
            stale.is_empty(),
            "strike from UNROUTED: {}",
            stale.join(", ")
        );
    }

    #[test]
    fn the_default_reply_lands_on_an_id_the_client_reads() {
        let profile = Pes5Profile::new();
        let t = table();
        let mut unrouted = BTreeSet::new();
        for (id, _) in SEAMS {
            if let Some(reply) = profile.unhandled_reply(&RequestKey::Id(*id)) {
                if reply.packets.iter().any(|(r, _)| !t.recv.contains(r)) {
                    unrouted.insert(*id);
                }
            }
        }
        let listed: BTreeSet<u16> = DEFAULT_UNROUTED.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            unrouted, listed,
            "seams whose default reply the client does not route"
        );
    }

    #[test]
    #[ignore = "report: run with --ignored --nocapture"]
    fn gap_report() {
        let profile = Pes5Profile::new();
        let t = table();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        println!("PES5 requests ({}):", t.sends.len());
        for &id in &t.sends {
            let a = answer(&profile, id);
            let kind = match &a {
                Answer::Gate => "gate",
                Answer::Direct(_) => "direct",
                Answer::World(_) => "world",
                Answer::Consumed => "consumed",
                Answer::Default(_) => "default",
                Answer::Malformed => "malformed",
                Answer::Silent => "silent",
            };
            *counts.entry(kind).or_default() += 1;
            let reason = SEAMS
                .iter()
                .find(|(s, _)| *s == id)
                .map(|(_, r)| *r)
                .unwrap_or("");
            println!("  {id:#06x} {:<18} {a:?} {reason}", profile.describe(id));
        }
        println!("{counts:?}");
        let emitted = emitted(&profile, &t.sends);
        let never: Vec<String> = t
            .recv
            .iter()
            .filter(|id| !emitted.contains_key(id) && !t.sends.contains(id))
            .map(|id| format!("{id:#06x}"))
            .collect();
        println!(
            "client reads, this server never sends ({}): {}",
            never.len(),
            never.join(" ")
        );
        let unrouted: Vec<String> = emitted
            .iter()
            .filter(|(id, _)| !t.recv.contains(id))
            .map(|(id, f)| format!("{id:#06x} ({f})"))
            .collect();
        println!(
            "sent, client has no case ({}): {}",
            unrouted.len(),
            unrouted.join(", ")
        );
    }
}

/// The same guards for PES 2009, held against
/// `corpus/pes2009/reference/message-table.txt`.
///
/// That table is read from the PES 2009 executable whose code sections are
/// decrypted on disk by `tools/pes2009/message-table.py`: READ, each id is a
/// literal in the client's sender, parser or reply dispatcher.
mod pes2009 {
    use super::*;
    use pes_era_fixedbinary::profile_pes2009::Pes2009Profile;

    const TABLE: &str = include_str!("../../../corpus/pes2009/reference/message-table.txt");

    /// The gate's requests. A PES 2009 connection answers them through the
    /// hook `Pes2009Profile::with_gate` installs (`pes-server`), which this
    /// profile alone does not have.
    const GATE: &[u16] = &[0x2005, 0x2006, 0x2008, 0x2200];

    /// Requests answered only by the default `id + 1` status, or not at all,
    /// each with why.
    ///
    /// The recorded session answers none of them (observed). The ones the two-client
    /// runs of 2026-10-07 saw are noted; a default status was enough for each
    /// of those.
    const SEAMS: &[(u16, &str)] = &[
        (0x4164, "READ: the result menu (olMenuResult, 0xd94410) sends 12 bytes of how the match ended (0xd09160); answered on 0x4165, one u32 status. The World keeps no such record"),
        (0x4340, "READ: room only, one u32 (0xd25c00), sent by an olMenuInputInformation task (0x81eaa0); answered on 0x4341, one u32 status. What the u32 selects is not read"),
        (0x437e, "READ: the client's empty acknowledgement of a server 0x437d (u32), which this server never sends (0xd19f66)"),
        (0x4387, "READ: one boolean byte (0xd244ac) from a script-called native (0xe73e60), twin of the quick match's 0x6110; answered on 0x4388, one u32 status. Meaning not read"),
        (0x43d0, "READ: a byte and a u32 (0xd09bb0), twin of the quick match's 0x6150; answered on 0x43d1, one u32 status. Sent by a script-called native (0xe73f82). Meaning not read"),
        (0x4c40, "8 bytes, own profile id and 0x000000ff, after a room is created or joined (seen 2026-10-07); 0x4c41 status taken"),
        (0x4e00, "the text of a mail, NUL-terminated, sent before its 0x4700 (seen 2026-10-07); the 0x4e01 status lets the mail go (inferred: a word check)"),
        (0x4e10, "READ: two u32 (0xd08f40), the first 1 to 100000 and the second up to 9999999 (0xe73df1), twin of the quick match's 0x6140; answered on 0x4e11, one u32 status. Meaning not read"),
        (0x6102, "READ: a byte then four (u32, four raw bytes) entries, one per quick match seat (0xd12410), the quick match's 0x4410; answered on 0x6103, one u32 status, and relayed as 0x6104 (parser 0xd11db0). The World keeps no state for it"),
        (0x6110, "READ: one boolean byte (0xd24330), the quick match's twin of 0x4387; answered on 0x6111, one u32 status. Meaning not read"),
        (0x6120, "empty, after a quick match pairing (seen 2026-10-07); the 0x6121 status is taken and the match goes on"),
        (0x6140, "READ: two u32 (0xd0fde0), the quick match's 0x4e10; answered on 0x6141, one u32 status. Meaning not read"),
        (0x6150, "READ: a byte and a u32 (0xd12300), the quick match's 0x43d0; answered on 0x6151, one u32 status. Meaning not read"),
        (0x6160, "READ: empty (0xd122a0), quick match only, sent by olMenuRoomSelectRank (0xd5d960); answered on 0x6161, one u32 status. Meaning not read"),
    ];

    /// Seams whose default `id + 1` reply the client does not route. May only
    /// shrink.
    const DEFAULT_UNROUTED: &[(u16, &str)] = &[];

    /// Ids this server sends PES 2009 that the client has no case for. May
    /// only shrink.
    const UNROUTED: &[(u16, &str)] = &[
        (0x4505, "PES6's acknowledgement of a friend request; PES 2009 routes 0x4506 and 0x450a, which follow it"),
        (0x4a01, "PES6's empty legacy quick-match answer"),
        (0x4422, "the demo chat's empty push: its parser is 0xd1fd10 (READ), but the table scan found no recv row for it, unlike 0x4411, 0x4412 and 0x4421"),
    ];

    fn table() -> Table {
        table_from(TABLE)
    }

    fn answer(profile: &Pes2009Profile, id: u16) -> Answer {
        answer_with_gate(profile, id, GATE)
    }

    fn emitted(profile: &Pes2009Profile, sends: &[u16]) -> BTreeMap<u16, String> {
        emitted_with_gate(profile, sends, GATE)
    }

    #[test]
    fn the_table_is_the_one_the_tool_writes() {
        let t = table();
        assert_eq!(t.sends.len(), 91, "send rows");
        assert_eq!(t.recv.len(), 280, "recv rows");
    }

    #[test]
    fn every_pes2009_request_is_answered_or_a_named_seam() {
        let profile = Pes2009Profile::new();
        let t = table();
        let mut unexplained = Vec::new();
        for &id in &t.sends {
            let seam = SEAMS.iter().any(|(s, _)| *s == id);
            match answer(&profile, id) {
                Answer::Default(_) if !seam => {
                    unexplained.push(format!("{id:#06x}: default reply only"))
                }
                Answer::Silent if !seam => unexplained.push(format!("{id:#06x}: no answer at all")),
                Answer::Malformed if !seam => {
                    unexplained.push(format!("{id:#06x}: no body parses"))
                }
                Answer::Default(_) | Answer::Silent | Answer::Malformed => {}
                _ if seam => {
                    unexplained.push(format!("{id:#06x}: answered now; strike it from SEAMS"))
                }
                _ => {}
            }
        }
        for (id, _) in SEAMS {
            assert!(
                t.sends.contains(id),
                "{id:#06x} is in SEAMS and the client never sends it"
            );
        }
        assert!(unexplained.is_empty(), "{}", unexplained.join("\n"));
    }

    #[test]
    fn every_reply_this_server_sends_pes2009_is_one_the_client_reads() {
        let profile = Pes2009Profile::new();
        let t = table();
        let emitted = emitted(&profile, &t.sends);
        let unrouted: Vec<String> = emitted
            .iter()
            .filter(|(id, _)| !t.recv.contains(id) && !UNROUTED.iter().any(|(u, _)| u == *id))
            .map(|(id, from)| format!("{id:#06x} ({from})"))
            .collect();
        assert!(
            unrouted.is_empty(),
            "the client has no case for: {}",
            unrouted.join(", ")
        );
        let stale: Vec<String> = UNROUTED
            .iter()
            .filter(|(id, _)| !emitted.contains_key(id) || t.recv.contains(id))
            .map(|(id, _)| format!("{id:#06x}"))
            .collect();
        assert!(
            stale.is_empty(),
            "strike from UNROUTED: {}",
            stale.join(", ")
        );
    }

    #[test]
    fn the_default_reply_lands_on_an_id_the_client_reads() {
        let profile = Pes2009Profile::new();
        let t = table();
        let mut unrouted = BTreeSet::new();
        for (id, _) in SEAMS {
            if let Some(reply) = profile.unhandled_reply(&RequestKey::Id(*id)) {
                if reply.packets.iter().any(|(r, _)| !t.recv.contains(r)) {
                    unrouted.insert(*id);
                }
            }
        }
        let listed: BTreeSet<u16> = DEFAULT_UNROUTED.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            unrouted, listed,
            "seams whose default reply the client does not route"
        );
    }

    #[test]
    #[ignore = "report: run with --ignored --nocapture"]
    fn gap_report() {
        let profile = Pes2009Profile::new();
        let t = table();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        println!("PES 2009 requests ({}):", t.sends.len());
        for &id in &t.sends {
            let a = answer(&profile, id);
            let kind = match &a {
                Answer::Gate => "gate",
                Answer::Direct(_) => "direct",
                Answer::World(_) => "world",
                Answer::Consumed => "consumed",
                Answer::Default(_) => "default",
                Answer::Malformed => "malformed",
                Answer::Silent => "silent",
            };
            *counts.entry(kind).or_default() += 1;
            let reason = SEAMS
                .iter()
                .find(|(s, _)| *s == id)
                .map(|(_, r)| *r)
                .unwrap_or("");
            println!("  {id:#06x} {:<18} {a:?} {reason}", profile.describe(id));
        }
        println!("{counts:?}");
        let emitted = emitted(&profile, &t.sends);
        let never: Vec<String> = t
            .recv
            .iter()
            .filter(|id| !emitted.contains_key(id) && !t.sends.contains(id))
            .map(|id| format!("{id:#06x}"))
            .collect();
        println!(
            "client reads, this server never sends ({}): {}",
            never.len(),
            never.join(" ")
        );
        let unrouted: Vec<String> = emitted
            .iter()
            .filter(|(id, _)| !t.recv.contains(id))
            .map(|(id, f)| format!("{id:#06x} ({f})"))
            .collect();
        println!(
            "sent, client has no case ({}): {}",
            unrouted.len(),
            unrouted.join(", ")
        );
    }
}

/// The same guards for PES 2008, held against
/// `corpus/pes2008/reference/message-table.txt`.
///
/// That table is read from a dump of the running `PES2008.exe` by
/// `tools/pes2008/message-table.py`: READ, each id is a literal in the
/// client's sender, parser or reply dispatcher.
mod pes2008 {
    use super::*;
    use pes_era_fixedbinary::profile_pes2008::Pes2008Profile;

    const TABLE: &str = include_str!("../../../corpus/pes2008/reference/message-table.txt");

    /// The gate's requests, answered by `pes-service-gate`'s `NewsProfile`.
    const GATE: &[u16] = &[0x2005, 0x2006, 0x2008, 0x2200];

    /// Requests answered only by the default `id + 1` status, or not at all,
    /// each with why.
    const SEAMS: &[(u16, &str)] = &[
        (
            0x4387,
            "in match, one byte as on PES6; 0x4388 status; meaning not read",
        ),
        (
            0x6110,
            "quick match, as on PES6; 0x6111 status; meaning not read",
        ),
        (
            0x7160,
            "meaning not read; 0x7161 is not routed, see DEFAULT_UNROUTED",
        ),
    ];

    /// Seams whose default `id + 1` reply the client does not route. May only
    /// shrink.
    const DEFAULT_UNROUTED: &[(u16, &str)] = &[(0x7160, "0x7161 has no case")];

    /// Ids this server sends PES 2008 that the client has no case for. May
    /// only shrink.
    const UNROUTED: &[(u16, &str)] = &[
        (0x3123, "routed by the reply router itself, not by a dispatcher the table scan reads (READ, 0xc24..: it completes the 0x3120 step with status 0, which an OK 0x3121 does not)"),
        (0x4505, "PES6's friend-request acknowledgement; PES 2008 has no friends list, so the World never sends it one"),
        (0x4a01, "PES6's empty legacy quick-match answer"),
        (0x7161, "default reply to 0x7160"),
        (0x4422, "the demo chat's empty push, inherited from PES 2009's renderer; PES 2008's client has not been read for it"),
    ];

    fn table() -> Table {
        table_from(TABLE)
    }

    fn answer(profile: &Pes2008Profile, id: u16) -> Answer {
        answer_with_gate(profile, id, GATE)
    }

    fn emitted(profile: &Pes2008Profile, sends: &[u16]) -> BTreeMap<u16, String> {
        emitted_with_gate(profile, sends, GATE)
    }

    #[test]
    fn the_table_is_the_one_the_tool_writes() {
        let t = table();
        assert_eq!(t.sends.len(), 52, "send rows");
        assert_eq!(t.recv.len(), 241, "recv rows");
    }

    #[test]
    fn every_pes2008_request_is_answered_or_a_named_seam() {
        let profile = Pes2008Profile::new();
        let t = table();
        let mut unexplained = Vec::new();
        for &id in &t.sends {
            let seam = SEAMS.iter().any(|(s, _)| *s == id);
            match answer(&profile, id) {
                Answer::Default(_) if !seam => {
                    unexplained.push(format!("{id:#06x}: default reply only"))
                }
                Answer::Silent if !seam => unexplained.push(format!("{id:#06x}: no answer at all")),
                Answer::Malformed if !seam => {
                    unexplained.push(format!("{id:#06x}: no body parses"))
                }
                Answer::Default(_) | Answer::Silent | Answer::Malformed => {}
                _ if seam => {
                    unexplained.push(format!("{id:#06x}: answered now; strike it from SEAMS"))
                }
                _ => {}
            }
        }
        for (id, _) in SEAMS {
            assert!(
                t.sends.contains(id),
                "{id:#06x} is in SEAMS and the client never sends it"
            );
        }
        assert!(unexplained.is_empty(), "{}", unexplained.join("\n"));
    }

    #[test]
    fn every_reply_this_server_sends_pes2008_is_one_the_client_reads() {
        let profile = Pes2008Profile::new();
        let t = table();
        let emitted = emitted(&profile, &t.sends);
        let unrouted: Vec<String> = emitted
            .iter()
            .filter(|(id, _)| !t.recv.contains(id) && !UNROUTED.iter().any(|(u, _)| u == *id))
            .map(|(id, from)| format!("{id:#06x} ({from})"))
            .collect();
        assert!(
            unrouted.is_empty(),
            "the client has no case for: {}",
            unrouted.join(", ")
        );
        let stale: Vec<String> = UNROUTED
            .iter()
            .filter(|(id, _)| !emitted.contains_key(id) || t.recv.contains(id))
            .map(|(id, _)| format!("{id:#06x}"))
            .collect();
        assert!(
            stale.is_empty(),
            "strike from UNROUTED: {}",
            stale.join(", ")
        );
    }

    #[test]
    fn the_default_reply_lands_on_an_id_the_client_reads() {
        let profile = Pes2008Profile::new();
        let t = table();
        let mut unrouted = BTreeSet::new();
        for (id, _) in SEAMS {
            if let Some(reply) = profile.unhandled_reply(&RequestKey::Id(*id)) {
                if reply.packets.iter().any(|(r, _)| !t.recv.contains(r)) {
                    unrouted.insert(*id);
                }
            }
        }
        let listed: BTreeSet<u16> = DEFAULT_UNROUTED.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            unrouted, listed,
            "seams whose default reply the client does not route"
        );
    }

    #[test]
    #[ignore = "report: run with --ignored --nocapture"]
    fn gap_report() {
        let profile = Pes2008Profile::new();
        let t = table();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        println!("PES 2008 requests ({}):", t.sends.len());
        for &id in &t.sends {
            let a = answer(&profile, id);
            let kind = match &a {
                Answer::Gate => "gate",
                Answer::Direct(_) => "direct",
                Answer::World(_) => "world",
                Answer::Consumed => "consumed",
                Answer::Default(_) => "default",
                Answer::Malformed => "malformed",
                Answer::Silent => "silent",
            };
            *counts.entry(kind).or_default() += 1;
            let reason = SEAMS
                .iter()
                .find(|(s, _)| *s == id)
                .map(|(_, r)| *r)
                .unwrap_or("");
            println!("  {id:#06x} {:<18} {a:?} {reason}", profile.describe(id));
        }
        println!("{counts:?}");
        let emitted = emitted(&profile, &t.sends);
        let never: Vec<String> = t
            .recv
            .iter()
            .filter(|id| !emitted.contains_key(id) && !t.sends.contains(id))
            .map(|id| format!("{id:#06x}"))
            .collect();
        println!(
            "client reads, this server never sends ({}): {}",
            never.len(),
            never.join(" ")
        );
        let unrouted: Vec<String> = emitted
            .iter()
            .filter(|(id, _)| !t.recv.contains(id))
            .map(|(id, f)| format!("{id:#06x} ({f})"))
            .collect();
        println!(
            "sent, client has no case ({}): {}",
            unrouted.len(),
            unrouted.join(", ")
        );
    }
}
