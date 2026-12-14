//! The 2021 generation, through the service layer that answers it.
//!
//! `crates/pes-proto/tests/pes2021_capture.rs` checks the wire codec against the
//! captured session. This checks the layer above it: that a real client's frame
//! body reaches a handler as an ordinary [`KvMessage`] with its command under
//! the name every handler already uses, and that a reply goes back out in the
//! encoding the client reads.

use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_proto::crypt::{BlowfishOrder, LoginCipher, BLOWFISH_PES2013};
use pes_proto::{Framing, KvMessage, Title};

#[path = "support/mod.rs"]
mod support;

const HEADER: usize = 8;
const DIGEST: usize = 16;

fn cipher() -> LoginCipher {
    LoginCipher::with_order(&BLOWFISH_PES2013, BlowfishOrder::Standard)
        .expect("the shipped key is a valid blowfish key")
}

/// The first frame body a real client sent, taken from the capture.
fn first_client_body() -> Option<Vec<u8>> {
    let text = support::capture("pes2021/raw/gate-session-2026-09-14.jsonl")?;
    let line = text.lines().next().expect("the capture is not empty");
    let v: serde_json::Value = serde_json::from_str(line).expect("json");
    let hex = v["bytes"].as_str().expect("hex bytes");
    let mut frame: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).expect("hex"))
        .collect();
    pes_proto::xor::xor_in_place_with(&mut frame, Framing::PES2021.key);
    let len = u16::from_be_bytes([frame[2], frame[3]]) as usize;
    Some(frame[HEADER + DIGEST..HEADER + DIGEST + len].to_vec())
}

#[test]
fn the_format_follows_the_title_rather_than_configuration() {
    assert_eq!(BodyFormat::of(Title::Pes2021), BodyFormat::MessagePack);
    for text_era in [
        Title::Pes2010,
        Title::Pes2011,
        Title::Pes2012,
        Title::Pes2013,
    ] {
        assert_eq!(BodyFormat::of(text_era), BodyFormat::Text, "{text_era}");
    }
}

/// The point of the whole exercise: a captured request reaches a handler.
#[test]
fn a_real_clients_request_decodes_through_the_service_layer() {
    let Some(body) = first_client_body() else {
        return;
    };
    let request = envelope::decode_body_for(BodyFormat::MessagePack, &cipher(), &body)
        .expect("the body a real client sent must decode");

    // Named `msgid` on the wire and `msg` here, so every handler and dispatcher
    // written for the older titles works unchanged.
    assert_eq!(request.command(), Some("CMD_GET_SVRLIST"));
    assert_eq!(request.num("rqid"), Some(1));
    assert_eq!(request.text("svrtype"), Some("GATE"));
    assert_eq!(request.text("client"), Some("NETCLIENT"));
}

#[test]
fn a_reply_goes_back_in_the_encoding_the_client_reads() {
    let mut reply = KvMessage::new();
    reply
        .set_text("msg", "CMD_GET_SVRLIST")
        .set_num("rqid", 1)
        .set_text("result", "NOERR");

    let body = envelope::encode_body_for(BodyFormat::MessagePack, &cipher(), &reply)
        .expect("a reply encodes");
    assert_eq!(
        body.len() % 8,
        0,
        "the body is padded to the cipher's block size"
    );

    let back = envelope::decode_body_for(BodyFormat::MessagePack, &cipher(), &body)
        .expect("our own reply reads back");
    assert_eq!(back.command(), Some("CMD_GET_SVRLIST"));
    assert_eq!(back.num("rqid"), Some(1));
    assert_eq!(back.text("result"), Some("NOERR"));
}

/// A 2021 body handed to the older decoder is refused rather than half-read.
///
/// This is what the server did with the first frame a client ever sent it: the
/// frame passed its digest and the body did not read, because the 2013 inner
/// header requires its two lengths to be equal and the 2021 one does not.
#[test]
fn the_older_decoder_refuses_a_2021_body_instead_of_guessing() {
    let Some(body) = first_client_body() else {
        return;
    };
    let result = envelope::decode_body_for(BodyFormat::Text, &cipher(), &body);
    assert!(
        result.is_err(),
        "the text decoder must not claim to read a MessagePack body"
    );
}

/// The version reply tells the client about the build it is actually running.
///
/// A 2021 client sends its own `patch_version` in the request, and a recorded session
/// answers with the same string plus six fields the older titles never ask
/// about. Answering with the 2013 defaults claims a build the player does not
/// have, and leaves six fields absent entirely.
#[test]
fn a_2021_gate_answers_the_versions_that_generation_asks_for() {
    use pes_era_keyvalue::gate::GateProfile;

    let gate = GateProfile::new(Title::Pes2021);
    let mut request = KvMessage::new();
    request
        .set_text("msg", "CMD_GET_SVRVERSION")
        .set_num("rqid", 3)
        .set_text("svrtype", "GATE")
        .set_text("client", "NETCLIENT")
        .set_text("patch_version", "1.07.02")
        .set_text("dlc_version", "7.00");

    let reply = gate.answer(&request);
    assert_eq!(reply.text("result"), Some("NOERR"));
    // Matching what the client reported, which is what the recorded session sent.
    assert_eq!(reply.text("patch_version"), Some("1.07.02"));
    assert_eq!(reply.text("version"), Some("1.07.02"));
    assert_eq!(reply.text("dlc_version"), Some("7.00"));
    for extra in [
        "livedata_version",
        "eula_myclub_version",
        "eula_privacy_policy_version",
        "eula_privacy_notice_version",
        "eula_privacy_policy_california_version",
        "eula_privacy_policy_japan_version",
    ] {
        assert!(
            reply.text(extra).is_some(),
            "{extra} is missing from the reply"
        );
    }
}

