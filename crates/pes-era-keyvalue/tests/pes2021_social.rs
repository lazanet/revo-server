//! PES 2021 and PES 2017 players following, refusing and looking each other up,
//! through the real profile and a real World, with the World's events written
//! to SQLite.
//!
//! Each request goes the way the server sends it: the profile's chain turns it
//! into a World command, the World answers with messages, and the chain renders
//! each message for the connection it is addressed to, stamped with that
//! connection's own request number. Nothing here calls a handler's `answer`,
//! because none of these commands is answered from configuration.

use std::collections::HashMap;

use pes_era_keyvalue::account::AccountStore;
use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config, Pes2021Profile};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_runtime::parked::Parked;
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Effect, Event};
use pes_world::ids::LobbyId;
use pes_world::{Command, ConnId, LobbyConfig, World};

/// A Steam id for which `title`'s player id (`account::title_pid`) is `pid`.
fn steam_for(title: pes_proto::Title, pid: i64) -> u64 {
    let salt = pes_era_keyvalue::account::title_pid(title, "0").unwrap() as u64;
    0x0110_0001_0000_0000 | (pid as u64 ^ salt)
}

struct Client {
    profile: Pes2021Profile,
    parked: Parked,
    next_rqid: i64,
}

struct Server {
    title: Title,
    world: World,
    clients: HashMap<ConnId, Client>,
    events: Vec<Event>,
    config: Pes2021Config,
}

impl Server {
    fn new(title: Title) -> Self {
        let world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby".into(),
            capacity: 100,
            max_rooms: 40,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title,
        }]);
        let config = Pes2021Config {
            accounts: AccountStore::default(),
            ..Pes2021Config::default()
        };
        Self {
            title,
            world,
            clients: HashMap::new(),
            events: Vec::new(),
            config,
        }
    }

    /// Connect, log in as `pid` and select the player, as a client does.
    fn join(&mut self, pid: i64, name: &str) -> ConnId {
        let conn = ConnId(pid as u64);
        self.config
            .accounts
            .create_for(&steam_for(self.title, pid).to_string(), name);
        let client = Client {
            profile: profile(self.title, &self.config),
            parked: Parked::new(),
            next_rqid: 1,
        };
        self.clients.insert(conn, client);
        self.world.apply(Command::Connected {
            conn,
            title: self.title,
        });
        let mut login = KvMessage::new();
        login.set_text("username", &format!("{:x}", steam_for(self.title, pid)));
        self.send(conn, "CMD_LOGIN", login);
        let mut select = KvMessage::new();
        select.set_num("player_id", 1);
        self.send(conn, "CMD_SET_CURRENTPLAYER", select);
        conn
    }

    /// Send one request; return every reply rendered for every connection.
    fn send(
        &mut self,
        conn: ConnId,
        command: &str,
        mut request: KvMessage,
    ) -> HashMap<ConnId, Vec<KvMessage>> {
        let client = self.clients.get_mut(&conn).expect("connected");
        let rqid = client.next_rqid;
        client.next_rqid += 1;
        request
            .set_text(envelope::MSG, command)
            .set_num(envelope::RQID, rqid)
            .set_text("svrtype", "MENU");
        client.parked.park(command, rqid);
        let handler = client.profile.handler();
        let mut outcome = pes_world::Outcome::default();
        // A request nothing routes is answered before its side effect is
        // taken, as the runtime does; the login's side effect depends on it.
        if handler.world_command(conn, &request).is_none() {
            handler.answer(&request);
        }
        if let Some(effect) = handler.world_side_effect(conn, &request) {
            let o = self.world.apply(effect);
            outcome.effects.extend(o.effects);
            outcome.events.extend(o.events);
        }
        if let Some(routed) = handler.world_command(conn, &request) {
            let o = self.world.apply(routed);
            outcome.effects.extend(o.effects);
            outcome.events.extend(o.events);
        }
        self.events.extend(outcome.events.iter().cloned());
        let mut out: HashMap<ConnId, Vec<KvMessage>> = HashMap::new();
        for effect in &outcome.effects {
            let (targets, message) = match effect {
                Effect::Send { conn, message } => (vec![*conn], message),
                Effect::Broadcast { conns, message } => (conns.clone(), message),
                Effect::Disconnect { .. } => continue,
            };
            for target in targets {
                let Some(recipient) = self.clients.get(&target) else {
                    continue;
                };
                let handler = recipient.profile.handler();
                let correlation = handler.correlation(&recipient.parked, message);
                for mut reply in handler.render_world_for(target, message) {
                    reply.set_num(envelope::RQID, correlation);
                    out.entry(target).or_default().push(reply);
                }
            }
        }
        out
    }

    /// The one reply `conn` got to what it just sent.
    fn ask(&mut self, conn: ConnId, command: &str, request: KvMessage) -> KvMessage {
        let rqid = self.clients[&conn].next_rqid;
        let mut replies = self.send(conn, command, request);
        let mine = replies.remove(&conn).unwrap_or_default();
        let answer: Vec<_> = mine
            .into_iter()
            .filter(|r| r.command() == Some(command))
            .collect();
        assert_eq!(
            answer.len(),
            1,
            "{command} was answered {} times",
            answer.len()
        );
        assert_eq!(
            answer[0].num(envelope::RQID),
            Some(rqid),
            "{command} carries its own request number"
        );
        answer.into_iter().next().unwrap()
    }
}

