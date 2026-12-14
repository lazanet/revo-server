//! PES 2017 and PES 2021's `CMD_LOGIN`, through the composed profile.
//!
//! The account handler answers the login and the World link tells the World
//! about it, as two separate handlers in one chain. What these check is that
//! the two agree: a login answered with a refusal must not authenticate the
//! connection anyway.

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::service::ContextHandler;
use pes_identity::provider::IdentityProvider;
use pes_proto::{KvMessage, Title};
use pes_world::command::Command;
use pes_world::ids::ConnId;

const STEAM_ID: u64 = 76561198101724527;

/// Every title whose login names a Steam id.
const STEAM_TITLES: [Title; 7] = [
    Title::Pes2015,
    Title::Pes2016,
    Title::Pes2017,
    Title::Pes2018,
    Title::Pes2019,
    Title::Pes2020,
    Title::Pes2021,
];

struct Backend(pes_identity::provider::MemoryIdentity);

impl pes_identity::LoginBackend for Backend {
    fn login(
        &mut self,
        credential: &pes_identity::Credential,
        mode: pes_identity::AuthMode,
        default_name: &str,
    ) -> Result<pes_identity::Resolution, pes_identity::IdentityError> {
        match self.0.resolve(credential)? {
            pes_identity::Resolution::Unknown if mode == pes_identity::AuthMode::Open => {
                let account = account(default_name);
                self.0.insert(credential.clone(), account.clone());
                Ok(pes_identity::Resolution::Ok(account))
            }
            other => Ok(other),
        }
    }
}

fn account(name: &str) -> pes_identity::provider::Account {
    pes_identity::provider::Account {
        id: pes_world::ids::UserId(7),
        display_name: pes_world::model::Name::new(name),
        external_id: None,
        status: pes_identity::AccountStatus::Active,
        relay: pes_world::model::RelayPolicy::Direct,
    }
}

/// A gate whose account table has `linked` linked to an account.
fn gate(mode: pes_identity::AuthMode, linked: &[u64]) -> pes_identity::LoginGate {
    let mut memory = pes_identity::provider::MemoryIdentity::new();
    for id in linked {
        memory.insert(
            pes_identity::Credential::Serial(id.to_string()),
            account("linked"),
        );
    }
    pes_identity::LoginGate::new(
        std::sync::Arc::new(std::sync::Mutex::new(Backend(memory))),
        mode,
    )
}

fn login(steam_id: u64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", "CMD_LOGIN")
        .set_num("rqid", 22)
        .set_text("svrtype", "MENU");
    m.set_text("username", &format!("{steam_id:x}"));
    m
}

/// The reply, and what the World is told, for one `CMD_LOGIN` on a fresh
/// connection built from `config`.
fn attempt(
    title: Title,
    config: &Pes2021Config,
    request: &KvMessage,
) -> (Option<String>, Option<Command>) {
    let p = profile(title, config);
    let reply = p.handler().answer(request).expect("answered");
    let told = p.handler().world_side_effect(ConnId(3), request);
    (reply.text("result").map(str::to_string), told)
}

fn config(login: pes_identity::LoginGate, accounts: AccountStore) -> Pes2021Config {
    Pes2021Config {
        accounts,
        login: Some(login),
        ..Default::default()
    }
}

#[test]
fn a_refused_login_does_not_authenticate_the_connection() {
    for title in STEAM_TITLES {
        let accounts = AccountStore::default();
        // Accepted over HTTP but linked to no account.
        accounts.remember_steam_id(&STEAM_ID.to_string());
        let config = config(gate(pes_identity::AuthMode::Registered, &[]), accounts);
        let (result, told) = attempt(title, &config, &login(STEAM_ID));
        assert_eq!(result.as_deref(), Some("ERR_REFUSED"), "{title}");
        assert!(
            told.is_none(),
            "{title}: a refused login reached the World as {told:?}"
        );
    }
}

