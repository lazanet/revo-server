//! The key-value gate, driven by a real client frame.
//!
//! The frame in `corpus/pes2013/pes2013.pcap` is the only genuine wire vector
//! this generation has, and it is a client's `CMD_GET_SVRLIST`. Running it
//! through the profile is the strongest check available: everything from the
//! outer framing to the command name is exercised against bytes this project did
//! not generate.
//!
//! What no test here can check is the **reply**, because no server ever answered
//! that client. Every assertion about what we send is an assertion about shape,
//! not about what a client accepts.

use pes_era_keyvalue::envelope::{self, ResultCode, ENVELOPE_ID};
use pes_era_keyvalue::gate::{GateProfile, ServerList, GATE_COMMANDS};
use pes_proto::{Framing, KvMessage, LoginCipher, Packet, Title, DEFAULT_MAX_BODY};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile};
use pes_world::ConnId;

/// The client's first frame, from the capture.
const CAPTURED: &str = concat!(
    "5bff2e045b9f2e658b553b5f6c64d72aad77f55968448998208cd07a44420787",
    "3c8131ebb26950d1c7777ba7b900331a0d4439dd8efa701d7b517351f29898cf",
    "941901394cebb435b6d5044cf0fe306f4b47ea7b0dbdb4f675888ecaf63701ee",
    "9b416acf6c03d7852a03d44497270b6ab6a27b0da1b7a8fe",
);

fn captured_frame() -> Vec<u8> {
    (0..CAPTURED.len() / 2)
        .map(|i| u8::from_str_radix(&CAPTURED[i * 2..i * 2 + 2], 16).unwrap())
        .collect()
}

/// The captured frame, decoded to the packet the profile would see.
fn captured_packet() -> Packet {
    let (packet, consumed) =
        pes_proto::decode_with(&captured_frame(), &Framing::PES2013, DEFAULT_MAX_BODY)
            .expect("a real frame decodes")
            .expect("and is complete");
    assert_eq!(consumed, 120);
    packet
}

fn profile() -> GateProfile {
    GateProfile::new(Title::Pes2013)
}

fn answer_to(profile: &GateProfile, packet: &Packet) -> Option<KvMessage> {
    let mut out = PacketBuf::new();
    if !profile.handle_directly(packet, &mut out) {
        return None;
    }
    let packets: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
    assert_eq!(packets.len(), 1);
    assert_eq!(
        packets[0].0, ENVELOPE_ID,
        "the reply goes out on the same id"
    );
    envelope::decode_body(&LoginCipher::pes2013().unwrap(), &packets[0].1)
}

/// A synthetic request for one command, framed as a client would send it.
fn request(command: &str) -> Packet {
    let mut msg = KvMessage::new();
    msg.set_num(envelope::RQID, 1);
    msg.set_text(envelope::MSG, command);
    let body = envelope::encode_body(&LoginCipher::pes2013().unwrap(), &msg).unwrap();
    Packet::new(ENVELOPE_ID, 1, body)
}

fn round_trip(profile: &GateProfile, packet: &Packet) -> KvMessage {
    answer_to(profile, packet).expect("the gate answers every frame it can decode")
}

#[test]
fn a_real_client_frame_reaches_the_profile_as_a_named_command() {
    // The whole point of `RequestKey::Named`. Keyed on the packet id this would
    // be "0x0060", which is what every command in the generation arrives as.
    let key = profile().request_key(&captured_packet());
    assert_eq!(
        key,
        RequestKey::Named {
            envelope: 0x0060,
            command: "CMD_GET_SVRLIST".into()
        }
    );
    assert_eq!(key.envelope(), 0x0060);
    assert_eq!(key.command(), Some("CMD_GET_SVRLIST"));
    assert_eq!(key.to_string(), "0x0060/CMD_GET_SVRLIST");
}

#[test]
fn the_captured_request_carries_the_fields_the_decompile_says_it_does() {
    // Published reverse engineering lists `CMD_GET_SVRLIST` as sending
    // `timeout=20`, `svrtype="GATE"` and a language. The capture agrees, which
    // is two independent sources meeting.
    let cipher = LoginCipher::pes2013().unwrap();
    let request = envelope::decode_body(&cipher, &captured_packet().body).expect("decodes");
    assert_eq!(request.command(), Some("CMD_GET_SVRLIST"));
    assert_eq!(request.num("timeout"), Some(20));
    assert_eq!(request.text("svrtype"), Some("GATE"));
    assert!(request.text("lang").is_some(), "a language is sent");
    assert_eq!(
        request.num(envelope::RQID),
        Some(1),
        "first request of the connection"
    );
}

