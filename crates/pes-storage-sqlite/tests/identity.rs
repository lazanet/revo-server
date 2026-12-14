//! Database-backed identity.
//!
//! The multi-credential case is the important one: it is what lets one person be
//! one player across titles that authenticate completely differently.

use pes_identity::{
    bearer_from_hex, Account, AccountStatus, Credential, IdentityProvider, Resolution,
};
use pes_storage_sqlite::SqliteIdentity;
use pes_world::ids::UserId;
use pes_world::model::RelayPolicy;

fn token(hex: &str) -> Credential {
    bearer_from_hex(hex).expect("valid hex")
}

#[test]
fn a_provisioned_credential_resolves_to_its_account() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("tester", None).unwrap();
    db.add_credential(id, &token("000102030405060708090a0b0c0d0e0f"))
        .unwrap();

    match db
        .resolve(&token("000102030405060708090a0b0c0d0e0f"))
        .unwrap()
    {
        Resolution::Ok(a) => {
            assert_eq!(a.id, id);
            assert_eq!(a.display_name.as_str(), "tester");
        }
        other => panic!("expected success, got {other:?}"),
    }
}

#[test]
fn an_unknown_credential_resolves_to_unknown() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    assert_eq!(
        db.resolve(&token("ffffffffffffffffffffffffffffffff"))
            .unwrap(),
        Resolution::Unknown
    );
}

#[test]
fn one_account_can_hold_several_schemes() {
    // The property that makes a polyglot server coherent: the same person logging
    // in from PES6 with a bearer token and from a Steam title with a SteamID is
    // one player, with one set of statistics.
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("crossplay", Some("smf:4242")).unwrap();

    db.add_credential(id, &token("00112233445566778899aabbccddeeff"))
        .unwrap();
    db.add_credential(id, &Credential::Serial("76561198000000000".into()))
        .unwrap();
    db.add_credential(
        id,
        &Credential::KonamiId {
            game_id: "PES2013".into(),
            secret: vec![1, 2, 3],
        },
    )
    .unwrap();

    for cred in [
        token("00112233445566778899aabbccddeeff"),
        Credential::Serial("76561198000000000".into()),
        Credential::KonamiId {
            game_id: "PES2013".into(),
            secret: vec![1, 2, 3],
        },
    ] {
        match db.resolve(&cred).unwrap() {
            Resolution::Ok(a) => assert_eq!(a.id, id, "{} resolved elsewhere", cred.scheme()),
            other => panic!("{} failed: {other:?}", cred.scheme()),
        }
    }

    let schemes = db.credential_schemes(id).unwrap();
    assert_eq!(schemes, vec!["bearer", "konami-id", "serial"]);
}

#[test]
fn a_konami_id_is_scoped_to_its_game() {
    // The same secret under a different game id is a different credential.
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("player", None).unwrap();
    db.add_credential(
        id,
        &Credential::KonamiId {
            game_id: "PES2013".into(),
            secret: vec![9],
        },
    )
    .unwrap();

    assert_eq!(
        db.resolve(&Credential::KonamiId {
            game_id: "PES2012".into(),
            secret: vec![9]
        })
        .unwrap(),
        Resolution::Unknown
    );
}

#[test]
fn a_banned_account_is_refused_with_its_reason() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("cheat", None).unwrap();
    let cred = Credential::Serial("KEY".into());
    db.add_credential(id, &cred).unwrap();
    db.set_ban(id, Some("desync exploit")).unwrap();

    match db.resolve(&cred).unwrap() {
        Resolution::Refused(a) => {
            assert_eq!(
                a.status,
                AccountStatus::Banned {
                    reason: "desync exploit".into()
                }
            )
        }
        other => panic!("expected a refusal, got {other:?}"),
    }

    db.set_ban(id, None).unwrap();
    assert!(
        matches!(db.resolve(&cred).unwrap(), Resolution::Ok(_)),
        "ban should lift"
    );
}

#[test]
fn re_provisioning_a_credential_is_idempotent() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("player", None).unwrap();
    let cred = Credential::Serial("KEY".into());
    for _ in 0..3 {
        db.add_credential(id, &cred).unwrap();
    }
    assert_eq!(db.credential_schemes(id).unwrap().len(), 1);
}

#[test]
fn moving_a_credential_between_accounts_repoints_it() {
    // What a forum does when a member re-registers their game credential.
    let mut db = SqliteIdentity::in_memory().unwrap();
    let old = db.create_account("old", None).unwrap();
    let new = db.create_account("new", None).unwrap();
    let cred = Credential::Serial("KEY".into());

    db.add_credential(old, &cred).unwrap();
    db.add_credential(new, &cred).unwrap();

    match db.resolve(&cred).unwrap() {
        Resolution::Ok(a) => assert_eq!(a.id, new),
        other => panic!("expected the new account, got {other:?}"),
    }
}

#[test]
fn a_raw_steam_ticket_cannot_be_looked_up() {
    // A ticket changes every session, so it is never a stable identifier. This
    // backend must refuse rather than silently fail to match.
    let mut db = SqliteIdentity::in_memory().unwrap();
    assert!(db.resolve(&Credential::SteamTicket(vec![1, 2, 3])).is_err());
}

#[test]
fn an_external_id_is_carried_through() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("forum-user", Some("smf:1234")).unwrap();
    let cred = Credential::Serial("KEY".into());
    db.add_credential(id, &cred).unwrap();

    match db.resolve(&cred).unwrap() {
        Resolution::Ok(Account { external_id, .. }) => {
            assert_eq!(external_id.as_deref(), Some("smf:1234"))
        }
        other => panic!("expected success, got {other:?}"),
    }
}

