//! PES5, WE9 and WE9 LE log in through the same gate as PES6.
//!
//! The account panel stores, for each linked CD key, the digest the client is
//! inferred to send in `0x3003` (`pes_identity::pes6_login_digest`, **chosen**
//! for these three titles: no client of theirs has confirmed it). These tests
//! link a key the way the panel does, against the real SQLite store, and log in
//! with the digest in the packet and without it.

use std::sync::{Arc, Mutex};

use pes_era_fixedbinary::profile_pes5::Pes5Profile;
use pes_era_fixedbinary::{ids, login};
use pes_identity::{AuthMode, LoginGate};
use pes_proto::{Packet, Title};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_storage_sqlite::SqliteIdentity;
use pes_world::ids::{ConnId, UserId};
use pes_world::Command;

const CD_KEY: &str = "ABCDE12345ABCDE12345";

/// A store holding one account, `alice`, with `game`'s CD key linked. Returns
/// the gate and the digest the panel stored.
fn linked(game: &str, mode: AuthMode) -> (LoginGate, [u8; 16], UserId) {
    let mut store = SqliteIdentity::in_memory().expect("store");
    let account = store
        .register("alice", "website password")
        .expect("register");
    assert!(
        store
            .link_cd_key(account, game, CD_KEY, true)
            .expect("link"),
        "digest stored"
    );
    let password = store
        .game_password(account)
        .expect("read")
        .expect("generated on link");
    let digest = pes_identity::pes6_login_digest(CD_KEY, &password).expect("digest");
    (
        LoginGate::new(Arc::new(Mutex::new(store)), mode),
        digest,
        account,
    )
}

/// `0x3003` with `token` at bytes 32..48, the rest zeros.
fn login_packet(token: &[u8; 16]) -> Packet {
    let mut body = vec![0u8; 64];
    body[32..48].copy_from_slice(token);
    Packet::new(ids::LOGIN_AUTH, 1, body)
}

/// What one `0x3003` puts on the wire, and what it tells the World.
fn log_in(profile: &Pes5Profile, packet: &Packet) -> (Vec<(u16, Vec<u8>)>, Option<Command>) {
    let mut out = PacketBuf::new();
    assert!(
        profile.handle_directly(packet, &mut out),
        "0x3003 is answered directly"
    );
    let sent = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
    (sent, profile.side_effect(ConnId(1), packet))
}

#[test]
fn a_matching_digest_logs_in_to_the_linked_account_on_every_pes5_title() {
    for (game, title) in [
        ("pes5", Title::Pes5),
        ("we9", Title::We9),
        ("we9le", Title::We9Le),
    ] {
        let (gate, digest, account) = linked(game, AuthMode::Registered);
        let profile = Pes5Profile::for_title(title).with_login_gate(gate);
        let (sent, command) = log_in(&profile, &login_packet(&digest));
        assert_eq!(
            sent,
            vec![(ids::LOGIN_AUTH_REPLY, login::OK.to_vec())],
            "{game}"
        );
        match command {
            Some(
                Command::Authenticated { account: a, .. }
                | Command::AuthenticatedWithRoster { account: a, .. },
            ) => assert_eq!(a.id, account, "{game}"),
            other => panic!("{game}: expected authentication, got {other:?}"),
        }
    }
}

#[test]
fn a_digest_the_panel_did_not_store_is_refused_in_registered_mode() {
    let (gate, mut digest, _) = linked("pes5", AuthMode::Registered);
    // A wrong game password, a wrong key or a wrong username all change the
    // digest; one flipped bit stands for all three.
    digest[0] ^= 1;
    let profile = Pes5Profile::new().with_login_gate(gate);
    let (sent, command) = log_in(&profile, &login_packet(&digest));
    assert_eq!(
        sent,
        vec![(ids::LOGIN_AUTH_REPLY, login::LOGIN_REFUSED.to_vec())]
    );
    assert!(command.is_none(), "a refused login authenticates nobody");
}

#[test]
fn another_titles_key_logs_in_to_the_same_account() {
    // The digest is keyed by the CD key, not the title, so a PES6 key linked on
    // the panel is accepted on a PES5 port. One account across the games is
    // the design; the key the client sends is what it is checked against.
    let (gate, digest, account) = linked("pes6", AuthMode::Registered);
    let profile = Pes5Profile::new().with_login_gate(gate);
    let (_, command) = log_in(&profile, &login_packet(&digest));
    assert!(
        matches!(command, Some(Command::Authenticated { account: a, .. } | Command::AuthenticatedWithRoster { account: a, .. }) if a.id == account)
    );
}

#[test]
fn open_mode_still_admits_an_unlinked_digest() {
    let (gate, mut digest, account) = linked("pes5", AuthMode::Open);
    digest[15] ^= 0xff;
    let profile = Pes5Profile::new().with_login_gate(gate);
    let (sent, command) = log_in(&profile, &login_packet(&digest));
    assert_eq!(sent, vec![(ids::LOGIN_AUTH_REPLY, login::OK.to_vec())]);
    match command {
        Some(
            Command::Authenticated { account: a, .. }
            | Command::AuthenticatedWithRoster { account: a, .. },
        ) => {
            assert_ne!(a.id, account, "a new account, not alice's")
        }
        other => panic!("expected authentication, got {other:?}"),
    }
}

#[test]
fn a_body_too_short_to_carry_a_credential_is_refused() {
    let profile = Pes5Profile::new();
    let packet = Packet::new(ids::LOGIN_AUTH, 1, vec![0u8; 40]);
    let (sent, command) = log_in(&profile, &packet);
    assert_eq!(
        sent,
        vec![(ids::LOGIN_AUTH_REPLY, login::LOGIN_REFUSED.to_vec())]
    );
    assert!(command.is_none());
}

#[test]
fn the_refusal_is_the_word_for_an_unknown_user() {
    assert_eq!(login::LOGIN_REFUSED, [0xff, 0xff, 0xff, 0x10]);
}
