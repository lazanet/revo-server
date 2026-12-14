//! `auth.mode = "registered"` on every fixed-binary title's `0x3003`.
//!
//! For each title: a credential no panel account linked is answered with the
//! refusal code and tells the World nothing, and the account table gains no
//! row. A credential the panel linked still logs in. Run against the real
//! SQLite store, the way the panel links.

use std::sync::{Arc, Mutex};

use pes_era_fixedbinary::profile_pes2008::Pes2008Profile;
use pes_era_fixedbinary::profile_pes2009::Pes2009Profile;
use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_era_fixedbinary::{ids, login, pes2009, Pes6Profile};
use pes_identity::{AuthMode, LoginGate};
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_storage_sqlite::SqliteIdentity;
use pes_world::ids::{ConnId, UserId};
use pes_world::Command;

const LINKED_KEY: &str = "ABCDE12345ABCDE12345";
const OTHER_KEY: &str = "ZZZZZ99999ZZZZZ99999";

/// A store holding one account, `alice`, with a key linked for each of the
/// key-carrying games, and a gate over it.
fn store(mode: AuthMode) -> (Arc<Mutex<SqliteIdentity>>, LoginGate, UserId) {
    let mut db = SqliteIdentity::in_memory().expect("store");
    let alice = db.register("alice", "website password").expect("register");
    for game in ["pes2008", "pes2009"] {
        db.link_cd_key(alice, game, LINKED_KEY, false)
            .expect("link");
    }
    let db = Arc::new(Mutex::new(db));
    let gate = LoginGate::new(db.clone(), mode);
    (db, gate, alice)
}

fn accounts(db: &Arc<Mutex<SqliteIdentity>>) -> i64 {
    db.lock().unwrap().account_count().unwrap()
}

fn login_body_2009(key: &str) -> Vec<u8> {
    login_body_2009_as("", key)
}

/// A `0x3003` shaped like the retail client's: `"1"` opening the first 32
/// bytes and, at 32..48, the digest over `challenge` and `game_id`.
fn login_body_2009_for(game_id: &str, challenge: &[u8; 16], key: &str) -> Vec<u8> {
    let mut plain = vec![0u8; 144];
    plain[0] = b'1';
    plain[32..48].copy_from_slice(&pes_identity::pes2009_game_login_digest(challenge, game_id));
    plain[82..90].copy_from_slice(b"PC  1.00");
    plain[90..110].copy_from_slice(key.as_bytes());
    pes_proto::crypt::LoginCipher::pes6()
        .unwrap()
        .encrypt(&mut plain)
        .unwrap();
    plain
}

/// The same, against the zero challenge the server used to send.
fn login_body_2009_as(game_id: &str, key: &str) -> Vec<u8> {
    login_body_2009_for(game_id, &[0; 16], key)
}

fn login_body_2008(key: &str) -> Vec<u8> {
    let mut plain = vec![0u8; 96];
    plain[..key.len()].copy_from_slice(key.as_bytes());
    plain[32..48].copy_from_slice(&[7; 16]);
    plain[48..56].copy_from_slice(b"PC  1.00");
    pes_proto::crypt::LoginCipher::pes6()
        .unwrap()
        .encrypt(&mut plain)
        .unwrap();
    plain
}

fn token_body(token: [u8; 16]) -> Vec<u8> {
    let mut body = vec![0u8; 64];
    body[32..48].copy_from_slice(&token);
    body
}

fn attempt(profile: &dyn TitleProfile, body: Vec<u8>) -> (Vec<(u16, Vec<u8>)>, Option<Command>) {
    let packet = Packet::new(ids::LOGIN_AUTH, 1, body);
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(&packet, &mut out));
    let sent = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
    (sent, profile.side_effect(ConnId(1), &packet))
}

fn refused_reply(title: Title) -> Vec<(u16, Vec<u8>)> {
    let body = if matches!(title, Title::Pes2008 | Title::Pes2009) {
        pes2009::wide_status(i32::from_be_bytes(login::LOGIN_REFUSED)).to_vec()
    } else {
        login::LOGIN_REFUSED.to_vec()
    };
    vec![(ids::LOGIN_AUTH_REPLY, body)]
}