fn user(pid: i64, name: &str) -> KvMessage {
    let mut pname = KvMessage::new();
    pname.set_text("name", name);
    let mut u = KvMessage::new();
    u.set_num("pid", pid).set_record("pname", pname);
    u
}

#[test]
fn following_reaches_the_world_the_list_and_the_followed_players_card() {
    let mut s = Server::new(Title::Pes2021);
    let (a, b) = (s.join(111, "alice"), s.join(222, "bob"));

    let mut follow = KvMessage::new();
    follow.set_list("follow_user_id_list", vec![user(222, "bob")]);
    let reply = s.ask(a, "CMD_FOLLOW_USER", follow);
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));

    let list = s.ask(a, "CMD_GET_FOLLOW_LIST", KvMessage::new());
    assert_eq!(list.num("follow_list_num"), Some(1));
    let entry = &list.list("follow_list").expect("list")[0];
    let followed = entry.record("user_id").expect("user_id");
    assert_eq!(followed.num("pid"), Some(222));
    assert_eq!(
        followed.record("pname").and_then(|p| p.text("name")),
        Some("bob")
    );
    assert_eq!(entry.text("is_locked"), Some("NO"));

    let mut lock = KvMessage::new();
    lock.set_num("target_pid", 222).set_text("is_lock", "YES");
    assert_eq!(
        s.ask(a, "CMD_LOCK_FOLLOW_USER", lock)
            .text(envelope::RESULT),
        Some("NOERR")
    );
    let list = s.ask(a, "CMD_GET_FOLLOW_LIST", KvMessage::new());
    assert_eq!(
        list.list("follow_list").unwrap()[0].text("is_locked"),
        Some("YES")
    );

    // Bob's card, as Alice sees it and as Bob sees himself.
    let mut ask = KvMessage::new();
    ask.set_num("pid", 111)
        .set_record("user_id", user(222, "bob"));
    let card = s.ask(a, "CMD_GET_PLAYERINFO", ask);
    assert_eq!(card.num("pid"), Some(222));
    let coop = card.record("coop_profile_data").expect("coop_profile_data");
    assert_eq!(coop.text("is_follow"), Some("YES"));
    assert_eq!(coop.num("follower"), Some(1));
    let mut own = KvMessage::new();
    own.set_num("pid", 222)
        .set_record("user_id", user(222, "bob"));
    let card = s.ask(b, "CMD_GET_PLAYERINFO", own);
    assert_eq!(
        card.record("coop_profile_data")
            .and_then(|c| c.text("is_follow")),
        Some("NO")
    );

    assert!(s.events.contains(&Event::PlayerFollowed {
        by: pes_world::ids::UserId(111),
        target: pes_world::ids::UserId(222)
    }));
}

