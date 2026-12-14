//! PES 2010-2013's TCP login, bound to the Konami ID check before it.
//!
//! Driven through the real lobby chain, because the login is routed from the
//! catalog while the challenge it has to cover is issued by the handshake
//! inside it, and only the assembled chain shows the two agree.

use pes_era_keyvalue::bridge::{claim_account_for, stable_id_for, ProfileStore};
use pes_era_keyvalue::konami_login::{handshake_hash, KonamiLogins, Unbound};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::kv::KvMessage;
use pes_proto::Title;
use pes_world::command::{Command, Message, Operation, Reject};
use pes_world::ids::{ConnId, UserId};

/// `md5("pass1234")`, what a retail client posts as `passwd` and this server
/// hands back as `loginid_password`.
const SECRET: &str = "b4af804009cb036a4ccdc33431ef9ac9";

fn lobby(
    logins: Option<KonamiLogins>,
    store: Option<std::sync::Arc<dyn ProfileStore>>,
) -> LobbyProfile {
    let menu = match logins {
        Some(l) => MenuHandler::default().with_konami_logins(l),
        None => MenuHandler::default(),
    };
    LobbyProfile::menu_and_rooms_with_profiles(Title::Pes2013, menu, store)
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", command);
    m.set_num("rqid", 1);
    m
}

/// The challenge this chain issues, read the way the client reads it.
fn challenge(profile: &LobbyProfile) -> String {
    let req = request("MSG_REQCCODE");
    let ack = profile.handler().answer(&req).expect("acknowledged");
    let frames = profile.handler().follow_up(&req, &ack);
    frames
        .iter()
        .find_map(|f| f.text("ccode"))
        .expect("MSG_CHALLENGE carries ccode")
        .to_string()
}

fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn reqauth(uname: &str, hash: Option<&str>) -> KvMessage {
    let mut m = request("MSG_REQAUTH");
    m.set_num("rqid", 2);
    m.set_text("uname", uname);
    if let Some(h) = hash {
        m.set_text("hash", h);
    }
    m
}

/// What a retail client sends after a successful `gameid_auth`.
fn honest(profile: &LobbyProfile, uname: &str, secret: &str) -> KvMessage {
    let hash = handshake_hash(uname, &hex_bytes(&challenge(profile)), secret);
    reqauth(uname, Some(&hash))
}

fn login(profile: &LobbyProfile, request: &KvMessage) -> Command {
    profile
        .handler()
        .world_command(ConnId(7), request)
        .expect("the handshake login is routed")
}

#[test]
fn a_login_that_passed_gameid_auth_is_admitted() {
    let logins = KonamiLogins::new(Unbound::Refuse);
    logins.record("kl-honest", SECRET);
    let profile = lobby(Some(logins), None);
    let command = login(&profile, &honest(&profile, "kl-honest", SECRET));
    assert!(
        matches!(command, Command::Authenticated { .. }),
        "{command:?}"
    );
}

#[test]
fn a_hash_without_the_secret_is_refused() {
    let logins = KonamiLogins::new(Unbound::Admit);
    logins.record("kl-victim", SECRET);
    let profile = lobby(Some(logins), None);
    for forged in [
        honest(&profile, "kl-victim", "guess"),
        reqauth("kl-victim", None),
    ] {
        let command = login(&profile, &forged);
        assert!(
            matches!(command, Command::RefuseLogin { conn: ConnId(7) }),
            "{command:?}"
        );
    }
}

/// A hash recorded off another connection covers that connection's
/// challenge, and each chain draws its own.
#[test]
fn a_replayed_hash_is_refused_on_a_new_connection() {
    let logins = KonamiLogins::new(Unbound::Refuse);
    logins.record("kl-replayed", SECRET);
    let first = lobby(Some(logins.clone()), None);
    let recorded = honest(&first, "kl-replayed", SECRET);
    let second = lobby(Some(logins), None);
    let _ = challenge(&second);
    assert!(matches!(
        login(&second, &recorded),
        Command::RefuseLogin { .. }
    ));
}