fn assert_refused_and_nothing_created(
    title: Title,
    profile: &dyn TitleProfile,
    body: Vec<u8>,
    db: &Arc<Mutex<SqliteIdentity>>,
) {
    let before = accounts(db);
    let (sent, command) = attempt(profile, body);
    assert_eq!(sent, refused_reply(title), "{title}");
    assert!(command.is_none(), "{title}: a refused login authenticated");
    assert_eq!(accounts(db), before, "{title}: an account was created");
}

#[test]
fn pes5_family_and_pes6_family_refuse_an_unlinked_token() {
    for title in [Title::Pes5, Title::We9, Title::We9Le] {
        let (db, gate, _) = store(AuthMode::Registered);
        let profile = Pes5Profile::for_title(title).with_login_gate(gate);
        assert_refused_and_nothing_created(title, &profile, token_body([5; 16]), &db);
    }
    for (title, profile) in [
        (Title::Pes6, Pes6Profile::new()),
        (Title::We2007, Pes6Profile::we2007()),
    ] {
        let (db, gate, _) = store(AuthMode::Registered);
        let profile = profile.with_login_gate(gate);
        assert_refused_and_nothing_created(title, &profile, token_body([5; 16]), &db);
    }
}

#[test]
fn pes2009_refuses_a_key_no_panel_account_linked() {
    let (db, gate, _) = store(AuthMode::Registered);
    let profile = Pes2009Profile::new().with_login_gate(gate);
    assert_refused_and_nothing_created(Title::Pes2009, &profile, login_body_2009(OTHER_KEY), &db);
}

#[test]
fn pes2009_admits_the_linked_key_as_that_account() {
    let (_, gate, alice) = store(AuthMode::Registered);
    let profile = Pes2009Profile::new().with_login_gate(gate);
    let (sent, command) = attempt(&profile, login_body_2009(LINKED_KEY));
    assert_eq!(sent[0].0, ids::LOGIN_AUTH_REPLY);
    assert_ne!(sent, refused_reply(Title::Pes2009));
    match command {
        Some(
            Command::Authenticated { account, .. }
            | Command::AuthenticatedWithRoster { account, .. },
        ) => assert_eq!(account.id, alice),
        other => panic!("expected authentication, got {other:?}"),
    }
}

#[test]
fn pes2008_refuses_a_key_no_panel_account_linked() {
    let (db, gate, _) = store(AuthMode::Registered);
    let profile = Pes2008Profile::new().with_login_gate(gate);
    assert_refused_and_nothing_created(Title::Pes2008, &profile, login_body_2008(OTHER_KEY), &db);
}

#[test]
fn pes2008_admits_the_linked_key_as_that_account() {
    let (_, gate, alice) = store(AuthMode::Registered);
    let profile = Pes2008Profile::new().with_login_gate(gate);
    let (_, command) = attempt(&profile, login_body_2008(LINKED_KEY));
    match command {
        Some(
            Command::Authenticated { account, .. }
            | Command::AuthenticatedWithRoster { account, .. },
        ) => assert_eq!(account.id, alice),
        other => panic!("expected authentication, got {other:?}"),
    }
}

#[test]
fn pes2008_and_pes2009_keys_do_not_stand_in_for_each_other() {
    // The same text linked as a PES 2009 key only must not log in on PES 2008.
    let mut db = SqliteIdentity::in_memory().expect("store");
    let bob = db.register("bob", "website password").expect("register");
    db.link_cd_key(bob, "pes2009", LINKED_KEY, false)
        .expect("link");
    let db = Arc::new(Mutex::new(db));
    let profile =
        Pes2008Profile::new().with_login_gate(LoginGate::new(db.clone(), AuthMode::Registered));
    assert_refused_and_nothing_created(Title::Pes2008, &profile, login_body_2008(LINKED_KEY), &db);
}

fn linked(db: &Arc<Mutex<SqliteIdentity>>, account: UserId) -> Vec<(String, i64)> {
    db.lock().unwrap().linked_users(account).unwrap()
}

