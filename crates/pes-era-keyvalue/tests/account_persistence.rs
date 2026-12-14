//! An account outlives the process that created it.
//!
//! A server restart used to send the next client back to the create-account
//! screen, which is not a policy choice: a lobby that forgets its players on
//! every restart is broken. This checks the property through the store's own
//! API, because the failure it guards against only shows up across two
//! processes and a unit test of one call cannot see it.

use pes_era_keyvalue::account::AccountStore;

fn temp_path(tag: &str) -> std::path::PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "pes-accounts-{tag}-{}-{}.tsv",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default(),
    ));
    path
}

#[test]
fn a_player_created_in_one_process_is_there_in_the_next() {
    let path = temp_path("restart");

    let first = AccountStore::with_file(&path);
    first.remember_steam_id("76561198101724527");
    first.create("player1");
    drop(first);

    let second = AccountStore::with_file(&path);
    second.remember_steam_id("76561198101724527");
    assert_eq!(second.current().as_deref(), Some("player1"));

    let _ = std::fs::remove_file(&path);
}

/// The file is keyed by platform id, so two players do not overwrite each
/// other. Nothing serves two clients yet, but the file outlives the code that
/// writes it and a format that cannot hold two would have to be migrated.
#[test]
fn two_players_are_kept_apart_by_platform_id() {
    let path = temp_path("two");

    let store = AccountStore::with_file(&path);
    store.remember_steam_id("76561198000000001");
    store.create("alice");
    store.remember_steam_id("76561198000000002");
    store.create("bob");
    assert_eq!(store.len(), 2);
    drop(store);

    let reopened = AccountStore::with_file(&path);
    reopened.remember_steam_id("76561198000000001");
    assert_eq!(reopened.current().as_deref(), Some("alice"));
    reopened.remember_steam_id("76561198000000002");
    assert_eq!(reopened.current().as_deref(), Some("bob"));

    let _ = std::fs::remove_file(&path);
}

/// Without a file the store behaves exactly as it did before, because a
/// deployment that has not asked for persistence should not get a file.
#[test]
fn a_store_with_no_file_writes_nothing_and_still_works() {
    let store = AccountStore::default();
    store.create("in-memory");
    assert_eq!(store.current().as_deref(), Some("in-memory"));
    assert_eq!(store.len(), 1);
}

/// A truncated or hand-edited file must not cost every other player their
/// account, so a line that does not parse is skipped and the rest load.
#[test]
fn a_malformed_line_does_not_discard_the_others() {
    let path = temp_path("malformed");
    std::fs::write(
        &path,
        "76561198000000001\talice\nthis line has no tab\n\n76561198000000002\tbob\n",
    )
    .expect("the fixture writes");

    let store = AccountStore::with_file(&path);
    assert_eq!(store.len(), 2);
    store.remember_steam_id("76561198000000002");
    assert_eq!(store.current().as_deref(), Some("bob"));

    let _ = std::fs::remove_file(&path);
}

/// Reading a file that is not there is how the very first run goes, and it has
/// to be ordinary rather than an error.
#[test]
fn a_missing_file_is_an_empty_store_rather_than_a_failure() {
    let path = temp_path("absent");
    let store = AccountStore::with_file(&path);
    assert!(store.is_empty());
    assert_eq!(store.current(), None);
}

/// With several players stored, the one the HTTP side last saw is the only
/// one `current` names. A platform id with no player of its own is nobody,
/// never the first player in the file.
#[test]
fn several_players_never_stand_in_for_one_another() {
    let store = AccountStore::default();
    store.remember_steam_id("76561198000000001");
    store.create("alice");
    store.remember_steam_id("76561198000000002");
    store.create("bob");

    store.remember_steam_id("76561198000000003");
    assert_eq!(store.current(), None, "a third player has no account yet");
    assert_eq!(
        store.name_for(Some("76561198000000001")).as_deref(),
        Some("alice")
    );
    assert_eq!(
        store.name_for(Some("76561198000000009")),
        None,
        "no fallback from a known id"
    );
}

/// Loaded from a file with several players and no id seen yet, nothing says
/// which of them is asking, so nobody is named.
#[test]
fn several_stored_players_and_no_id_name_nobody() {
    let path = temp_path("several");
    std::fs::write(&path, "76561198000000001\talice\n76561198000000002\tbob\n").expect("writes");
    let store = AccountStore::with_file(&path);
    assert_eq!(store.current(), None);
    let _ = std::fs::remove_file(&path);

    let path = temp_path("one");
    std::fs::write(&path, "76561198000000001\talice\n").expect("writes");
    let store = AccountStore::with_file(&path);
    assert_eq!(
        store.current().as_deref(),
        Some("alice"),
        "the only player is unambiguous"
    );
    let _ = std::fs::remove_file(&path);
}