/// The older titles keep exactly the four fields their clients read.
#[test]
fn an_older_gate_does_not_grow_the_2021_fields() {
    use pes_era_keyvalue::gate::GateProfile;

    let gate = GateProfile::new(Title::Pes2013);
    let mut request = KvMessage::new();
    request
        .set_text("msg", "CMD_GET_SVRVERSION")
        .set_num("rqid", 1)
        .set_text("svrtype", "GATE");
    let reply = gate.answer(&request);
    assert!(
        reply.text("livedata_version").is_none(),
        "a 2013 client never asks for it"
    );
}

/// Refusing the nation list is what a client reports as C_JTMY_0096.
#[test]
fn the_gate_answers_the_nation_commands_rather_than_refusing_them() {
    use pes_era_keyvalue::gate::GateProfile;

    let gate = GateProfile::new(Title::Pes2021);
    for command in ["CMD_GET_EULA_NATION_LIST", "CMD_GET_EULA_NATION_CODE"] {
        let mut request = KvMessage::new();
        request
            .set_text("msg", command)
            .set_num("rqid", 5)
            .set_text("svrtype", "GATE")
            .set_text("client", "NETCLIENT");
        let reply = gate.answer(&request);
        assert_eq!(reply.text("result"), Some("NOERR"), "{command} was refused");
    }
}

/// The client indexes the URL list by kind, so every kind it looks for has to
/// be present under exactly the name it looks for.
#[test]
fn the_url_list_carries_the_kinds_a_2021_client_looks_for() {
    use pes_era_keyvalue::gateinfo::{pes2021_urls, PES2021_URL_KINDS};

    let urls = pes2021_urls("http://10.0.0.5:5000/");
    assert_eq!(urls.len(), PES2021_URL_KINDS.len());
    // The seventeen the recorded session's reply carried, the six ranking boards and
    // four myClub boards this server serves beside them, and five account
    // services (`pes_service_gate::account_services`).
    assert_eq!(urls.len(), 17 + 6 + 4 + 5);

    // The two that matter most: where the client authenticates, and where it
    // asks for a relay when the players cannot reach each other.
    let kinds: Vec<&str> = urls.iter().map(|u| u.kind.as_str()).collect();
    for required in ["AUTH_STEAM", "GET_TURN_SERVER_LIST", "EULA_PES"] {
        assert!(
            kinds.contains(&required),
            "{required} missing from {kinds:?}"
        );
    }
    // A trailing slash on the base must not produce a doubled one.
    assert!(
        urls.iter().all(|u| !u.url.contains(":5000//")),
        "doubled slash in a url"
    );
}

/// The 2021 entries carry two keys; the older ones carry five.
#[test]
fn a_url_entry_is_written_in_the_form_its_generation_reads() {
    use pes_era_keyvalue::gate::GateProfile;
    use pes_proto::KvValue;

    let ask = |title: Title| {
        let mut request = KvMessage::new();
        request
            .set_text("msg", "CMD_GET_URLLIST")
            .set_num("rqid", 2)
            .set_text("svrtype", "GATE");
        GateProfile::new(title).answer(&request)
    };

    let older = ask(Title::Pes2013);
    if let Some(KvValue::List(entries)) = older.get("ulist") {
        if let Some(first) = entries.first() {
            assert!(
                first.num("file_size").is_some(),
                "the 2013 form carries a size"
            );
        }
    }

    // A 2021 gate with no configured urls still answers, and any entry it does
    // carry is written short.
    let newer = ask(Title::Pes2021);
    assert_eq!(newer.text("result"), Some("NOERR"));
    if let Some(KvValue::List(entries)) = newer.get("ulist") {
        for entry in entries {
            assert!(entry.text("type").is_some());
            assert!(entry.text("url").is_some());
            assert!(
                entry.num("file_size").is_none(),
                "the 2021 form carries no size"
            );
        }
    }
}