#[test]
fn the_coop_profile_of_another_player_is_answered_from_the_world() {
    let mut s = Server::new(Title::Pes2021);
    let (a, b) = (s.join(111, "alice"), s.join(222, "bob"));
    let mut follow = KvMessage::new();
    follow.set_list("follow_user_id_list", vec![user(222, "bob")]);
    s.ask(a, "CMD_FOLLOW_USER", follow);

    let mut ask = KvMessage::new();
    ask.set_num("pid", 222);
    let reply = s.ask(a, "CMD_GET_COOP_PROFILE", ask);
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    let info = reply.record("user_info").expect("user_info");
    assert_eq!(info.num("pid"), Some(222));
    assert_eq!(
        info.record("pname").and_then(|p| p.text("name")),
        Some("bob")
    );
    let data = reply
        .record("coop_profile_data")
        .expect("coop_profile_data");
    assert_eq!(data.text("is_follow"), Some("YES"));
    assert_eq!(data.num("follower"), Some(1));

    // Bob's own profile: his name, and he does not follow himself.
    let mut own = KvMessage::new();
    own.set_num("pid", 222);
    let reply = s.ask(b, "CMD_GET_COOP_PROFILE", own);
    assert_eq!(
        reply
            .record("user_info")
            .and_then(|u| u.record("pname"))
            .and_then(|p| p.text("name")),
        Some("bob")
    );
    assert_eq!(
        reply
            .record("coop_profile_data")
            .and_then(|c| c.text("is_follow")),
        Some("NO")
    );

    // A player who is not here is refused, not given an empty profile.
    let mut missing = KvMessage::new();
    missing.set_num("pid", 999);
    let reply = s.ask(a, "CMD_GET_COOP_PROFILE", missing);
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_REFUSED"));
}

#[test]
fn a_profile_set_by_one_player_is_on_the_card_another_reads() {
    let mut s = Server::new(Title::Pes2021);
    let (a, b) = (s.join(111, "alice"), s.join(222, "bob"));
    let mut inner = KvMessage::new();
    inner
        .set_text("favorite_team", "Blue")
        .set_text("favorite_player", "Nine")
        .set_text("intro", "hi");
    let mut set = KvMessage::new();
    set.set_record("profile", inner);
    let reply = s.ask(a, "CMD_SET_PLAYERPROFILE", set);
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));

    let mut ask = KvMessage::new();
    ask.set_record("user_id", user(111, "alice"));
    let card = s.ask(b, "CMD_GET_PLAYERINFO", ask);
    assert_eq!(card.text("favoriteTeam"), Some("Blue"));
    assert_eq!(card.text("favoritePlayer"), Some("Nine"));
    assert_eq!(card.text("intro"), Some("hi"));
    assert_eq!(
        card.record("pname").and_then(|p| p.text("name")),
        Some("alice")
    );
}

#[test]
fn the_two_refusal_lists_are_kept_apart() {
    let mut s = Server::new(Title::Pes2021);
    let (a, _b, _c) = (
        s.join(111, "alice"),
        s.join(222, "bob"),
        s.join(333, "carol"),
    );

    let mut coop = KvMessage::new();
    coop.set_num_array("set_reject_pid_list", &[222]);
    let reply = s.ask(a, "CMD_SET_COOP_REJECT", coop);
    assert_eq!(
        reply.num("reject_list_num"),
        Some(1),
        "the co-op setter reads the list back"
    );
    let entry = &reply.list("reject_list").unwrap()[0];
    assert_eq!(entry.num("pid"), Some(222));
    assert_eq!(
        entry.record("pname").and_then(|p| p.text("name")),
        Some("bob")
    );

    let mut matched = KvMessage::new();
    matched
        .set_num("reject_pid", 333)
        .set_text("is_reject", "YES");
    let reply = s.ask(a, "CMD_SET_MATCHREJECTPID", matched);
    assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
    assert!(
        reply.get("reject_list").is_none(),
        "the match setter reads only its result"
    );

    let coop_list = s.ask(a, "CMD_GET_COOP_REJECT_LIST", KvMessage::new());
    let match_list = s.ask(a, "CMD_GET_MATCHREJECTLIST", KvMessage::new());
    let pids = |m: &KvMessage| {
        m.list("reject_list")
            .unwrap_or(&[])
            .iter()
            .filter_map(|e| e.num("pid"))
            .collect::<Vec<_>>()
    };
    assert_eq!(pids(&coop_list), vec![222]);
    assert_eq!(pids(&match_list), vec![333]);

    let mut unset = KvMessage::new();
    unset.set_num("reject_pid", 333).set_text("is_reject", "NO");
    s.ask(a, "CMD_SET_MATCHREJECTPID", unset);
    let match_list = s.ask(a, "CMD_GET_MATCHREJECTLIST", KvMessage::new());
    assert_eq!(match_list.num("reject_list_num"), Some(0));
}