#[test]
fn a_login_records_the_user_it_authenticated_as_on_every_title() {
    // PES 2008 and PES 2009, by CD key.
    for (title, profile, body) in [
        (Title::Pes2009, 0u8, login_body_2009(LINKED_KEY)),
        (Title::Pes2008, 1u8, login_body_2008(LINKED_KEY)),
    ] {
        let (db, gate, alice) = store(AuthMode::Registered);
        let (_, command) = if profile == 0 {
            attempt(&Pes2009Profile::new().with_login_gate(gate), body)
        } else {
            attempt(&Pes2008Profile::new().with_login_gate(gate), body)
        };
        assert!(command.is_some(), "{title}");
        assert_eq!(
            linked(&db, alice),
            vec![(title.as_str().to_string(), i64::from(alice.get()))],
            "{title}"
        );
    }
    // PES 5 and PES 6 families, by bearer token.
    for title in [Title::Pes5, Title::We9, Title::Pes6, Title::We2007] {
        let (db, gate, alice) = store(AuthMode::Registered);
        db.lock()
            .unwrap()
            .add_credential(alice, &pes_identity::Credential::BearerToken(vec![5; 16]))
            .unwrap();
        let profile: Box<dyn TitleProfile> = match title {
            Title::Pes6 => Box::new(Pes6Profile::new().with_login_gate(gate)),
            Title::We2007 => Box::new(Pes6Profile::we2007().with_login_gate(gate)),
            t => Box::new(Pes5Profile::for_title(t).with_login_gate(gate)),
        };
        let (_, command) = attempt(profile.as_ref(), token_body([5; 16]));
        assert!(command.is_some(), "{title}");
        assert_eq!(
            linked(&db, alice),
            vec![(title.as_str().to_string(), i64::from(alice.get()))],
            "{title}"
        );
        // Logging in again changes nothing.
        attempt(profile.as_ref(), token_body([5; 16]));
        assert_eq!(linked(&db, alice).len(), 1, "{title}");
    }
}

#[test]
fn a_refused_login_records_no_link() {
    let (db, gate, alice) = store(AuthMode::Registered);
    let profile = Pes2009Profile::new().with_login_gate(gate);
    attempt(&profile, login_body_2009(OTHER_KEY));
    assert!(linked(&db, alice).is_empty());
}

// --- Account by username and password, CD key as an extra check -----------

const ALICE_KEY: &str = "AAAAA11111AAAAA11111";
const BOB_KEY: &str = "BBBBB22222BBBBB22222";
const SOURCE: std::net::IpAddr = std::net::IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 7));

/// Two accounts, each with its own key for both key games and its own game
/// password. Returns the gate, the ids and the two passwords.
/// The identity store, its login gate, and two (account, key) pairs.
type TwoAccounts = (
    Arc<Mutex<SqliteIdentity>>,
    LoginGate,
    (UserId, String),
    (UserId, String),
);

fn two_accounts() -> TwoAccounts {
    let mut db = SqliteIdentity::in_memory().expect("store");
    let alice = db.register("alice", "site one").expect("register");
    let bob = db.register("bob", "site two").expect("register");
    for game in ["pes2008", "pes2009"] {
        db.link_cd_key(alice, game, ALICE_KEY, false).expect("link");
        db.link_cd_key(bob, game, BOB_KEY, false).expect("link");
    }
    let alice_pw = db.ensure_game_password(alice).expect("password");
    let bob_pw = db.ensure_game_password(bob).expect("password");
    let db = Arc::new(Mutex::new(db));
    let gate = LoginGate::new(db.clone(), AuthMode::Registered);
    (db, gate, (alice, alice_pw), (bob, bob_pw))
}

/// What `auth.php` does with the Game ID and password a client posts.
fn web_step(gate: &LoginGate, name: &str, password: &str) -> bool {
    match gate.check_konami_id_md5(name, &pes_identity::md5_hex(password)) {
        pes_identity::Resolution::Ok(account) => {
            gate.note_web_login_as(SOURCE, name, account);
            true
        }
        _ => false,
    }
}

fn authenticated_as(command: Option<Command>) -> Option<UserId> {
    match command {
        Some(
            Command::Authenticated { account, .. }
            | Command::AuthenticatedWithRoster { account, .. },
        ) => Some(account.id),
        _ => None,
    }
}

#[test]
fn pes2009_each_player_logs_in_as_their_own_username_with_their_own_key() {
    let (_, gate, (alice, apw), (bob, bpw)) = two_accounts();
    assert!(web_step(&gate, "alice", &apw));
    assert!(web_step(&gate, "bob", &bpw));
    let profile = Pes2009Profile::new()
        .with_login_gate(gate)
        .with_source(SOURCE);
    let (_, a) = attempt(&profile, login_body_2009(ALICE_KEY));
    assert_eq!(authenticated_as(a), Some(alice));
    let (_, b) = attempt(&profile, login_body_2009(BOB_KEY));
    assert_eq!(authenticated_as(b), Some(bob));
}