/// The 2021 entry form drops the display name the older one carries.
#[test]
fn a_server_list_entry_is_written_in_its_generations_form() {
    use pes_era_keyvalue::context::Context;
    use pes_era_keyvalue::svrlist::{GateServer, ServerListReply};

    let list = ServerListReply::new(vec![
        GateServer::new(Context::Gate, "GATE", "10.0.0.5", 10000).with_occupancy(0, 100),
        GateServer::new(Context::Account, "ACCOUNT", "10.0.0.5", 10000).with_occupancy(0, 100),
    ]);

    let mut older = KvMessage::new();
    list.write_into(&mut older);
    let entries = older.list("svrlist").expect("a list");
    assert_eq!(
        entries[0].text("svrname"),
        Some("GATE"),
        "the 2013 form carries a name"
    );

    let mut newer = KvMessage::new();
    list.write_into_2021(&mut newer);
    let entries = newer.list("svrlist").expect("a list");
    assert_eq!(newer.num("server_num"), Some(2));
    for entry in entries {
        assert!(
            entry.text("svrname").is_none(),
            "the 2021 form carries no name"
        );
        assert!(entry.text("svrtype").is_some());
        assert!(entry.num("svrport").is_some());
        assert_eq!(entry.num("max_player_num"), Some(100));
    }
    // Every context on one port, which is what the generation does.
    assert_eq!(entries[0].num("svrport"), entries[1].num("svrport"));
}

/// The command a 2021 client sends on opening an online mode.
///
/// Observed carrying `kind`, `package_type`, `region`, `lang` and an empty
/// `nation_code_select`. Refusing it is what the client reports as
/// `C_HQVP_0096`, so it is acknowledged; what the list itself carries is not
/// established, and an empty one is the same state as a deployment with no
/// news.
#[test]
fn the_gate_acknowledges_the_global_info_list() {
    use pes_era_keyvalue::gate::GateProfile;

    let mut request = KvMessage::new();
    request
        .set_text("msg", "CMD_GET_GLOBALINFOTITLELIST")
        .set_num("rqid", 21)
        .set_text("svrtype", "GATE")
        .set_text("client", "NETCLIENT")
        .set_text("kind", "DEFAULT")
        .set_text("package_type", "DEFAULT")
        .set_text("region", "REGION_US");

    let reply = GateProfile::new(Title::Pes2021).answer(&request);
    assert_eq!(
        reply.text("result"),
        Some("NOERR"),
        "refusing it stops the client"
    );
    assert_eq!(
        reply.num("rqid"),
        Some(21),
        "the client matches replies by rqid"
    );
}

/// Zeroing a document's version does not stop a client demanding it - see
/// `Versions::without_terms` - but it is still what the field says, and a
/// deployment that sets it needs every one of the six zeroed together.
#[test]
fn without_terms_zeroes_every_document_a_client_would_demand() {
    use pes_era_keyvalue::gateinfo::Versions;

    let v = Versions::pes2021().without_terms();
    assert_eq!(v.eula, "0");
    let extended = v.extended.clone().expect("2021 carries the extended set");
    assert_eq!(extended.eula_myclub, "0");
    assert_eq!(extended.eula_privacy_policy, "0");
    // Which documents a client demands is unrelated to the build it is told.
    assert_eq!(v.patch, Versions::pes2021().patch);
}

/// The count field is spelled with three n's on the wire. The recorded session carries
/// `annnounce_info_list_num`, and a client presumably reads that name verbatim.
#[test]
fn the_announcement_count_keeps_konamis_spelling() {
    use pes_era_keyvalue::gateinfo::{ANNOUNCE_LIST, ANNOUNCE_LIST_NUM};

    assert_eq!(ANNOUNCE_LIST_NUM, "annnounce_info_list_num");
    assert_eq!(ANNOUNCE_LIST, "announce_info_list");

    let mut reply = pes_proto::KvMessage::new();
    pes_era_keyvalue::gateinfo::write_announcements(&mut reply);
    assert_eq!(
        reply.num(ANNOUNCE_LIST_NUM),
        Some(0),
        "a count is read before a loop"
    );
    assert!(reply.list(ANNOUNCE_LIST).is_some_and(|l| l.is_empty()));
}

/// A recorded session answers a 2021 client's disconnect with the request echoed
/// back and no server list. This server used to attach the list, which is right
/// for the older generations and not for this one.
#[test]
fn a_2021_disconnect_is_echoed_back_without_a_server_list() {
    use pes_era_keyvalue::context::Context;
    use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
    use pes_era_keyvalue::service::ContextHandler;
    use pes_proto::{KvMessage, Title};

    let p = profile(Title::Pes2021, &Pes2021Config::default());
    let mut request = KvMessage::new();
    request
        .set_text("msg", "CMD_DISCONNECT")
        .set_num("rqid", 20)
        .set_text("svrtype", Context::Gate.svrtype())
        .set_text("client", "NotImplement")
        .set_text("logoutstat", "FIN");

    let reply = p.handler().answer(&request).expect("answered");
    assert_eq!(reply.text("client"), Some("NotImplement"));
    assert_eq!(reply.text("logoutstat"), Some("FIN"));
    assert!(
        reply.get("svrlist").is_none(),
        "the 2021 disconnect carries no list"
    );
    assert!(reply.get("server_num").is_none());
}
