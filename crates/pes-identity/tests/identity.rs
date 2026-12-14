//! Identity frontends and backends.

use std::time::Duration;

use pes_identity::*;
use pes_world::ids::UserId;
use pes_world::model::{Name, RelayPolicy};

type FlakyState = (bool, Vec<(Credential, Account)>);

fn account(id: u32, name: &str) -> Account {
    Account {
        id: UserId(id),
        display_name: Name::new(name),
        external_id: None,
        status: AccountStatus::Active,
        relay: RelayPolicy::Direct,
    }
}

fn banned(id: u32, name: &str) -> Account {
    Account {
        status: AccountStatus::Banned {
            reason: "cheating".into(),
        },
        ..account(id, name)
    }
}

// --- Frontends ------------------------------------------------------------

#[test]
fn a_bearer_token_is_read_from_the_undecrypted_payload() {
    // The recorded session hex-encodes these ciphertext bytes and looks them up
    // without decrypting, which is exactly why the token is a bearer credential.
    let mut payload = vec![0u8; 64];
    payload[32..48].copy_from_slice(&(0..16u8).collect::<Vec<_>>());

    let cred = bearer_from_pes6_login(&payload).expect("extracts");
    assert_eq!(
        cred,
        bearer_from_hex("000102030405060708090a0b0c0d0e0f").unwrap()
    );
}

#[test]
fn a_payload_too_short_yields_no_credential() {
    assert!(bearer_from_pes6_login(&[0u8; 8]).is_none());
}

#[test]
fn a_credential_never_prints_its_secret() {
    // Debug output reaches logs, and a bearer token in a log is an account
    // takeover waiting to happen.
    let cred = Credential::BearerToken(vec![0xde, 0xad, 0xbe, 0xef]);
    let rendered = format!("{cred:?}");
    assert!(rendered.contains("bearer"));
    assert!(!rendered.contains("dead"), "secret leaked: {rendered}");
    assert!(!rendered.contains("222"), "secret leaked: {rendered}");
}

#[test]
fn credentials_of_different_schemes_never_match() {
    let a = Credential::Serial("ABC".into());
    let b = Credential::BearerToken(b"ABC".to_vec());
    assert!(!a.ct_eq(&b));
}

#[test]
fn credential_comparison_matches_only_identical_values() {
    let a = Credential::BearerToken(vec![1, 2, 3]);
    assert!(a.ct_eq(&Credential::BearerToken(vec![1, 2, 3])));
    assert!(!a.ct_eq(&Credential::BearerToken(vec![1, 2, 4])));
    assert!(
        !a.ct_eq(&Credential::BearerToken(vec![1, 2])),
        "length differs"
    );
}

// --- Backends -------------------------------------------------------------

#[test]
fn a_known_credential_resolves() {
    let mut id = MemoryIdentity::new();
    let cred = Credential::Serial("KEY-1".into());
    id.insert(cred.clone(), account(1, "player"));

    assert_eq!(
        id.resolve(&cred).unwrap(),
        Resolution::Ok(account(1, "player"))
    );
    assert_eq!(
        id.resolve(&Credential::Serial("KEY-2".into())).unwrap(),
        Resolution::Unknown
    );
}