#[test]
fn a_name_nobody_authenticated_follows_the_auth_mode() {
    let registered = lobby(Some(KonamiLogins::new(Unbound::Refuse)), None);
    assert!(matches!(
        login(&registered, &reqauth("kl-nobody", None)),
        Command::RefuseLogin { .. }
    ));
    let open = lobby(Some(KonamiLogins::new(Unbound::Admit)), None);
    assert!(matches!(
        login(&open, &reqauth("kl-nobody-open", None)),
        Command::Authenticated { .. }
    ));
    // And a deployment that wires nothing behaves as this era always did.
    let unwired = lobby(None, None);
    assert!(matches!(
        login(&unwired, &reqauth("kl-unwired", None)),
        Command::Authenticated { .. }
    ));
}

/// A refused login still gets both handshake frames, so the client is told
/// rather than left waiting.
#[test]
fn a_refusal_is_answered_on_both_handshake_frames() {
    let profile = lobby(None, None);
    let frames = profile.handler().render_world(&Message::Rejected {
        operation: Operation::Authenticate,
        reason: Reject::NotAuthenticated,
    });
    let names: Vec<_> = frames.iter().filter_map(|f| f.command()).collect();
    assert_eq!(names, ["MSG_REQAUTH", "MSG_AUTHRESULT"], "{frames:?}");
    assert!(frames
        .iter()
        .all(|f| f.text("result") == Some("ERR_REFUSED")));
}

/// Two names that hash to one account id. Found by search; FNV-1a over 31
/// bits collides within a few thousand names.
const COLLIDING: (&str, &str) = ("player2599", "player1000912");

#[test]
fn a_name_colliding_with_a_claimed_account_is_refused() {
    assert_eq!(stable_id_for(COLLIDING.0), stable_id_for(COLLIDING.1));
    assert!(claim_account_for(COLLIDING.0));
    let profile = lobby(None, None);
    assert!(matches!(
        login(&profile, &reqauth(COLLIDING.1, None)),
        Command::RefuseLogin { .. }
    ));
    // The first name keeps its account, on the same id it always had.
    let command = login(&profile, &reqauth(COLLIDING.0, None));
    let Command::Authenticated { account, .. } = command else {
        panic!("{command:?}")
    };
    assert_eq!(account.id, UserId(stable_id_for(COLLIDING.0)));
}

/// Every account and profile already stored is keyed by this value.
#[test]
fn stored_account_ids_do_not_move() {
    assert_eq!(stable_id_for("tester"), 1_201_029_366);
}

#[derive(Debug)]
struct OwnedBy(&'static str);

impl ProfileStore for OwnedBy {
    fn profiles_of(&self, _user: UserId) -> Vec<pes_world::model::Profile> {
        Vec::new()
    }
    fn claim_name(&self, _user: UserId, name: &str) -> Option<bool> {
        Some(name == self.0)
    }
}

/// A store that remembers names outlives the process, so its answer wins over
/// what this process happens to have seen.
#[test]
fn the_store_s_owner_wins() {
    let store: std::sync::Arc<dyn ProfileStore> = std::sync::Arc::new(OwnedBy("kl-owner"));
    let profile = lobby(None, Some(store));
    assert!(matches!(
        login(&profile, &reqauth("kl-owner", None)),
        Command::Authenticated { .. }
    ));
    assert!(matches!(
        login(&profile, &reqauth("kl-intruder", None)),
        Command::RefuseLogin { .. }
    ));
}

#[test]
fn cmd_login_needs_the_secret_it_was_handed() {
    let logins = KonamiLogins::new(Unbound::Admit);
    logins.record("kl-cmdlogin", SECRET);
    let bridge = pes_era_keyvalue::bridge::WorldBridge::default().with_konami_logins(logins);
    let mut req = request("CMD_LOGIN");
    req.set_text("loginid", "kl-cmdlogin");
    req.set_text("loginid_password", "wrong");
    assert!(matches!(
        bridge.world_command(ConnId(9), &req),
        Some(Command::RefuseLogin { .. })
    ));
    req.set_text("loginid_password", SECRET);
    assert!(matches!(
        bridge.world_command(ConnId(9), &req),
        Some(Command::Authenticated { .. })
    ));
}
