//! PES 2014's boot requests, as the retail client sent them, answered by the
//! gate and by the menu service.
//!
//! OBSERVED, 2026-10-22: the six request bodies below are the JSON a retail
//! client sent from launch to its main menu (a scratch responder logged them
//! decoded; the first one's whole packet is checked byte for byte in
//! `pes2014_body.rs`). The first four arrive on the first gate connection, the
//! last two on a second connection to the list's GATE entry, port 9010
//! (OBSERVED 2026-10-23 against `revoserver`: the hook's connect log and the
//! gate's own log), the second of them tagged `MENU`.
//!
//! READ: what the client reads back from each reply is the field list of its
//! generated codec (`corpus/pes2014/reference/command-schema.txt`).

use pes_era_keyvalue::envelope::{self, BodyFormat};
use pes_era_keyvalue::gate::GateHandler;
use pes_era_keyvalue::gateinfo::Versions;
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler, MENU_GATE_COMMANDS};
use pes_era_keyvalue::{Context, ContextHandler};
use pes_proto::{KvMessage, LoginCipher, Title};

const GET_SVRLIST: &str = r#"{"client":"NETCLIENT","lang":"EN","msgid":"CMD_GET_SVRLIST","rqid":1,"svrtype":"GATE","timeout":0}"#;
const GET_URLLIST_GATE: &str = r#"{"client":"NETCLIENT","lang":"EN","msgid":"CMD_GET_URLLIST","region":"REGION_NA","rqid":2,"svrtype":"GATE"}"#;
const GET_SVRVERSION: &str =
    r#"{"client":"NETCLIENT","msgid":"CMD_GET_SVRVERSION","rqid":3,"svrtype":"GATE"}"#;
const GET_SVRTIME: &str =
    r#"{"client":"NETCLIENT","msgid":"CMD_GET_SVRTIME","rqid":4,"svrtype":"GATE"}"#;
const GET_URLLIST_MENU_CONN: &str = r#"{"client":"NETCLIENT","lang":"EN","msgid":"CMD_GET_URLLIST","region":"REGION_NA","rqid":5,"svrtype":"GATE"}"#;
const GET_GLOBALINFOTITLELIST: &str = r#"{"client":"NETCLIENT","lang":"EN","msgid":"CMD_GET_GLOBALINFOTITLELIST","region":"REGION_NA","rqid":6,"svrtype":"MENU"}"#;

/// The request as the server decodes it: the JSON behind a stored inner header,
/// padded to the cipher's block and enciphered, then read back through the
/// service's own body decoder.
fn client_request(json: &str) -> KvMessage {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut body = Vec::new();
    body.extend_from_slice(&(json.len() as u32).to_be_bytes());
    body.extend_from_slice(&(json.len() as u32).to_be_bytes());
    body.push(0);
    body.extend_from_slice(json.as_bytes());
    while body.len() % 8 != 0 {
        body.push(0);
    }
    cipher.encrypt(&mut body).unwrap();
    envelope::decode_body_for(BodyFormat::Json, &cipher, &body).unwrap()
}

#[test]
fn the_retail_requests_decode_to_the_commands_the_gate_answers() {
    for (json, command, rqid) in [
        (GET_SVRLIST, "CMD_GET_SVRLIST", 1),
        (GET_URLLIST_GATE, "CMD_GET_URLLIST", 2),
        (GET_SVRVERSION, "CMD_GET_SVRVERSION", 3),
        (GET_SVRTIME, "CMD_GET_SVRTIME", 4),
        (GET_URLLIST_MENU_CONN, "CMD_GET_URLLIST", 5),
        (GET_GLOBALINFOTITLELIST, "CMD_GET_GLOBALINFOTITLELIST", 6),
    ] {
        let request = client_request(json);
        assert_eq!(request.command(), Some(command));
        assert_eq!(request.num("rqid"), Some(rqid));
    }
}