#[test]
fn a_banned_account_resolves_but_is_refused() {
    // The distinction matters: the account exists, so the client can be told why
    // rather than being left to think its credential is wrong.
    let mut id = MemoryIdentity::new();
    let cred = Credential::Serial("KEY".into());
    id.insert(cred.clone(), banned(1, "cheat"));

    match id.resolve(&cred).unwrap() {
        Resolution::Refused(a) => assert!(matches!(a.status, AccountStatus::Banned { .. })),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn a_chain_falls_through_to_the_next_backend() {
    // The forum-plus-local shape: ask the forum, fall back to local accounts.
    let mut forum = MemoryIdentity::new();
    forum.insert(
        Credential::Serial("FORUM".into()),
        account(10, "forum-user"),
    );
    let mut local = MemoryIdentity::new();
    local.insert(
        Credential::Serial("LOCAL".into()),
        account(20, "local-user"),
    );

    let mut chain = ChainIdentity::new(vec![Box::new(forum), Box::new(local)]);
    assert_eq!(
        chain.resolve(&Credential::Serial("LOCAL".into())).unwrap(),
        Resolution::Ok(account(20, "local-user"))
    );
    assert_eq!(
        chain.resolve(&Credential::Serial("FORUM".into())).unwrap(),
        Resolution::Ok(account(10, "forum-user"))
    );
}

#[test]
fn a_ban_in_one_backend_is_not_shopped_around_to_another() {
    // Without this, anyone banned on the forum could keep playing by also holding
    // a local account with the same credential.
    let cred = Credential::Serial("KEY".into());
    let mut forum = MemoryIdentity::new();
    forum.insert(cred.clone(), banned(1, "cheat"));
    let mut local = MemoryIdentity::new();
    local.insert(cred.clone(), account(2, "same-person"));

    let mut chain = ChainIdentity::new(vec![Box::new(forum), Box::new(local)]);
    assert!(matches!(
        chain.resolve(&cred).unwrap(),
        Resolution::Refused(_)
    ));
}

#[test]
fn one_unreachable_backend_does_not_lock_out_the_others() {
    let mut broken = MemoryIdentity::new();
    broken.set_unavailable(Some("connection refused"));
    let mut local = MemoryIdentity::new();
    local.insert(Credential::Serial("KEY".into()), account(1, "player"));

    let mut chain = ChainIdentity::new(vec![Box::new(broken), Box::new(local)]);
    assert_eq!(
        chain.resolve(&Credential::Serial("KEY".into())).unwrap(),
        Resolution::Ok(account(1, "player"))
    );
}

#[test]
fn a_total_outage_is_reported_rather_than_read_as_unknown() {
    // Reporting Unknown would tell a player their credential is wrong when in fact
    // nothing could be checked.
    let mut a = MemoryIdentity::new();
    a.set_unavailable(Some("down"));
    let mut b = MemoryIdentity::new();
    b.set_unavailable(Some("also down"));

    let mut chain = ChainIdentity::new(vec![Box::new(a), Box::new(b)]);
    assert!(chain.resolve(&Credential::Serial("KEY".into())).is_err());
}

/// A backend whose availability can be flipped after it has been wrapped.
#[derive(Clone, Default)]
struct Flaky(std::sync::Arc<std::sync::Mutex<FlakyState>>);

impl Flaky {
    fn with(cred: Credential, acct: Account) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new((
            true,
            vec![(cred, acct)],
        ))))
    }
    fn set_up(&self, up: bool) {
        self.0.lock().unwrap().0 = up;
    }
}

impl IdentityProvider for Flaky {
    fn resolve(&mut self, credential: &Credential) -> Result<Resolution, IdentityError> {
        let g = self.0.lock().unwrap();
        if !g.0 {
            return Err(IdentityError::Unavailable("down".into()));
        }
        for (c, a) in &g.1 {
            if c.ct_eq(credential) {
                return Ok(Resolution::Ok(a.clone()));
            }
        }
        Ok(Resolution::Unknown)
    }
}

#[test]
fn a_cached_success_survives_a_backend_outage() {
    // A brief forum outage must not lock out everyone who was already known good.
    let cred = Credential::Serial("KEY".into());
    let backend = Flaky::with(cred.clone(), account(1, "player"));
    let mut cache = CachingIdentity::new(backend.clone(), Duration::from_secs(300));

    assert!(matches!(cache.resolve(&cred).unwrap(), Resolution::Ok(_)));

    backend.set_up(false);
    assert!(
        matches!(cache.resolve(&cred).unwrap(), Resolution::Ok(_)),
        "a known-good account should still get in during an outage"
    );
}

#[test]
fn an_outage_does_not_invent_an_account_that_was_never_cached() {
    let backend = Flaky::default();
    let mut cache = CachingIdentity::new(backend.clone(), Duration::from_secs(300));
    backend.set_up(false);
    assert!(
        cache
            .resolve(&Credential::Serial("NEVER-SEEN".into()))
            .is_err(),
        "an uncached credential during an outage must surface the outage"
    );
}