#[test]
fn a_real_frame_is_answered_rather_than_dropped() {
    // The server in the capture accepted the connection and sent nothing back,
    // which is why that session went no further. Answering is the whole
    // difference.
    let reply = answer_to(&profile(), &captured_packet()).expect("answered");
    assert_eq!(reply.num(envelope::RQID), Some(1), "matched to the request");
    assert_eq!(
        reply.command(),
        Some("CMD_GET_SVRLIST"),
        "and names the command"
    );
    assert!(
        reply.text(envelope::RESULT).is_some(),
        "and carries a result"
    );
}

#[test]
fn the_server_list_is_refused_by_default_which_is_a_path_the_client_has() {
    // The decompile could not resolve how the client parses a populated server
    // list, so inventing field names would produce a reply that looks right and
    // sends the client nowhere. A failure sends it to `CMD_GET_EULA`, which is
    // its own error branch.
    let reply = answer_to(&profile(), &captured_packet()).expect("answered");
    assert_eq!(
        reply.text(envelope::RESULT),
        Some(ResultCode::Refused.as_str())
    );
    assert!(reply.text(envelope::RESULT).unwrap().starts_with("ERR_"));
}

#[test]
fn the_empty_list_mode_answers_with_success_instead() {
    // For finding out what a client does with an empty list, which cannot be
    // worked out from the decompile.
    let p = profile().server_list(ServerList::Empty);
    let reply = answer_to(&p, &captured_packet()).expect("answered");
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
}

/// The client asks for the server list again on its way out, so it has somewhere
/// to reconnect to. Observed on a recorded session; an earlier version of this
/// server short-circuited `CMD_DISCONNECT` above the handler and sent a bare
/// acknowledgement, which stripped the list.
#[test]
fn a_disconnect_carries_the_server_list_when_there_is_one() {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut request = KvMessage::new();
    request.set_num(envelope::RQID, 8);
    request.set_text(envelope::MSG, "CMD_DISCONNECT");
    let body = envelope::encode_body(&cipher, &request).expect("encodes");
    let packet = Packet::new(ENVELOPE_ID, 1, body);

    let served = profile().server_list(ServerList::Empty);
    let reply = answer_to(&served, &packet).expect("answered");
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    assert!(
        reply.num("server_num").is_some(),
        "the count is written even when empty"
    );

    // A deployment that serves no list still says goodbye.
    let refused = profile();
    let reply = answer_to(&refused, &packet).expect("answered");
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    assert_eq!(reply.num("server_num"), None);
}

#[test]
fn every_other_gate_command_is_acknowledged() {
    let p = profile();
    let cipher = LoginCipher::pes2013().unwrap();
    for command in GATE_COMMANDS {
        if *command == "CMD_GET_SVRLIST" {
            continue;
        }
        let mut request = KvMessage::new();
        request.set_num(envelope::RQID, 3);
        request.set_text(envelope::MSG, command);
        let body = envelope::encode_body(&cipher, &request).expect("encodes");
        let reply = answer_to(&p, &Packet::new(ENVELOPE_ID, 1, body)).expect("answered");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"), "{command}");
        assert_eq!(reply.command(), Some(*command));
        assert_eq!(reply.num(envelope::RQID), Some(3), "{command}");
    }
}

/// An edit made through [`pes_era_keyvalue::gateinfo::InformationFeed::set`]
/// reaches a profile already built, because the profile holds the feed
/// itself rather than a snapshot taken at construction. This is the contract
/// the web panel needs: an admin edit takes effect without restarting the
/// server or rebuilding a listener's profile.
#[test]
fn an_information_list_edit_reaches_a_profile_already_built() {
    use pes_era_keyvalue::gateinfo::{GateInfo, InformationFeed, InformationItem};

    let feed = InformationFeed::default();
    let info = GateInfo {
        information: feed.clone(),
        ..Default::default()
    };
    let p = profile().info(info);

    let before = round_trip(&p, &request("CMD_GET_INFORMATIONLIST"));
    assert_eq!(before.num("info_num"), Some(0));

    feed.set(vec![InformationItem::new(
        1,
        1_700_000_000,
        "Maintenance",
        "Sunday 14:00 UTC",
    )]);

    let after = round_trip(&p, &request("CMD_GET_INFORMATIONLIST"));
    assert_eq!(after.num("info_num"), Some(1));
    let entry = after
        .list("ilist")
        .and_then(|l| l.first())
        .expect("one entry");
    assert_eq!(entry.text("mes_subject"), Some("Maintenance"));
}