#[test]
fn pes2009_a_username_with_another_accounts_key_is_refused() {
    let (db, gate, (_, apw), _) = two_accounts();
    assert!(web_step(&gate, "alice", &apw));
    let profile = Pes2009Profile::new()
        .with_login_gate(gate)
        .with_source(SOURCE);
    assert_refused_and_nothing_created(Title::Pes2009, &profile, login_body_2009(BOB_KEY), &db);
}

#[test]
fn a_pes2008_key_one_account_holds_cannot_be_linked_to_another() {
    let (db, _, _, (bob, _)) = two_accounts();
    let err = db
        .lock()
        .unwrap()
        .link_cd_key(bob, "pes2008", ALICE_KEY, false)
        .unwrap_err();
    assert!(matches!(err, pes_identity::IdentityError::CdKeyTaken));
}

/// The observed case: two accounts, one key, two clients behind one address,
/// both having passed `auth.php`.
fn shared_key_two_checks() -> (Arc<Mutex<SqliteIdentity>>, Pes2009Profile, UserId, UserId) {
    let (db, gate, (alice, apw), (bob, bpw)) = two_accounts();
    db.lock()
        .unwrap()
        .link_cd_key(bob, "pes2009", ALICE_KEY, false)
        .unwrap();
    assert!(web_step(&gate, "alice", &apw));
    assert!(web_step(&gate, "bob", &bpw));
    let profile = Pes2009Profile::new()
        .with_login_gate(gate)
        .with_source(SOURCE);
    (db, profile, alice, bob)
}

#[test]
fn pes2009_a_shared_key_logs_each_game_id_in_as_itself() {
    let (_, profile, alice, bob) = shared_key_two_checks();
    let (_, a) = attempt(&profile, login_body_2009_as("alice", ALICE_KEY));
    assert_eq!(authenticated_as(a), Some(alice));
    let (_, b) = attempt(&profile, login_body_2009_as("bob", ALICE_KEY));
    assert_eq!(authenticated_as(b), Some(bob));
    // The order the checks happened in does not matter.
    let (_, a) = attempt(&profile, login_body_2009_as("alice", ALICE_KEY));
    assert_eq!(authenticated_as(a), Some(alice));
}

#[test]
fn pes2009_a_shared_key_with_a_digest_over_no_recorded_game_id_is_refused_as_ambiguous() {
    let (db, profile, _, _) = shared_key_two_checks();
    assert_refused_and_nothing_created(Title::Pes2009, &profile, login_body_2009(ALICE_KEY), &db);
}

#[test]
fn pes2009_a_game_id_matching_no_check_falls_back_to_the_address_record() {
    let (db, profile, _, _) = shared_key_two_checks();
    assert_refused_and_nothing_created(
        Title::Pes2009,
        &profile,
        login_body_2009_as("somebody", ALICE_KEY),
        &db,
    );
    // One recorded account owning the key is unambiguous.
    let (_, gate, (alice, apw), _) = two_accounts();
    assert!(web_step(&gate, "alice", &apw));
    let profile = Pes2009Profile::new()
        .with_login_gate(gate)
        .with_source(SOURCE);
    let (_, a) = attempt(&profile, login_body_2009_as("somebody", ALICE_KEY));
    assert_eq!(authenticated_as(a), Some(alice));
}

#[test]
fn pes2009_a_game_id_with_a_key_its_account_does_not_own_is_refused() {
    let (db, profile, _, _) = shared_key_two_checks();
    assert_refused_and_nothing_created(
        Title::Pes2009,
        &profile,
        login_body_2009_as("alice", BOB_KEY),
        &db,
    );
}

#[test]
fn pes2009_a_wrong_password_never_reaches_the_game_login() {
    let (_, gate, _, _) = two_accounts();
    assert!(!web_step(&gate, "alice", "not the password"));
    assert!(gate.web_logins(SOURCE).is_empty());
}