#[test]
fn caching_keys_do_not_collide_across_schemes() {
    let mut inner = MemoryIdentity::new();
    inner.insert(Credential::Serial("41".into()), account(1, "serial-user"));
    inner.insert(
        Credential::BearerToken(vec![0x41]),
        account(2, "bearer-user"),
    );
    let mut cache = CachingIdentity::new(inner, Duration::from_secs(300));

    let a = cache.resolve(&Credential::Serial("41".into())).unwrap();
    let b = cache.resolve(&Credential::BearerToken(vec![0x41])).unwrap();
    assert_ne!(a, b, "two schemes shared a cache entry");
}

// --- Steam ----------------------------------------------------------------

struct FixedValidator(Option<String>);

impl TicketValidator for FixedValidator {
    fn validate(&mut self, _ticket: &[u8]) -> Result<Option<String>, IdentityError> {
        Ok(self.0.clone())
    }
}

#[test]
fn an_unvalidated_steam_ticket_is_refused_by_default() {
    // The default must reject. Trusting a ticket Steam has not vouched for lets
    // anyone who captured one log in as its owner.
    let mut inner = MemoryIdentity::new();
    inner.insert(
        Credential::Serial("76561198000000000".into()),
        account(1, "steam-user"),
    );

    let mut provider = SteamValidating::new(inner, RejectAllTickets);
    assert_eq!(
        provider
            .resolve(&Credential::SteamTicket(vec![1, 2, 3]))
            .unwrap(),
        Resolution::Unknown
    );
}

#[test]
fn a_validated_ticket_resolves_through_the_steam_id() {
    let mut inner = MemoryIdentity::new();
    inner.insert(
        Credential::Serial("76561198000000000".into()),
        account(1, "steam-user"),
    );

    let mut provider =
        SteamValidating::new(inner, FixedValidator(Some("76561198000000000".into())));
    assert_eq!(
        provider
            .resolve(&Credential::SteamTicket(vec![1, 2, 3]))
            .unwrap(),
        Resolution::Ok(account(1, "steam-user"))
    );
}

#[test]
fn steam_validation_leaves_other_schemes_alone() {
    let mut inner = MemoryIdentity::new();
    inner.insert(Credential::Serial("KEY".into()), account(1, "player"));
    let mut provider = SteamValidating::new(inner, RejectAllTickets);

    assert!(matches!(
        provider.resolve(&Credential::Serial("KEY".into())).unwrap(),
        Resolution::Ok(_)
    ));
}

/// Relaying is per account, and the default is not to.
///
/// A default of anything else would have every deployment paying bandwidth for
/// every match from the day it upgraded.
#[test]
fn an_account_plays_directly_unless_an_operator_says_otherwise() {
    assert_eq!(account(1, "someone").relay, RelayPolicy::Direct);
    assert_eq!(RelayPolicy::default(), RelayPolicy::Direct);
}

/// The rule the whole feature turns on. One player behind carrier-grade NAT
/// means the pair cannot connect directly, whatever the other end looks like, so
/// the decision is an "or".
#[test]
fn one_relayed_participant_relays_the_whole_match() {
    use RelayPolicy::{Direct, Relayed};
    assert!(!RelayPolicy::match_is_relayed([Direct, Direct]));
    assert!(RelayPolicy::match_is_relayed([Direct, Relayed]));
    assert!(RelayPolicy::match_is_relayed([Relayed, Direct]));
    assert!(RelayPolicy::match_is_relayed([Relayed, Relayed]));
    // A 2v2 with one affected player is still relayed.
    assert!(RelayPolicy::match_is_relayed([
        Direct, Direct, Relayed, Direct
    ]));
    // And an empty match is not, rather than defaulting to on.
    assert!(!RelayPolicy::match_is_relayed([]));
}

#[test]
fn the_policy_round_trips_through_its_stored_spelling() {
    for policy in [RelayPolicy::Direct, RelayPolicy::Relayed] {
        assert_eq!(
            RelayPolicy::parse(policy.as_str()),
            Some(policy),
            "{policy}"
        );
    }
    // An unrecognised value is not a policy. The storage layer reads it as
    // direct, because a column this server does not understand should not
    // silently start costing bandwidth.
    assert_eq!(RelayPolicy::parse("turn"), None);
}