#[test]
fn identity_survives_reopening_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("identity.db");
    let cred = Credential::Serial("PERSISTED".into());

    let id = {
        let mut db = SqliteIdentity::open(&path).unwrap();
        let id = db.create_account("player", None).unwrap();
        db.add_credential(id, &cred).unwrap();
        id
    };

    let mut db = SqliteIdentity::open(&path).unwrap();
    match db.resolve(&cred).unwrap() {
        Resolution::Ok(a) => assert_eq!(a.id, UserId(id.get())),
        other => panic!("expected success, got {other:?}"),
    }
}

// --- Relay policy: the admin control for peer-to-server-to-peer play ---

fn resolved(db: &mut SqliteIdentity, hex: &str) -> Account {
    match db.resolve(&token(hex)).unwrap() {
        Resolution::Ok(a) => a,
        other => panic!("expected success, got {other:?}"),
    }
}

/// A new account plays directly. Any other default would have every deployment
/// paying bandwidth for every match from the day it upgraded.
#[test]
fn a_new_account_plays_directly() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("someone", None).unwrap();
    db.add_credential(id, &token("0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a"))
        .unwrap();

    assert_eq!(db.relay(id).unwrap(), RelayPolicy::Direct);
    assert_eq!(
        resolved(&mut db, "0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a").relay,
        RelayPolicy::Direct
    );
}

/// Turning it on for one player is the whole admin surface, and it has to reach
/// the account the login path actually sees.
#[test]
fn an_operator_can_turn_relaying_on_for_one_account_and_off_again() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("behind cgnat", None).unwrap();
    db.add_credential(id, &token("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b"))
        .unwrap();

    db.set_relay(id, RelayPolicy::Relayed).unwrap();
    assert_eq!(db.relay(id).unwrap(), RelayPolicy::Relayed);
    assert_eq!(
        resolved(&mut db, "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b").relay,
        RelayPolicy::Relayed
    );

    db.set_relay(id, RelayPolicy::Direct).unwrap();
    assert_eq!(
        resolved(&mut db, "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b").relay,
        RelayPolicy::Direct
    );
}

/// It applies to one account and not to its neighbours.
#[test]
fn turning_it_on_for_one_account_leaves_the_others_alone() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let one = db.create_account("one", None).unwrap();
    let two = db.create_account("two", None).unwrap();
    db.set_relay(one, RelayPolicy::Relayed).unwrap();
    assert_eq!(db.relay(two).unwrap(), RelayPolicy::Direct);
}

/// An operator has to be able to ask what the deployment is paying for.
#[test]
fn the_relayed_accounts_can_be_listed() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let one = db.create_account("one", None).unwrap();
    let _two = db.create_account("two", None).unwrap();
    let three = db.create_account("three", None).unwrap();
    db.set_relay(one, RelayPolicy::Relayed).unwrap();
    db.set_relay(three, RelayPolicy::Relayed).unwrap();

    let listed = db.relayed_accounts().unwrap();
    assert_eq!(
        listed,
        vec![(one, "one".to_string()), (three, "three".to_string())]
    );
}

/// A typo in an account id is an error rather than a silent no-op, because an
/// operator who thinks they enabled relaying and did not would debug the wrong
/// thing.
#[test]
fn setting_the_policy_on_an_account_that_does_not_exist_is_an_error() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    assert!(db.set_relay(UserId(9999), RelayPolicy::Relayed).is_err());
}

/// The upgrade path. A database created before this column existed must gain it
/// rather than failing every query that names it.
#[test]
fn a_database_from_before_the_column_existed_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("identity.db");

    // The schema exactly as it was, with no relay column.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE accounts (
                 id           INTEGER PRIMARY KEY AUTOINCREMENT,
                 display_name TEXT NOT NULL,
                 external_id  TEXT,
                 status       TEXT NOT NULL DEFAULT 'active',
                 ban_reason   TEXT
             );
             CREATE TABLE credentials (
                 scheme  TEXT NOT NULL,
                 value   TEXT NOT NULL,
                 account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                 PRIMARY KEY (scheme, value)
             );
             INSERT INTO accounts (display_name) VALUES ('existing');",
        )
        .unwrap();
    }

    let mut db = SqliteIdentity::open(&path).unwrap();
    let existing = UserId(1);
    assert_eq!(
        db.relay(existing).unwrap(),
        RelayPolicy::Direct,
        "upgraded rows play directly"
    );
    db.set_relay(existing, RelayPolicy::Relayed).unwrap();
    assert_eq!(db.relay(existing).unwrap(), RelayPolicy::Relayed);

    // The same upgrade path for the web panel's columns: an even older
    // database, with neither `relay` nor a username, still opens and the
    // account it held is still there with no username or password.
    assert!(db.account_by_username("existing").unwrap().is_none());
    let found = db.account(existing).unwrap().expect("the pre-existing row");
    assert_eq!(found.display_name.as_str(), "existing");
}

// --- The web panel's own login ---------------------------------------------

#[test]
fn a_registered_account_logs_in_with_its_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    let found = db
        .verify_login("alice", "correct horse")
        .unwrap()
        .expect("logs in");
    assert_eq!(found.id, id);
    // Case-insensitive, matching the unique index.
    assert!(db.verify_login("ALICE", "correct horse").unwrap().is_some());
}