/// The account context answers each connection about its own player, whoever
/// the HTTP side saw last.
#[test]
fn the_player_list_and_info_answer_each_connection_about_its_own_player() {
    use pes_era_keyvalue::account::AccountHandler;
    use pes_era_keyvalue::service::ContextHandler;
    use pes_proto::KvMessage;

    let request = |command: &str| {
        let mut m = KvMessage::new();
        m.set_text(pes_era_keyvalue::envelope::MSG, command);
        m.set_num(pes_era_keyvalue::envelope::RQID, 1);
        m
    };
    let login = |steam_id: u64| {
        let mut m = request("CMD_LOGIN");
        m.set_text("username", &format!("{steam_id:x}"));
        m
    };
    let (alice, bob) = (76561198000000001u64, 76561198000000002u64);
    let store = AccountStore::default();
    store.create_for(&alice.to_string(), "alice");
    store.create_for(&bob.to_string(), "bob");
    // The HTTP side saw bob last.
    store.remember_steam_id(&bob.to_string());

    let handler = AccountHandler::for_title(pes_proto::Title::Pes2021).with_store(store);
    handler.answer(&login(alice)).expect("login answered");
    let list = handler
        .answer(&request("CMD_GET_PLAYERLIST"))
        .expect("list");
    let entries = list.list("player_data").expect("a player list");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].text("name"), Some("alice"));
    let info = handler
        .answer(&request("CMD_GET_PLAYERINFO"))
        .expect("info");
    assert_eq!(info.text("name"), Some("alice"));
}

fn lines(path: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Creating a player adds one line; it does not rewrite the file.
#[test]
fn a_creation_appends_one_line() {
    let path = temp_path("append");
    let store = AccountStore::with_file(&path);
    store.create_for("76561198000000001", "alice");
    store.create_for("76561198000000002", "bob");
    store.create_for("76561198000000001", "alice2");
    assert_eq!(
        lines(&path),
        [
            "76561198000000001\talice",
            "76561198000000002\tbob",
            "76561198000000001\talice2"
        ],
    );
    // Sending the name it already has writes nothing.
    store.create_for("76561198000000001", "alice2");
    assert_eq!(lines(&path).len(), 3);
    drop(store);
    let reopened = AccountStore::with_file(&path);
    assert_eq!(
        reopened.name_of("76561198000000001").as_deref(),
        Some("alice2"),
        "the later line wins"
    );
    assert_eq!(reopened.len(), 2);
    let _ = std::fs::remove_file(&path);
}

/// Superseded lines are compacted away before they outnumber the records.
#[test]
fn the_file_is_compacted() {
    let path = temp_path("compact");
    let store = AccountStore::with_file(&path);
    for id in 0..20u64 {
        for n in 0..pes_era_keyvalue::account::MAX_PLAYER_CREATIONS {
            assert!(store.create_for(&(76561198000000000 + id).to_string(), &format!("p{id}-{n}")));
        }
    }
    assert!(
        lines(&path).len() <= 2 * 20 + 64,
        "{} lines",
        lines(&path).len()
    );
    drop(store);
    let reopened = AccountStore::with_file(&path);
    assert_eq!(reopened.len(), 20);
    assert_eq!(
        reopened.name_of("76561198000000007").as_deref(),
        Some("p7-7")
    );
    let _ = std::fs::remove_file(&path);
}

/// A last line a crash cut short is dropped, and the next write does not
/// join a record onto it.
#[test]
fn a_torn_last_line_is_dropped_and_not_extended() {
    let path = temp_path("torn");
    std::fs::write(&path, "76561198000000001\talice\n76561198000000002\tbo").unwrap();
    let store = AccountStore::with_file(&path);
    assert_eq!(store.len(), 1);
    store.create_for("76561198000000003", "carol");
    drop(store);
    let reopened = AccountStore::with_file(&path);
    assert_eq!(
        reopened.name_of("76561198000000001").as_deref(),
        Some("alice")
    );
    assert_eq!(
        reopened.name_of("76561198000000003").as_deref(),
        Some("carol")
    );
    assert_eq!(reopened.name_of("76561198000000002"), None);
    let _ = std::fs::remove_file(&path);
}

/// A name cannot smuggle a second record into the file.
#[test]
fn a_name_with_a_newline_writes_no_line() {
    let path = temp_path("inject");
    let store = AccountStore::with_file(&path);
    store.create_for("76561198000000001", "x\n76561198000000009\tpwned");
    assert!(lines(&path).is_empty());
    let _ = std::fs::remove_file(&path);
}

/// An account renaming its player without end is stopped, and says so.
#[test]
fn player_creation_is_capped_per_account() {
    use pes_era_keyvalue::service::ContextHandler;
    let handler = pes_era_keyvalue::account::AccountHandler::default();
    let mut login = pes_proto::KvMessage::new();
    login
        .set_text("msg", "CMD_LOGIN")
        .set_num("rqid", 1)
        .set_text("username", &format!("{:x}", 76561198000000005u64));
    handler.answer(&login);
    let create = |name: &str| {
        let mut m = pes_proto::KvMessage::new();
        m.set_text("msg", "CMD_CREATE_PLAYER")
            .set_num("rqid", 2)
            .set_text("name", name);
        handler
            .answer(&m)
            .unwrap()
            .text("result")
            .map(str::to_string)
    };
    for n in 0..pes_era_keyvalue::account::MAX_PLAYER_CREATIONS {
        assert_eq!(create(&format!("p{n}")).as_deref(), Some("NOERR"));
    }
    assert_eq!(create("one-more").as_deref(), Some("ERR_REFUSED"));
    // The name it already has is still acknowledged.
    let last = format!("p{}", pes_era_keyvalue::account::MAX_PLAYER_CREATIONS - 1);
    assert_eq!(create(&last).as_deref(), Some("NOERR"));
}