#[test]
fn an_unimplemented_command_is_answered_by_name_and_not_dropped() {
    // Silence is the one failure this protocol family cannot diagnose, and the
    // reason `RequestKey` carries a command name at all.
    //
    // What the answer is depends on whether the command changes anything. This
    // one asks, so it gets an empty success: "you have no results" is a real
    // answer. A command that changes something is refused instead; see below and
    // `pes_era_keyvalue::catalog`.
    let reply = round_trip(&profile(), &request("CMD_GET_COMMU_MEMBERSRESULTS"));
    assert_eq!(reply.command(), Some("CMD_GET_COMMU_MEMBERSRESULTS"));
    assert_eq!(reply.num(envelope::RQID), Some(1));
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
}

/// The other half of the rule. Answering a change with success would be a claim
/// the client acts on, so an unmapped one is refused.
#[test]
fn an_unimplemented_change_is_refused_rather_than_falsely_confirmed() {
    let reply = round_trip(&profile(), &request("CMD_DEL_FRIEND"));
    assert_eq!(reply.command(), Some("CMD_DEL_FRIEND"));
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_REFUSED"));
}

/// A name outside the client's own command set is not a command at all, and is
/// refused as unimplemented rather than run through the catalog's rule.
#[test]
fn a_name_outside_the_clients_command_set_is_still_refused() {
    let reply = round_trip(&profile(), &request("CMD_GET_SOMETHING_INVENTED"));
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_REFUSED"));
}

#[test]
fn two_unimplemented_commands_are_two_rows_in_a_coverage_report() {
    // The failure the era split exists to prevent: keyed on the packet id, every
    // missing command in this generation would be one row saying "0x0060".
    use pes_runtime::{Coverage, Gap};

    let p = profile();
    let cipher = LoginCipher::pes2013().unwrap();
    let mut coverage = Coverage::new();
    for command in ["CMD_GET_PLAYERLIST", "CMD_LOGIN", "CMD_GET_PLAYERLIST"] {
        let mut request = KvMessage::new();
        request.set_text(envelope::MSG, command);
        let body = envelope::encode_body(&cipher, &request).expect("encodes");
        let packet = Packet::new(ENVELOPE_ID, 1, body);
        coverage.record(p.request_key(&packet), &packet.body, true, Gap::NoHandler);
    }
    assert_eq!(coverage.distinct(), 2);
    assert_eq!(coverage.total(), 3);
    let report = coverage.report(|id| p.describe(id));
    assert!(report.contains("CMD_LOGIN"), "{report}");
    assert!(report.contains("CMD_GET_PLAYERLIST"), "{report}");
}

#[test]
fn a_frame_we_cannot_decrypt_is_keyed_by_id_and_answered_with_nothing() {
    // The difference between a command nobody implemented and a frame that is
    // not ours. A reply to the second would have to be encrypted under a key the
    // sender evidently is not using.
    let packet = Packet::new(ENVELOPE_ID, 1, vec![0xab; 32]);
    let p = profile();
    assert_eq!(p.request_key(&packet), RequestKey::Id(ENVELOPE_ID));
    assert!(p.unhandled_reply(&RequestKey::Id(ENVELOPE_ID)).is_none());

    let mut out = PacketBuf::new();
    assert!(!p.handle_directly(&packet, &mut out), "not answered");
    assert!(matches!(
        p.parse(ConnId(1), &packet),
        Parsed::Unhandled(RequestKey::Id(_))
    ));
}

#[test]
fn the_gate_touches_no_domain_state() {
    // Everything it serves comes from configuration, so its connections never
    // queue behind the task that owns the World. Same property the other era's
    // gate has, and worth the same measurement.
    assert!(profile().is_stateless());
}