#[test]
fn the_wrong_password_does_not_log_in() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    db.register("alice", "correct horse").unwrap();
    assert!(db.verify_login("alice", "wrong").unwrap().is_none());
}

#[test]
fn a_username_can_only_be_registered_once() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    db.register("alice", "one").unwrap();
    assert!(db.register("alice", "two").is_err());
    // Case-insensitively, since the index is on `LOWER(username)`.
    assert!(db.register("ALICE", "two").is_err());
}

#[test]
fn an_account_a_game_provisioned_has_no_password_to_log_into() {
    // The important boundary: a bearer-token account has a display name and no
    // username, so a web login attempt against that name is a wrong username,
    // not a wrong password.
    let mut db = SqliteIdentity::in_memory().unwrap();
    db.create_account("some-player", None).unwrap();
    assert!(db
        .verify_login("some-player", "anything")
        .unwrap()
        .is_none());
}

#[test]
fn a_player_can_change_their_own_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "old").unwrap();
    db.set_password(id, "new").unwrap();
    assert!(db.verify_login("alice", "old").unwrap().is_none());
    assert!(db.verify_login("alice", "new").unwrap().is_some());
}

#[test]
fn an_admin_flag_is_off_by_default_and_can_be_granted() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "pw").unwrap();
    assert!(!db.is_admin(id).unwrap());
    db.set_admin(id, true).unwrap();
    assert!(db.is_admin(id).unwrap());
    db.set_admin(id, false).unwrap();
    assert!(!db.is_admin(id).unwrap());
}

#[test]
fn a_game_provisioned_account_can_claim_a_username_afterward() {
    // The migration path: an account the game created implicitly gets a web
    // login once its player visits the panel, without losing its id or its
    // game credentials.
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("konami-id-holder", None).unwrap();
    db.add_credential(id, &Credential::Serial("76561198000000000".into()))
        .unwrap();
    db.set_username(id, "alice").unwrap();
    db.set_password(id, "pw").unwrap();

    let found = db.verify_login("alice", "pw").unwrap().expect("logs in");
    assert_eq!(found.id, id);
    assert_eq!(
        db.credential_schemes(id).unwrap(),
        vec!["serial"],
        "the game credential is unaffected"
    );
}

#[test]
fn an_account_has_no_email_until_one_is_set() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "pw").unwrap();
    assert_eq!(db.email_of(id).unwrap(), None);

    db.set_email(id, "alice@example.com").unwrap();
    assert_eq!(
        db.email_of(id).unwrap(),
        Some(("alice@example.com".into(), false)),
        "unverified until proven"
    );

    db.mark_email_verified(id).unwrap();
    assert_eq!(
        db.email_of(id).unwrap(),
        Some(("alice@example.com".into(), true))
    );
}

#[test]
fn setting_a_new_email_unlocks_verification_again() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "pw").unwrap();
    db.set_email(id, "alice@example.com").unwrap();
    db.mark_email_verified(id).unwrap();

    db.set_email(id, "alice@newdomain.example").unwrap();
    assert_eq!(
        db.email_of(id).unwrap(),
        Some(("alice@newdomain.example".into(), false)),
        "a changed address has proven nothing yet"
    );
}

#[test]
fn two_accounts_cannot_share_an_email() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let alice = db.register("alice", "pw").unwrap();
    db.register("bob", "pw").unwrap();
    db.set_email(alice, "shared@example.com").unwrap();
    let bob = db.login_hash("bob").unwrap().unwrap().0.id;
    assert!(db.set_email(bob, "shared@example.com").is_err());
}

#[test]
fn find_by_email_is_case_insensitive_and_none_for_an_unset_address() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "pw").unwrap();
    db.set_email(id, "Alice@Example.com").unwrap();
    assert_eq!(
        db.find_by_email("alice@example.com").unwrap().map(|a| a.id),
        Some(id)
    );
    assert_eq!(db.find_by_email("nobody@example.com").unwrap(), None);
}

#[test]
fn credentials_of_an_account_are_listed_with_their_stored_values() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("player", None).unwrap();
    db.add_credential(id, &Credential::Serial("ABC123".into()))
        .unwrap();
    let creds = db.credentials_of(id).unwrap();
    assert_eq!(creds, vec![("serial".to_string(), "ABC123".to_string())]);

    db.remove_credential("serial", "ABC123").unwrap();
    assert!(db.credentials_of(id).unwrap().is_empty());
}

#[test]
fn accounts_are_listed_for_the_admin_panel_and_can_be_searched() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    db.register("alice", "pw").unwrap();
    db.register("bob", "pw").unwrap();
    db.create_account("implicit-player", None).unwrap();

    assert_eq!(db.account_count().unwrap(), 3);
    let all = db.list_accounts(None, 10, 0).unwrap();
    assert_eq!(all.len(), 3);

    let filtered = db.list_accounts(Some("ali"), 10, 0).unwrap();
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0].username.as_deref(), Some("alice"));
    assert!(!filtered[0].admin);
}

// --- Logging in through `LoginBackend`, open and registered mode -----------

use pes_identity::{AuthMode, LoginBackend};

#[test]
fn open_mode_provisions_an_unrecognised_game_credential() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let cred = Credential::Serial("76561198000000001".into());
    let resolution = db.login(&cred, AuthMode::Open, "newcomer").unwrap();
    assert!(matches!(&resolution, Resolution::Ok(a) if a.display_name.as_str() == "newcomer"));

    // Logging in again with the same credential finds the same account rather
    // than provisioning a second one.
    let again = db.login(&cred, AuthMode::Open, "newcomer").unwrap();
    assert_eq!(resolution, again);
}

