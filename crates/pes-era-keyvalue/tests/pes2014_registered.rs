//! PES 2014's `CMD_LOGIN` under `auth.mode = "registered"`.
//!
//! PES 2014 logs in with a Konami ID: `gameid_auth` checks it against the
//! panel account of that name, then the TCP `CMD_LOGIN` is tied to the post.
//! The account table is asked once, by `gameid_auth`. These tests pin the
//! other half: a `CMD_LOGIN` no check stands behind is refused and reaches
//! nobody, and one that does is admitted without the table being asked again
//! (asking would look up a credential no panel account can link, and in open
//! mode would create an anonymous account for it).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::konami_login::{KonamiLogins, Unbound};
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_world::command::Command;
use pes_world::ids::ConnId;

/// Counts how often the account table is asked, and never provisions.
struct Counting(Arc<AtomicUsize>);

impl pes_identity::LoginBackend for Counting {
    fn login(
        &mut self,
        _: &pes_identity::Credential,
        _: pes_identity::AuthMode,
        _: &str,
    ) -> Result<pes_identity::Resolution, pes_identity::IdentityError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(pes_identity::Resolution::Unknown)
    }
}

fn config(
    mode: pes_identity::AuthMode,
    konami: &KonamiLogins,
) -> (Pes2021Config, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let gate = pes_identity::LoginGate::new(Arc::new(Mutex::new(Counting(asked.clone()))), mode);
    (
        Pes2021Config {
            accounts: AccountStore::default(),
            login: Some(gate),
            konami: Some(konami.clone()),
            ..Default::default()
        },
        asked,
    )
}

fn login(username: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text("msg", "CMD_LOGIN")
        .set_num("rqid", 22)
        .set_text("svrtype", "MENU")
        .set_text("platform", "PC")
        .set_text("username", username)
        .set_text("hash", "mixNs4PUt0oELL1erQoryQ==");
    m
}

fn attempt(config: &Pes2021Config, request: &KvMessage) -> (Option<String>, Option<Command>) {
    let p = profile(Title::Pes2014, config);
    let reply = p.handler().answer(request).expect("answered");
    let told = p.handler().world_side_effect(ConnId(3), request);
    (reply.text("result").map(str::to_string), told)
}

#[test]
fn registered_mode_refuses_a_login_no_konami_id_check_precedes() {
    let konami = KonamiLogins::new(Unbound::Refuse);
    let (config, _) = config(pes_identity::AuthMode::Registered, &konami);
    let (result, told) = attempt(&config, &login("nobody"));
    assert_eq!(result.as_deref(), Some("ERR_REFUSED"));
    assert!(
        told.is_none(),
        "a refused login reached the World: {told:?}"
    );
}

#[test]
fn registered_mode_admits_a_login_its_konami_id_check_passed_without_asking_the_table_again() {
    let konami = KonamiLogins::new(Unbound::Refuse);
    konami.record("alice", "secret");
    let (config, asked) = config(pes_identity::AuthMode::Registered, &konami);
    let (result, told) = attempt(&config, &login("alice"));
    assert_eq!(result.as_deref(), Some("NOERR"));
    assert!(
        matches!(told, Some(Command::Authenticated { .. })),
        "{told:?}"
    );
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[test]
fn open_mode_with_a_checked_konami_id_creates_no_account_in_the_table() {
    let konami = KonamiLogins::new(Unbound::Admit);
    konami.record("pe", "secret");
    let (config, asked) = config(pes_identity::AuthMode::Open, &konami);
    let (result, _) = attempt(&config, &login("pe"));
    assert_eq!(result.as_deref(), Some("NOERR"));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}