#[test]
fn every_title_of_this_era_can_have_a_gate() {
    for title in [
        Title::Pes2010,
        Title::Pes2011,
        Title::Pes2012,
        Title::Pes2013,
    ] {
        let p = GateProfile::new(title);
        assert_eq!(p.variant(), title);
        assert_eq!(p.variant().era(), pes_proto::Era::KeyValue);
        // One key and one framing across the generation, which is why one
        // profile serves all four.
        assert_eq!(p.framing(), &Framing::PES2013);
    }
}

#[test]
fn the_reply_re_encodes_to_something_our_own_decoder_reads() {
    // Not a check that a client accepts it. Nothing available can check that.
    // What it does check is that the three layers compose in the send direction
    // as well as the receive direction, which the captured frame only exercises
    // one way.
    let cipher = LoginCipher::pes2013().unwrap();
    let reply = profile()
        .answer(&envelope::decode_body(&cipher, &captured_packet().body).expect("decodes"));
    let body = envelope::encode_body(&cipher, &reply).expect("encodes");
    let wire = pes_proto::encode_with(&Framing::PES2013, ENVELOPE_ID, 1, &body);
    let (packet, _) = pes_proto::decode_with(&wire, &Framing::PES2013, DEFAULT_MAX_BODY)
        .expect("decodes")
        .expect("complete");
    let back = envelope::decode_body(&cipher, &packet.body).expect("decodes");
    assert_eq!(back.command(), Some("CMD_GET_SVRLIST"));
    assert_eq!(back.text(envelope::RESULT), reply.text(envelope::RESULT));
}

/// The server list, populated. The client's parser reads seven fields per entry
/// and a count; all eight have to survive the round trip through Blowfish and
/// the payload grammar, or the reply is well-formed and useless.
#[test]
fn a_populated_server_list_survives_the_whole_encoding() {
    use pes_era_keyvalue::{Context, GateServer, ServerListReply};

    let profile = GateProfile::new(Title::Pes2013).serving(ServerListReply::new(vec![
        GateServer::new(Context::Account, "ACCOUNT", "192.0.2.10", 28011),
        GateServer::new(Context::Menu, "Rust", "192.0.2.10", 28012).with_occupancy(7, 500),
        GateServer::new(Context::Chat, "CHAT", "192.0.2.10", 28013),
    ]));

    let reply = round_trip(&profile, &request("CMD_GET_SVRLIST"));
    assert_eq!(
        reply.text("result"),
        Some("NOERR"),
        "a served list is a success"
    );
    assert_eq!(reply.num("server_num"), Some(3));
    let list = reply.list("svrlist").expect("a nested list of records");
    assert_eq!(list[1].text("svrtype"), Some("MENU"));
    assert_eq!(list[1].text("svraddr"), Some("192.0.2.10"));
    assert_eq!(list[1].num("svrport"), Some(28012));
    assert_eq!(list[1].num("player_num"), Some(7));
}

/// The default has not moved. A deployment gets the refusal unless it asks for
/// something else, because the refusal fails along a path the client has code
/// for and a wrong index syntax does not.
#[test]
fn refusing_is_still_what_a_gate_does_unless_told_otherwise() {
    let reply = round_trip(
        &GateProfile::new(Title::Pes2013),
        &request("CMD_GET_SVRLIST"),
    );
    assert_eq!(reply.text("result"), Some("ERR_REFUSED"));
    assert_eq!(
        reply.num("server_num"),
        None,
        "no list at all, not an empty one"
    );
}

/// Empty is a third outcome and not the same as refusing: success with a count
/// of zero, for finding out what the client does with it.
#[test]
fn an_empty_list_is_a_success_carrying_a_count_of_zero() {
    let profile = GateProfile::new(Title::Pes2013).server_list(ServerList::Empty);
    let reply = round_trip(&profile, &request("CMD_GET_SVRLIST"));
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.num("server_num"), Some(0));
}

/// Context tags are read off requests, which is how a server can tell which
/// context a client believes it is in without tracking the socket.
#[test]
fn a_request_names_the_context_it_believes_it_is_in() {
    use pes_era_keyvalue::context::{context_of, context_of_detailed, Tag};
    use pes_era_keyvalue::Context;

    let gate =
        pes_proto::KvMessage::parse_payload(r#"rqid=1,svrtype="GATE",msg="CMD_GET_SVRLIST""#);
    assert_eq!(context_of(&gate), Some(Context::Gate));

    let netclient = pes_proto::KvMessage::parse_payload(r#"svrtype="NETCLIENT""#);
    assert_eq!(context_of_detailed(&netclient), Tag::NetClient);
}