#[test]
fn registered_mode_refuses_a_credential_nobody_linked() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let cred = Credential::Serial("76561198000000002".into());
    assert_eq!(
        db.login(&cred, AuthMode::Registered, "nobody").unwrap(),
        Resolution::Unknown
    );
}

#[test]
fn registered_mode_accepts_a_credential_a_player_linked_through_the_panel() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "pw").unwrap();
    let cred = Credential::Serial("76561198000000003".into());
    db.add_credential(id, &cred).unwrap();

    let resolution = db.login(&cred, AuthMode::Registered, "alice").unwrap();
    assert!(matches!(resolution, Resolution::Ok(a) if a.id == id));
}

#[test]
fn a_banned_account_is_refused_in_either_mode() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("naughty", None).unwrap();
    let cred = Credential::Serial("76561198000000004".into());
    db.add_credential(id, &cred).unwrap();
    db.set_ban(id, Some("cheating")).unwrap();

    for mode in [AuthMode::Open, AuthMode::Registered] {
        assert!(
            matches!(
                db.login(&cred, mode, "naughty").unwrap(),
                Resolution::Refused(_)
            ),
            "{mode:?}"
        );
    }
}

// --- PES 2013's Konami ID: the account's own username and game password ----

#[test]
fn open_mode_auto_registers_an_unknown_konami_id_with_the_typed_password_as_its_game_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let resolution = db
        .login_konami_id("newplayer", "hunter2", AuthMode::Open)
        .unwrap();
    let id = match resolution {
        Resolution::Ok(a) => a.id,
        other => panic!("expected success, got {other:?}"),
    };
    assert_eq!(db.game_password(id).unwrap().as_deref(), Some("hunter2"));
    // The website password is left unset: an account provisioned this way
    // reaches the panel only through an admin's own reset. See
    // `docs/setup.md`.
    assert!(db.verify_login("newplayer", "hunter2").unwrap().is_none());
    // Logging in again with the same game password now goes through the
    // stored column rather than the one-time website-password fallback.
    assert!(matches!(
        db.login_konami_id("newplayer", "hunter2", AuthMode::Open).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
}

#[test]
fn registered_mode_refuses_an_unknown_konami_id() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    assert_eq!(
        db.login_konami_id("nobody", "hunter2", AuthMode::Registered)
            .unwrap(),
        Resolution::Unknown
    );
}

/// An account that registered through the website before this scheme
/// existed had no game password; its first PES 2013 login with the website
/// password still succeeds, and captures that password as the game password
/// from then on.
#[test]
fn a_konami_id_matching_a_registered_username_and_password_logs_in_and_becomes_the_game_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    assert_eq!(db.game_password(id).unwrap(), None);
    let resolution = db
        .login_konami_id("alice", "correct horse", AuthMode::Registered)
        .unwrap();
    assert!(matches!(resolution, Resolution::Ok(a) if a.id == id));
    assert_eq!(
        db.game_password(id).unwrap().as_deref(),
        Some("correct horse")
    );
}

/// PES 2011 posts the MD5 of the typed password (observed), so a player who
/// types the game password from the account page logs in.
#[test]
fn a_konami_id_login_posting_the_md5_of_the_game_password_logs_in() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    db.regenerate_game_password(id).unwrap();
    let game_password = db.game_password(id).unwrap().unwrap();
    let posted = pes_identity::md5_hex(&game_password);
    assert!(matches!(
        db.login_konami_id("alice", &posted, AuthMode::Registered)
            .unwrap(),
        Resolution::Ok(_)
    ));
    assert!(matches!(
        db.login_konami_id("alice", &posted.to_ascii_uppercase(), AuthMode::Registered)
            .unwrap(),
        Resolution::Ok(_)
    ));
    assert_eq!(
        db.login_konami_id(
            "alice",
            &pes_identity::md5_hex("wrong"),
            AuthMode::Registered
        )
        .unwrap(),
        Resolution::Unknown,
    );
}

/// Once a game password is set, PES 2013 login checks it directly and no
/// longer falls back to the website password at all.
#[test]
fn a_set_game_password_stops_the_website_password_fallback() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    db.regenerate_game_password(id).unwrap();
    assert_eq!(
        db.login_konami_id("alice", "correct horse", AuthMode::Registered)
            .unwrap(),
        Resolution::Unknown,
        "the website password no longer works here",
    );
}

#[test]
fn a_konami_id_with_the_wrong_password_is_refused_in_either_mode() {
    // Refused outright rather than falling through to provisioning, which
    // would otherwise create a second, unrelated account under a name that
    // just failed to log in.
    let mut db = SqliteIdentity::in_memory().unwrap();
    db.register("alice", "correct horse").unwrap();
    for mode in [AuthMode::Open, AuthMode::Registered] {
        assert_eq!(
            db.login_konami_id("alice", "wrong", mode).unwrap(),
            Resolution::Unknown,
            "{mode:?}"
        );
    }
}

#[test]
fn a_banned_konami_id_account_is_refused_in_either_mode() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("cheater", "correct horse").unwrap();
    db.set_ban(id, Some("desync exploit")).unwrap();
    for mode in [AuthMode::Open, AuthMode::Registered] {
        assert!(
            matches!(
                db.login_konami_id("cheater", "correct horse", mode)
                    .unwrap(),
                Resolution::Refused(_)
            ),
            "{mode:?}",
        );
    }
}