#[test]
fn registered_mode_needs_the_http_steam_check_first() {
    let accounts = AccountStore::default();
    let config = config(
        gate(pes_identity::AuthMode::Registered, &[STEAM_ID]),
        accounts.clone(),
    );
    let (result, told) = attempt(Title::Pes2021, &config, &login(STEAM_ID));
    assert_eq!(
        result.as_deref(),
        Some("ERR_REFUSED"),
        "linked, but never accepted over HTTP"
    );
    assert!(told.is_none());

    // Another player's HTTP login does not vouch for this one.
    accounts.remember_steam_id("76561198000000000");
    let (result, _) = attempt(Title::Pes2021, &config, &login(STEAM_ID));
    assert_eq!(result.as_deref(), Some("ERR_REFUSED"));
}

#[test]
fn a_linked_steam_id_that_passed_http_logs_in() {
    for title in STEAM_TITLES {
        let accounts = AccountStore::default();
        accounts.remember_steam_id(&STEAM_ID.to_string());
        let config = config(
            gate(pes_identity::AuthMode::Registered, &[STEAM_ID]),
            accounts,
        );
        let (result, told) = attempt(title, &config, &login(STEAM_ID));
        assert_eq!(result.as_deref(), Some("NOERR"), "{title}");
        let Some(Command::Authenticated { account, .. }) = told else {
            panic!("{title}: {told:?}")
        };
        let expected = pes_era_keyvalue::account::title_pid(title, &STEAM_ID.to_string()).unwrap();
        assert_eq!(u64::from(account.id.0), expected as u64, "{title}");
    }
}

/// Open mode keeps its promise: a Steam id nobody linked and the HTTP side
/// never saw still logs in, as every retail run so far has.
#[test]
fn open_mode_still_admits_an_unseen_steam_id() {
    let config = config(
        gate(pes_identity::AuthMode::Open, &[]),
        AccountStore::default(),
    );
    let (result, told) = attempt(Title::Pes2021, &config, &login(STEAM_ID));
    assert_eq!(result.as_deref(), Some("NOERR"));
    assert!(
        matches!(told, Some(Command::Authenticated { .. })),
        "{told:?}"
    );
}

/// The World link reports only the id the account handler admitted, never
/// one that differs from it or a login naming none.
#[test]
fn a_login_naming_no_steam_id_is_not_authenticated_under_someone_else_s() {
    let accounts = AccountStore::default();
    accounts.remember_steam_id(&STEAM_ID.to_string());
    let config = config(gate(pes_identity::AuthMode::Open, &[]), accounts);
    let mut bare = KvMessage::new();
    bare.set_text("msg", "CMD_LOGIN").set_num("rqid", 22);
    let (_, told) = attempt(Title::Pes2021, &config, &bare);
    assert!(told.is_none(), "{told:?}");
}

/// The store-wide "last authenticated" id belongs to whichever client posted
/// to the HTTP side last. A connection that never logged in must not be
/// answered as that player, nor create one under that id.
#[test]
fn a_connection_that_never_logged_in_does_not_inherit_the_last_steam_id() {
    for title in STEAM_TITLES {
        let accounts = AccountStore::default();
        let id = STEAM_ID.to_string();
        assert!(accounts.create_for(&id, "alice"));
        accounts.remember_steam_id(&id);
        let config = config(gate(pes_identity::AuthMode::Open, &[]), accounts.clone());

        let stranger = profile(title, &config);
        let mut ask = KvMessage::new();
        ask.set_text("msg", "CMD_GET_PLAYER_DATA")
            .set_num("rqid", 5);
        let reply = stranger.handler().answer(&ask).expect("answered");
        assert_eq!(reply.text("has_data"), Some("NO"), "{title}");
        assert!(reply.record("pname").is_none(), "{title}");

        let mut create = KvMessage::new();
        create
            .set_text("msg", "CMD_CREATE_PLAYER")
            .set_num("rqid", 6);
        create.set_text("name", "mallory");
        let reply = stranger.handler().answer(&create).expect("answered");
        assert_eq!(reply.text("result"), Some("ERR_REFUSED"), "{title}");
        assert_eq!(accounts.len(), 1, "{title}: a player was filed");

        // The connection that did log in as that id is still answered.
        let owner = profile(title, &config);
        assert_eq!(
            owner
                .handler()
                .answer(&login(STEAM_ID))
                .and_then(|r| r.text("result").map(str::to_string))
                .as_deref(),
            Some("NOERR"),
            "{title}"
        );
        let reply = owner.handler().answer(&ask).expect("answered");
        assert_eq!(reply.text("has_data"), Some("YES"), "{title}");
    }
}