/// `CMD_GET_SVRVERSION` carries the client's own versions back, so no version
/// reads as an update. READ for the client's values (game `1.00`, data packs
/// `0.00`), OBSERVED for the dialog a `dlc_version` of `1.00` caused.
#[test]
fn the_version_reply_is_the_clients_own_versions() {
    let gate = GateHandler::for_title(Title::Pes2014);
    let reply = gate.answer(&client_request(GET_SVRVERSION)).unwrap();
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.num("rqid"), Some(3));
    let want = Versions::pes2014();
    assert_eq!(reply.text("version"), Some(want.patch.as_str()));
    assert_eq!(reply.text("patch_version"), Some("1.00"));
    assert_eq!(reply.text("dlc_version"), Some("0.00"));
    assert_eq!(reply.text("eula_version"), Some("1"));
    // The four the codec reads and nothing from the 2021 generation.
    assert!(reply.text("livedata_version").is_none());
}

#[test]
fn the_time_is_unix_seconds() {
    let gate = GateHandler::for_title(Title::Pes2014);
    let reply = gate.answer(&client_request(GET_SVRTIME)).unwrap();
    assert!(reply.num("date").unwrap() > 1_700_000_000);
}

fn menu_service() -> LobbyProfile {
    LobbyProfile::menu_and_rooms(
        Title::Pes2014,
        MenuHandler::default().with_gate_info(Some(GateHandler::for_title(Title::Pes2014))),
    )
}

/// The second connection goes to the `MENU` entry, so that service has to
/// answer what the client asks there, and must not call a `GATE`-tagged
/// request a misdirection.
#[test]
fn the_menu_service_answers_the_second_connections_requests() {
    let menu = menu_service();
    assert!(menu.handler().serves(Context::Gate));
    assert!(menu.handler().serves(Context::Menu));

    let urls = menu.answer(&client_request(GET_URLLIST_MENU_CONN));
    assert_eq!(urls.text("result"), Some("NOERR"));
    assert_eq!(urls.num("rqid"), Some(5));
    // The count is written even for an empty list, and the list under its name.
    assert!(urls.num("url_num").is_some());
    assert!(urls.list("ulist").is_some());

    let titles = menu.answer(&client_request(GET_GLOBALINFOTITLELIST));
    assert_eq!(titles.text("result"), Some("NOERR"));
    assert_eq!(titles.num("rqid"), Some(6));
    // The client's own spelling, three n's.
    assert_eq!(titles.num("annnounce_info_list_num"), Some(0));
    assert!(titles.list("announce_info_list").is_some());
}

/// Both services give the same URL list, so a client that asked on either
/// connection would be told the same thing.
#[test]
fn the_gate_and_the_menu_agree_on_the_url_list() {
    let gate = GateHandler::for_title(Title::Pes2014);
    let on_gate = gate.answer(&client_request(GET_URLLIST_GATE)).unwrap();
    let on_menu = menu_service().answer(&client_request(GET_URLLIST_GATE));
    assert_eq!(on_gate.num("url_num"), on_menu.num("url_num"));
    assert_eq!(on_gate.list("ulist"), on_menu.list("ulist"));
}

#[test]
fn only_pes2014_attaches_the_gate_commands_to_the_menu() {
    let plain = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
    assert!(!plain.handler().serves(Context::Gate));
    for command in MENU_GATE_COMMANDS {
        assert!(command.starts_with("CMD_GET_"), "{command}");
    }
}

/// A reply of the shape the client reads survives the JSON body.
#[test]
fn the_menu_reply_round_trips_through_the_json_body() {
    let cipher = LoginCipher::pes2013().unwrap();
    let reply = menu_service().answer(&client_request(GET_GLOBALINFOTITLELIST));
    let body = envelope::encode_body_for(BodyFormat::Json, &cipher, &reply).unwrap();
    let back = envelope::decode_body_for(BodyFormat::Json, &cipher, &body).unwrap();
    assert_eq!(back.command(), Some("CMD_GET_GLOBALINFOTITLELIST"));
    assert_eq!(back.num("rqid"), Some(6));
    assert_eq!(back.text("result"), Some("NOERR"));
}

/// The announcement list is tagged `MENU` but travels on the connection to the
/// GATE entry (OBSERVED), so the gate counts it as its own and answers it.
#[test]
fn the_gate_answers_the_menu_tagged_announcement_request() {
    let gate = GateHandler::for_title(Title::Pes2014);
    assert!(gate.serves(Context::Gate));
    assert!(gate.serves(Context::Menu));
    let reply = gate
        .answer(&client_request(GET_GLOBALINFOTITLELIST))
        .unwrap();
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.num("rqid"), Some(6));
    assert!(!GateHandler::for_title(Title::Pes2013).serves(Context::Menu));
}
