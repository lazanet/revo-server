//! PES 2017's competition entry, through the chain a PES 2017 listener serves.
//!
//! The Compe screens send `CMD_JOIN_COMPLG` and arm
//! `CMD_REQWATCH_COMPLG_PLAYERNUM` (`corpus/pes2017/reference/flow-online-nodes.txt`),
//! and both used to fall through to the catalog, which refuses a mutation it
//! cannot keep. PES 2013's chain answered both all along.

use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::service::{ContextHandler, ContextService};
use pes_era_keyvalue::svrlist::ServerListReply;
use pes_proto::{KvMessage, Title};
use pes_world::ids::ConnId;

const ALICE: u64 = 76561198101724527;
const BOB: u64 = 76561198000000001;

/// Competition 12 is one the operator defined; PES 2017 offers only those.
fn defined() {
    pes_era_keyvalue::pes2013_compe::configure(vec![pes_era_keyvalue::pes2013_compe::Offer {
        compe: 12,
        name: "Test Cup",
        capacity: 2,
        window: Some((0, i64::MAX / 2)),
    }]);
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", command)
        .set_num("rqid", 4)
        .set_text("svrtype", "MENU");
    m
}

fn logged_in(config: &Pes2021Config, steam_id: u64) -> Pes2021Profile {
    let p = profile(Title::Pes2017, config);
    let mut login = request("CMD_LOGIN");
    login.set_text("username", &format!("{steam_id:x}"));
    assert_eq!(p.answer(&login).text("result"), Some("NOERR"));
    p
}

fn join(p: &Pes2021Profile, competition: i64) -> KvMessage {
    let mut r = request("CMD_JOIN_COMPLG");
    r.set_num("compe_id", competition)
        .set_text("is_entry", "YES");
    p.answer(&r)
}

fn players(p: &Pes2021Profile) -> Option<i64> {
    let reply = p.answer(&request("CMD_REQWATCH_COMPLG_PLAYERNUM"));
    assert_eq!(reply.text("result"), Some("NOERR"));
    reply.num("player_num")
}

#[test]
fn pes2017_enters_a_competition_instead_of_refusing() {
    defined();
    let config = Pes2021Config::default();
    let alice = logged_in(&config, ALICE);
    let reply = join(&alice, 12);
    assert_eq!(reply.text("result"), Some("NOERR"));
    assert_eq!(reply.text("is_select_team"), Some("YES"));
    assert_eq!(reply.num("rqid"), Some(4));
    assert_eq!(players(&alice), Some(1));
}

/// The count is of real entries, made on other connections.
#[test]
fn the_player_count_is_of_everyone_who_entered_the_same_competition() {
    defined();
    let config = Pes2021Config::default();
    let (alice, bob) = (logged_in(&config, ALICE), logged_in(&config, BOB));
    join(&alice, 12);
    join(&bob, 12);
    assert_eq!(players(&alice), Some(2));
    assert_eq!(
        bob.answer(&request("CMD_LEAVE_COMPLG")).text("result"),
        Some("NOERR")
    );
    assert_eq!(players(&alice), Some(1));
    assert_eq!(players(&bob), Some(0), "Bob has entered nothing");
}

/// A client that has not logged in has no player to enter, and the flag is
/// there anyway, since PES 2013's parser drops a reply without it.
#[test]
fn an_entry_with_no_login_is_refused_with_the_flag() {
    defined();
    let p = profile(Title::Pes2017, &Pes2021Config::default());
    let reply = join(&p, 12);
    assert_eq!(reply.text("result"), Some("ERR_REFUSED"));
    assert_eq!(reply.text("is_select_team"), Some("NO"));
}

fn refused<H: ContextHandler>(service: &ContextService<H>, command: &str) -> bool {
    let r = request(command);
    service.handler().world_command(ConnId(1), &r).is_none()
        && service.answer(&r).text("result") == Some("ERR_REFUSED")
}

/// No command in PES 2017's schema is refused by its chain while PES 2013's
/// chain answers it. Only commands neither title's chain can keep are refused
/// by both: the console-only `CMD_AUTH_NPTICKET` and `CMD_SET_XSESSION`.
#[test]
fn pes2017_refuses_nothing_another_title_answers() {
    let schema = pes_era_keyvalue::schema::for_title(Title::Pes2017).expect("PES 2017's schema");
    let pes2017 = logged_in(
        &Pes2021Config {
            server_list: Some(ServerListReply::default()),
            ..Default::default()
        },
        ALICE,
    );
    let pes2013 = LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default());
    let pes2021 = profile(Title::Pes2021, &Pes2021Config::default());
    let mut refused_here = Vec::new();
    for (name, command) in schema {
        if command.is_http() || !refused(&pes2017, name) {
            continue;
        }
        refused_here.push(name.as_str());
        assert!(
            refused(&pes2013, name) && refused(&pes2021, name),
            "{name} is refused for PES 2017 and answered for another title",
        );
    }
    assert_eq!(refused_here, ["CMD_AUTH_NPTICKET", "CMD_SET_XSESSION"]);
}

/// A competition nobody defined is one whose entries have closed.
#[test]
fn an_undefined_competition_cannot_be_entered() {
    defined();
    let alice = logged_in(&Pes2021Config::default(), ALICE);
    assert_eq!(
        join(&alice, 13).text("result"),
        Some("ERR_COMPE_AFTER_ENTRYTIME")
    );
}