#[test]
fn an_existing_konami_id_credential_row_keeps_working() {
    // The backward-compatible path: an account credentialed the old way
    // (a `konami-id` scheme row, not a username/password) still resolves.
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("legacy-player", None).unwrap();
    db.add_credential(
        id,
        &Credential::KonamiId {
            game_id: "legacy-player".into(),
            secret: b"oldpass".to_vec(),
        },
    )
    .unwrap();

    let resolution = db
        .login_konami_id("legacy-player", "oldpass", AuthMode::Registered)
        .unwrap();
    assert!(matches!(resolution, Resolution::Ok(a) if a.id == id));
}

// --- PES6/WE2007's CD key digest --------------------------------------------

#[test]
fn linking_a_pes6_cd_key_stores_the_digest_derived_from_the_game_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    db.link_pes6(id, "ABCDE12345ABCDE12345")
        .unwrap()
        .expect("fits");

    let game_password = db.game_password(id).unwrap().expect("generated by linking");
    let digest = pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &game_password).unwrap();
    let credential = Credential::BearerToken(digest.to_vec());
    assert!(matches!(db.resolve(&credential).unwrap(), Resolution::Ok(a) if a.id == id));
    assert_eq!(
        db.pes6_cdkey(id).unwrap().as_deref(),
        Some("ABCDE12345ABCDE12345")
    );
}