#[test]
fn pes2008_has_no_password_step_so_the_key_identifies_its_one_owner() {
    let (_, gate, (alice, _), (bob, _)) = two_accounts();
    let profile = Pes2008Profile::new()
        .with_login_gate(gate)
        .with_source(SOURCE);
    let (_, a) = attempt(&profile, login_body_2008(ALICE_KEY));
    assert_eq!(authenticated_as(a), Some(alice));
    let (_, b) = attempt(&profile, login_body_2008(BOB_KEY));
    assert_eq!(authenticated_as(b), Some(bob));
}

#[test]
fn pes2008_with_a_recorded_username_the_key_must_be_that_accounts() {
    let (db, gate, (_, apw), _) = two_accounts();
    assert!(web_step(&gate, "alice", &apw));
    let profile = Pes2008Profile::new()
        .with_login_gate(gate)
        .with_source(SOURCE);
    assert_refused_and_nothing_created(Title::Pes2008, &profile, login_body_2008(BOB_KEY), &db);
}

#[test]
fn pes2008_a_token_in_the_key_field_picks_the_account_whatever_key_the_copy_has() {
    let (db, gate, (alice, _), (bob, _)) = two_accounts();
    let (ta, tb) = {
        let mut db = db.lock().unwrap();
        (
            db.ensure_pes2008_token(alice, false).unwrap(),
            db.ensure_pes2008_token(bob, false).unwrap(),
        )
    };
    let profile = Pes2008Profile::new()
        .with_login_gate(gate)
        .with_source(SOURCE);
    let (_, a) = attempt(&profile, login_body_2008(&ta));
    assert_eq!(authenticated_as(a), Some(alice));
    let (_, b) = attempt(&profile, login_body_2008(&tb));
    assert_eq!(authenticated_as(b), Some(bob));
    // After a reset the old token is refused and the new one works.
    let fresh = db
        .lock()
        .unwrap()
        .ensure_pes2008_token(alice, true)
        .unwrap();
    assert_ne!(fresh, ta);
    assert_refused_and_nothing_created(Title::Pes2008, &profile, login_body_2008(&ta), &db);
    let (_, a) = attempt(&profile, login_body_2008(&fresh));
    assert_eq!(authenticated_as(a), Some(alice));
    // A copy with no token still logs in by its linked key.
    let (_, k) = attempt(&profile, login_body_2008(ALICE_KEY));
    assert_eq!(authenticated_as(k), Some(alice));
}

/// The packets two retail clients sent on 2026-11-01 (OBSERVED), their
/// digests over a zero challenge and the Game IDs typed for `auth.php`.
#[test]
fn pes2009_the_captured_digests_are_md5_over_one_the_zero_challenge_and_the_game_id() {
    let hex = |d: [u8; 16]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        hex(pes_identity::pes2009_game_login_digest(&[0; 16], "gaalpha")),
        "99382dc348e98fdd2dd0e1437badec03"
    );
    assert_eq!(
        hex(pes_identity::pes2009_game_login_digest(&[0; 16], "gabravo")),
        "f0b8f630c13839f8aeaa5773bb70f833"
    );
}

/// A fresh challenge per connection, taken from the `0x3002` the profile
/// sends, and each of two accounts sharing a key behind one address logs in
/// as itself.
#[test]
fn pes2009_a_random_challenge_still_resolves_each_shared_key_player_as_itself() {
    let (_, profile, alice, bob) = shared_key_two_checks();
    let hello = Packet::new(ids::LOGIN_HELLO, 1, vec![]);
    let mut out = PacketBuf::new();
    assert!(profile.handle_directly(&hello, &mut out));
    let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(i, b)| (i, b.to_vec())).collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, 0x3002);
    let challenge: [u8; 16] = sent[0].1.clone().try_into().unwrap();
    assert_ne!(challenge, [0; 16]);
    let (_, b) = attempt(&profile, login_body_2009_for("bob", &challenge, ALICE_KEY));
    assert_eq!(authenticated_as(b), Some(bob));
    let (_, a) = attempt(
        &profile,
        login_body_2009_for("alice", &challenge, ALICE_KEY),
    );
    assert_eq!(authenticated_as(a), Some(alice));
    // A digest made over some other challenge ties to no check.
    let (_, x) = attempt(&profile, login_body_2009_for("alice", &[9; 16], ALICE_KEY));
    assert_eq!(authenticated_as(x), None);
}