#[test]
fn a_refused_request_is_answered_on_its_own_command() {
    let mut s = Server::new(Title::Pes2021);
    let a = s.join(111, "alice");
    let mut follow = KvMessage::new();
    follow.set_list("follow_user_id_list", vec![user(999, "nobody")]);
    let reply = s.ask(a, "CMD_FOLLOW_USER", follow);
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_REFUSED"));
    let mut lock = KvMessage::new();
    lock.set_num("target_pid", 999).set_text("is_lock", "YES");
    assert_eq!(
        s.ask(a, "CMD_LOCK_FOLLOW_USER", lock)
            .text(envelope::RESULT),
        Some("ERR_REFUSED")
    );
}

#[test]
fn pes2017_reads_a_card_in_its_own_shape_and_its_own_reject_list() {
    let mut s = Server::new(Title::Pes2017);
    let (a, b) = (s.join(111, "alice"), s.join(222, "bob"));
    let mut set = KvMessage::new();
    set.set_num("favorite_team", 101)
        .set_num("favorite_player", 7)
        .set_text("intro", "hey");
    s.ask(b, "CMD_SET_PLAYERPROFILE", set);

    let mut ask = KvMessage::new();
    ask.set_num("pid", 222);
    let card = s.ask(a, "CMD_GET_PLAYERINFO", ask);
    assert_eq!(card.text("name"), Some("bob"));
    assert_eq!(card.num("favoriteTeam"), Some(101));
    assert_eq!(card.text("intro"), Some("hey"));
    assert!(
        card.record("rankmatch_stats").is_some(),
        "the nested shape PES 2017 accepts"
    );

    let mut reject = KvMessage::new();
    reject
        .set_num("reject_pid", 222)
        .set_text("is_reject", "YES");
    s.ask(a, "CMD_SET_MATCHREJECTPID", reject);
    let list = s.ask(a, "CMD_GET_MATCHREJECTLIST", KvMessage::new());
    let entry = &list.list("reject_list").unwrap()[0];
    assert_eq!(
        entry.text("pname"),
        Some("bob"),
        "PES 2017 reads pname as text"
    );
}

#[test]
fn every_change_lands_in_sqlite() {
    let mut s = Server::new(Title::Pes2021);
    let (a, _b) = (s.join(111, "alice"), s.join(222, "bob"));
    let mut follow = KvMessage::new();
    follow.set_list("follow_user_id_list", vec![user(222, "bob")]);
    s.ask(a, "CMD_FOLLOW_USER", follow);
    let mut lock = KvMessage::new();
    lock.set_num("target_pid", 222).set_text("is_lock", "YES");
    s.ask(a, "CMD_LOCK_FOLLOW_USER", lock);
    let mut coop = KvMessage::new();
    coop.set_num_array("set_reject_pid_list", &[222]);
    s.ask(a, "CMD_SET_COOP_REJECT", coop);
    let mut set = KvMessage::new();
    set.set_text("intro", "stored");
    s.ask(a, "CMD_SET_PLAYERPROFILE", set);

    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(1, &s.events).unwrap();
    assert_eq!(db.all_follows().unwrap(), vec![(111, 222, true)]);
    assert_eq!(
        db.all_match_rejects().unwrap(),
        vec![(111, 222, pes_world::model::RejectList::Coop)]
    );
    let profiles = db.all_public_profiles().unwrap();
    assert_eq!(
        profiles,
        vec![(111, String::new(), String::new(), "stored".to_string())]
    );
}