#[test]
fn relinking_pes6_keeps_the_same_digest_when_the_game_password_has_not_changed() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "first").unwrap();
    db.link_pes6(id, "ABCDE12345ABCDE12345").unwrap().unwrap();
    let game_password = db.game_password(id).unwrap().unwrap();
    let digest = pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &game_password).unwrap();

    db.link_pes6(id, "ABCDE12345ABCDE12345").unwrap().unwrap();

    assert!(matches!(
        db.resolve(&Credential::BearerToken(digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
}

#[test]
fn regenerating_the_game_password_recomputes_the_linked_pes6_digest() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "old password").unwrap();
    db.link_pes6(id, "ABCDE12345ABCDE12345").unwrap().unwrap();
    let old_password = db.game_password(id).unwrap().unwrap();
    let old_digest =
        pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &old_password).unwrap();

    let new_password = db.regenerate_game_password(id).unwrap();
    assert_ne!(old_password, new_password);
    let new_digest =
        pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &new_password).unwrap();

    assert_eq!(
        db.resolve(&Credential::BearerToken(old_digest.to_vec()))
            .unwrap(),
        Resolution::Unknown
    );
    assert!(matches!(
        db.resolve(&Credential::BearerToken(new_digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
}

#[test]
fn regenerating_with_no_cd_key_linked_only_changes_the_game_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "old").unwrap();
    db.regenerate_game_password(id).unwrap();
    assert_eq!(db.pes6_cdkey(id).unwrap(), None);
}

#[test]
fn changing_the_website_password_does_not_touch_the_game_password_or_the_pes6_digest() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "old website password").unwrap();
    db.link_pes6(id, "ABCDE12345ABCDE12345").unwrap().unwrap();
    let game_password = db.game_password(id).unwrap().unwrap();

    db.set_password(id, "new website password").unwrap();

    assert_eq!(
        db.game_password(id).unwrap().as_deref(),
        Some(game_password.as_str())
    );
    let digest = pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &game_password).unwrap();
    assert!(matches!(
        db.resolve(&Credential::BearerToken(digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
}

// --- PES5's CD key digest ---------------------------------------------------
//
// Shares its storage shape and digest formula with PES6/WE2007 above
// (`link_pes5` reuses `pes_identity::pes6_login_digest`, chosen rather than
// observed - see `SqliteIdentity::link_pes5`'s doc comment). The one thing
// worth its own coverage is that the two titles' credentials, stored under
// the same "bearer" scheme, do not collide.

#[test]
fn linking_a_pes5_cd_key_stores_the_digest_derived_from_the_game_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    db.link_pes5(id, "ABCDE12345ABCDE12345")
        .unwrap()
        .expect("fits");

    let game_password = db.game_password(id).unwrap().expect("generated by linking");
    let digest = pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &game_password).unwrap();
    let credential = Credential::BearerToken(digest.to_vec());
    assert!(matches!(db.resolve(&credential).unwrap(), Resolution::Ok(a) if a.id == id));
    assert_eq!(
        db.pes5_cdkey(id).unwrap().as_deref(),
        Some("ABCDE12345ABCDE12345")
    );
}

#[test]
fn regenerating_the_game_password_recomputes_the_linked_pes5_digest() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "old password").unwrap();
    db.link_pes5(id, "ABCDE12345ABCDE12345").unwrap().unwrap();
    let old_password = db.game_password(id).unwrap().unwrap();
    let old_digest =
        pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &old_password).unwrap();

    let new_password = db.regenerate_game_password(id).unwrap();
    let new_digest =
        pes_identity::pes6_login_digest("ABCDE12345ABCDE12345", &new_password).unwrap();

    assert_eq!(
        db.resolve(&Credential::BearerToken(old_digest.to_vec()))
            .unwrap(),
        Resolution::Unknown
    );
    assert!(matches!(
        db.resolve(&Credential::BearerToken(new_digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
}

/// Both titles share the "bearer" credential scheme on one account; linking
/// or relinking one must not erase the other's row, and regenerating the
/// game password must recompute both. This is the case
/// `SqliteIdentity::replace_credential` exists to get right.
#[test]
fn linking_both_pes5_and_pes6_keeps_both_digests_working() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    db.link_pes6(id, "PES6KEY00000PES6KEY0").unwrap().unwrap();
    db.link_pes5(id, "PES5KEY00000PES5KEY0").unwrap().unwrap();

    let game_password = db.game_password(id).unwrap().unwrap();
    let pes6_digest =
        pes_identity::pes6_login_digest("PES6KEY00000PES6KEY0", &game_password).unwrap();
    let pes5_digest =
        pes_identity::pes6_login_digest("PES5KEY00000PES5KEY0", &game_password).unwrap();
    assert!(matches!(
        db.resolve(&Credential::BearerToken(pes6_digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
    assert!(matches!(
        db.resolve(&Credential::BearerToken(pes5_digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));

    let new_password = db.regenerate_game_password(id).unwrap();
    let new_pes6_digest =
        pes_identity::pes6_login_digest("PES6KEY00000PES6KEY0", &new_password).unwrap();
    let new_pes5_digest =
        pes_identity::pes6_login_digest("PES5KEY00000PES5KEY0", &new_password).unwrap();
    assert_eq!(
        db.resolve(&Credential::BearerToken(pes6_digest.to_vec()))
            .unwrap(),
        Resolution::Unknown
    );
    assert_eq!(
        db.resolve(&Credential::BearerToken(pes5_digest.to_vec()))
            .unwrap(),
        Resolution::Unknown
    );
    assert!(matches!(
        db.resolve(&Credential::BearerToken(new_pes6_digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
    assert!(matches!(
        db.resolve(&Credential::BearerToken(new_pes5_digest.to_vec())).unwrap(),
        Resolution::Ok(a) if a.id == id
    ));
}

#[test]
fn ensure_game_password_generates_once_and_is_stable_after() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "pw").unwrap();
    assert_eq!(db.game_password(id).unwrap(), None);
    let first = db.ensure_game_password(id).unwrap();
    let second = db.ensure_game_password(id).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        db.game_password(id).unwrap().as_deref(),
        Some(first.as_str())
    );
}

// --- Exclusive credential linking: a player cannot steal another's ---------

use pes_storage_sqlite::LinkOutcome;

#[test]
fn linking_a_credential_nobody_holds_succeeds() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("player", None).unwrap();
    let outcome = db
        .link_credential_exclusive(id, &Credential::Serial("76561198000000005".into()))
        .unwrap();
    assert_eq!(outcome, LinkOutcome::Linked);
}

#[test]
fn linking_a_credential_another_account_already_holds_is_refused() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let owner = db.create_account("owner", None).unwrap();
    let cred = Credential::Serial("76561198000000006".into());
    db.add_credential(owner, &cred).unwrap();

    let claimant = db.create_account("claimant", None).unwrap();
    let outcome = db.link_credential_exclusive(claimant, &cred).unwrap();
    assert_eq!(outcome, LinkOutcome::AlreadyLinkedTo(owner));
    // Ownership did not move.
    assert!(matches!(db.resolve(&cred).unwrap(), Resolution::Ok(a) if a.id == owner));
}

#[test]
fn linking_a_credential_the_same_account_already_holds_is_a_no_op_success() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.create_account("player", None).unwrap();
    let cred = Credential::Serial("76561198000000007".into());
    db.add_credential(id, &cred).unwrap();
    assert_eq!(
        db.link_credential_exclusive(id, &cred).unwrap(),
        LinkOutcome::Linked
    );
}

// --- PES 2009's Konami ID: the username and the hex MD5 of the game password ---

#[test]
fn pes2009_logs_in_with_the_md5_of_the_game_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let id = db.register("alice", "correct horse").unwrap();
    let game = db.regenerate_game_password(id).unwrap();
    let digest = pes_identity::md5_hex(&game);
    for mode in [AuthMode::Open, AuthMode::Registered] {
        assert!(
            matches!(db.login_konami_id_md5("alice", &digest, mode).unwrap(), Resolution::Ok(a) if a.id == id)
        );
        assert!(matches!(
            db.login_konami_id_md5("alice", &digest.to_ascii_uppercase(), mode)
                .unwrap(),
            Resolution::Ok(_)
        ));
        // Neither the website password's digest nor a wrong one gets in, and
        // a wrong one never provisions a second account.
        assert_eq!(
            db.login_konami_id_md5("alice", &pes_identity::md5_hex("correct horse"), mode)
                .unwrap(),
            Resolution::Unknown
        );
    }
}

#[test]
fn pes2009_open_mode_registers_an_unknown_game_id_and_the_same_digest_logs_in_again() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let digest = pes_identity::md5_hex("secret09");
    let id = match db
        .login_konami_id_md5("newplayer", &digest, AuthMode::Open)
        .unwrap()
    {
        Resolution::Ok(a) => a.id,
        other => panic!("expected success, got {other:?}"),
    };
    assert!(
        matches!(db.login_konami_id_md5("newplayer", &digest, AuthMode::Registered).unwrap(), Resolution::Ok(a) if a.id == id)
    );
    assert_eq!(
        db.login_konami_id_md5("newplayer", &pes_identity::md5_hex("other"), AuthMode::Open)
            .unwrap(),
        Resolution::Unknown
    );
    assert_eq!(
        db.login_konami_id_md5("nobody", &digest, AuthMode::Registered)
            .unwrap(),
        Resolution::Unknown
    );
}

#[test]
fn the_signup_digest_reads_waiting_accounts_and_verified_admin_addresses() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let admin = db.register("boss", "pw").unwrap();
    db.set_admin(admin, true).unwrap();
    let other_admin = db.register("deputy", "pw").unwrap();
    db.set_admin(other_admin, true).unwrap();
    db.set_email(admin, "boss@example.com").unwrap();
    db.mark_email_verified(admin).unwrap();
    db.set_email(other_admin, "deputy@example.com").unwrap();
    let newcomer = db.register("newcomer", "pw").unwrap();
    db.set_pending(newcomer, true).unwrap();
    assert_eq!(
        db.pending_accounts().unwrap(),
        vec![(newcomer, "newcomer".to_string())]
    );
    // An unverified address is not mailed.
    assert_eq!(
        db.admin_emails().unwrap(),
        vec!["boss@example.com".to_string()]
    );
}

#[test]
fn a_user_link_is_idempotent_and_the_first_account_keeps_the_id() {
    use pes_identity::UserLink;
    let mut db = SqliteIdentity::in_memory().unwrap();
    let a = db.create_account("first", None).unwrap();
    let b = db.create_account("second", None).unwrap();
    assert_eq!(
        db.record_user_link("konami", 4242, a).unwrap(),
        UserLink::Recorded
    );
    assert_eq!(
        db.record_user_link("konami", 4242, a).unwrap(),
        UserLink::Already
    );
    assert_eq!(
        db.record_user_link("konami", 4242, b).unwrap(),
        UserLink::Conflict { owner: a }
    );
    // Another scheme does not open a way round the owner.
    assert_eq!(
        db.record_user_link("pes2014", 4242, b).unwrap(),
        UserLink::Conflict { owner: a }
    );
    assert_eq!(
        db.linked_users(a).unwrap(),
        vec![("konami".to_string(), 4242)]
    );
    assert!(db.linked_users(b).unwrap().is_empty());
    assert!(db.user_linked_elsewhere(4242, b).unwrap());
    assert!(!db.user_linked_elsewhere(4242, a).unwrap());
}

#[test]
fn a_non_steam_identity_is_issued_once_and_resolves_to_its_account() {
    use pes_identity::{nonsteam, AuthMode, LoginBackend};
    let mut db = SqliteIdentity::in_memory().unwrap();
    let a = db.create_account("a", None).unwrap();
    let b = db.create_account("b", None).unwrap();
    let (id, secret) = db.issue_nonsteam_identity(a, false).unwrap();
    assert!(nonsteam::is_nonsteam_decimal(&id));
    assert_eq!(secret.len(), 64);
    // Asking again returns the same pair; the other account gets its own.
    assert_eq!(
        db.issue_nonsteam_identity(a, false).unwrap(),
        (id.clone(), secret.clone())
    );
    let (other_id, other_secret) = db.issue_nonsteam_identity(b, false).unwrap();
    assert_ne!(other_id, id);
    assert_ne!(other_secret, secret);

    assert_eq!(db.nonsteam_secret(&id).unwrap(), Some(secret.clone()));
    assert_eq!(db.nonsteam_secret("1").unwrap(), None);
    match db.resolve(&Credential::NonSteam(id.clone())).unwrap() {
        Resolution::Ok(account) => assert_eq!(account.id, a),
        other => panic!("{other:?}"),
    }
    // It is not a Steam link: the panel's Steam card must not see it.
    assert!(db
        .credentials_of(a)
        .unwrap()
        .iter()
        .all(|(scheme, _)| scheme != "serial"));

    // Rotating replaces the secret and keeps the id.
    let (same_id, fresh) = db.issue_nonsteam_identity(a, true).unwrap();
    assert_eq!(same_id, id);
    assert_ne!(fresh, secret);
    assert_eq!(db.nonsteam_secret(&id).unwrap(), Some(fresh));

    // An unissued id creates no account, in open mode too.
    let unissued = ((nonsteam::PREFIX << 32) | 0xC555_5555).to_string();
    assert_eq!(
        db.login(&Credential::NonSteam(unissued.clone()), AuthMode::Open, "x")
            .unwrap(),
        Resolution::Unknown
    );
    assert_eq!(
        db.resolve(&Credential::NonSteam(unissued)).unwrap(),
        Resolution::Unknown
    );
}

#[test]
fn revoking_a_non_steam_identity_ends_it() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let a = db.create_account("a", None).unwrap();
    let (id, _) = db.issue_nonsteam_identity(a, false).unwrap();
    db.revoke_nonsteam_identity(a).unwrap();
    assert_eq!(db.nonsteam_identity(a).unwrap(), None);
    assert_eq!(
        db.resolve(&Credential::NonSteam(id)).unwrap(),
        Resolution::Unknown
    );
    // Issuing again gives a working identity.
    let (again, _) = db.issue_nonsteam_identity(a, false).unwrap();
    assert!(matches!(
        db.resolve(&Credential::NonSteam(again)).unwrap(),
        Resolution::Ok(_)
    ));
}

#[test]
fn a_banned_accounts_non_steam_id_is_refused() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let a = db.create_account("a", None).unwrap();
    let (id, _) = db.issue_nonsteam_identity(a, false).unwrap();
    db.set_ban(a, Some("cheating")).unwrap();
    assert!(matches!(
        db.resolve(&Credential::NonSteam(id)).unwrap(),
        Resolution::Refused(_)
    ));
}

// --- One CD key, one account --------------------------------------------------

#[test]
fn a_second_account_cannot_link_a_pes2008_key_another_account_holds() {
    use pes_identity::IdentityError;
    let mut db = SqliteIdentity::in_memory().unwrap();
    let a = db.register("alice", "pw one").unwrap();
    let b = db.register("bob", "pw two").unwrap();
    db.link_cd_key(a, "pes2008", "ABCD-EFGH-IJKL-MNOP-QRST", false)
        .unwrap();
    for spelling in [
        "ABCD-EFGH-IJKL-MNOP-QRST",
        "abcdefghijklmnopqrst",
        " abcd efgh-ijkl mnop qrst ",
    ] {
        let err = db.link_cd_key(b, "pes2008", spelling, false).unwrap_err();
        assert!(matches!(err, IdentityError::CdKeyTaken), "{spelling}");
    }
    // The same key for another game is a different key.
    db.link_cd_key(b, "pes2009", "ABCD-EFGH-IJKL-MNOP-QRST", false)
        .unwrap();
    // The original still resolves, and relinking its own key is allowed.
    let credential = pes_identity::pes2008_key_credential("ABCDEFGHIJKLMNOPQRST").unwrap();
    assert!(matches!(db.resolve(&credential).unwrap(), Resolution::Ok(x) if x.id == a));
    db.link_cd_key(a, "pes2008", "abcdefghijklmnopqrst", false)
        .unwrap();
}

#[test]
fn several_accounts_can_share_a_key_for_titles_decided_by_username_and_password() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let a = db.register("alice", "pw one").unwrap();
    let b = db.register("bob", "pw two").unwrap();
    for game in ["pes2009", "pes6", "pes5", "pes2013"] {
        db.link_cd_key(a, game, "ABCD-EFGH-IJKL-MNOP-QRST", true)
            .unwrap();
        db.link_cd_key(b, game, "abcdefghijklmnopqrst", true)
            .unwrap();
        assert_eq!(
            db.cd_key_holders(game, "ABCDEFGHIJKLMNOPQRST")
                .unwrap()
                .len(),
            2,
            "{game}"
        );
    }
    // The key-only credential stays with the first holder; each account still
    // has its own key row, which is what the username-decided login checks.
    let credential = pes_identity::pes2009_key_credential("ABCDEFGHIJKLMNOPQRST").unwrap();
    assert!(matches!(db.resolve(&credential).unwrap(), Resolution::Ok(x) if x.id == a));
    // PES 6 logins are digests of key and each account's own password.
    let da = pes_identity::pes6_login_digest(
        "ABCD-EFGH-IJKL-MNOP-QRST",
        &db.game_password(a).unwrap().unwrap(),
    )
    .unwrap();
    let db_ = pes_identity::pes6_login_digest(
        "abcdefghijklmnopqrst",
        &db.game_password(b).unwrap().unwrap(),
    )
    .unwrap();
    assert!(
        matches!(db.resolve(&Credential::BearerToken(da.to_vec())).unwrap(), Resolution::Ok(x) if x.id == a)
    );
    assert!(
        matches!(db.resolve(&Credential::BearerToken(db_.to_vec())).unwrap(), Resolution::Ok(x) if x.id == b)
    );
    assert_eq!(db.shared_cd_keys().unwrap().len(), 4);
}

#[test]
fn unlinking_a_key_frees_it_for_another_account() {
    let mut db = SqliteIdentity::in_memory().unwrap();
    let a = db.register("alice", "pw one").unwrap();
    let b = db.register("bob", "pw two").unwrap();
    db.link_cd_key(a, "pes2008", "ABCDEFGHIJKLMNOPQRST", false)
        .unwrap();
    assert!(db.unlink_cd_key(a, "pes2008").unwrap());
    let credential = pes_identity::pes2008_key_credential("ABCDEFGHIJKLMNOPQRST").unwrap();
    assert!(!matches!(
        db.resolve(&credential).unwrap(),
        Resolution::Ok(_)
    ));
    db.link_cd_key(b, "pes2008", "ABCDEFGHIJKLMNOPQRST", false)
        .unwrap();
    assert!(matches!(db.resolve(&credential).unwrap(), Resolution::Ok(x) if x.id == b));
}

#[test]
fn a_key_already_shared_resolves_to_its_first_holder() {
    let dir = std::env::temp_dir().join(format!("pes-shared-key-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("id.db");
    let (a, b);
    {
        let mut db = SqliteIdentity::open(&path).unwrap();
        a = db.register("alice", "pw one").unwrap();
        b = db.register("bob", "pw two").unwrap();
        db.link_cd_key(a, "pes2009", "ABCDEFGHIJKLMNOPQRST", false)
            .unwrap();
    }
    {
        // A key linked before the rule existed: a raw second row.
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute(
            "INSERT INTO cd_keys (account, game, cd_key, login_digest) VALUES (?1, 'pes2009', 'ABCD-EFGH-IJKL-MNOP-QRST', 0)",
            [b.get()],
        )
        .unwrap();
        conn.execute(
            "UPDATE credentials SET account = ?1 WHERE scheme = 'serial'",
            [b.get()],
        )
        .unwrap();
    }
    let mut db = SqliteIdentity::open(&path).unwrap();
    let credential = pes_identity::pes2009_key_credential("ABCDEFGHIJKLMNOPQRST").unwrap();
    assert!(matches!(db.resolve(&credential).unwrap(), Resolution::Ok(x) if x.id == a));
    assert_eq!(db.shared_cd_keys().unwrap().len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}
