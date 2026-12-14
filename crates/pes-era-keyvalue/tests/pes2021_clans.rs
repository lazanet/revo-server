//! PES 2021 clans, end to end through the whole PES 2021 chain and a real World.
//!
//! Each request goes through the same handler chain a connection uses, becomes
//! a World command, and the World's answer is rendered back for the connection
//! that asked, with the `rqid` it asked under. Every event the World emits is
//! written to an SQLite store, and what the store then holds is checked too.

use pes_era_keyvalue::envelope;
use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
use pes_era_keyvalue::service::ContextHandler;
use pes_proto::{KvMessage, Title};
use pes_runtime::parked::Parked;
use pes_storage::storage::Storage;
use pes_storage_sqlite::{SqliteStorage, GROUP_REQUEST_APPLICATION, GROUP_REQUEST_INVITATION};
use pes_world::command::Effect;
use pes_world::{ConnId, World};

/// A Steam id whose low 32 bits, the client's `pid`, are `pid`.
fn steam_id(pid: i64) -> u64 {
    0x0110_0001_0000_0000 | pid as u64
}

struct Server {
    world: World,
    db: SqliteStorage,
    seq: u64,
    config: Pes2021Config,
}

struct Client {
    conn: ConnId,
    pid: i64,
    parked: Parked,
    rqid: i64,
}

impl Server {
    fn new() -> Self {
        Self {
            world: World::new([]),
            db: SqliteStorage::in_memory().unwrap(),
            seq: 0,
            config: Pes2021Config::default(),
        }
    }

    fn apply(&mut self, command: pes_world::Command) -> pes_world::Outcome {
        let outcome = self.world.apply(command);
        if !outcome.events.is_empty() {
            self.seq += 1;
            self.db.apply(self.seq, &outcome.events).expect("stored");
        }
        outcome
    }

    /// Log a client in the way the chain does: `CMD_LOGIN`, then
    /// `CMD_SET_CURRENTPLAYER`, both answered and then side effects of the
    /// World link.
    fn login(&mut self, pid: i64, name: &str) -> Client {
        let conn = ConnId(pid as u64);
        self.config.accounts.create(name);
        self.config
            .accounts
            .remember_steam_id(&steam_id(pid).to_string());
        self.apply(pes_world::Command::Connected {
            conn,
            title: Title::Pes2021,
        });
        let chain = profile(Title::Pes2021, &self.config);
        let mut login = KvMessage::new();
        login
            .set_text(envelope::MSG, "CMD_LOGIN")
            .set_num(envelope::RQID, 1);
        login.set_text("username", &format!("{:x}", steam_id(pid)));
        let mut select = KvMessage::new();
        select
            .set_text(envelope::MSG, "CMD_SET_CURRENTPLAYER")
            .set_num(envelope::RQID, 2);
        select.set_num("player_id", 1);
        for message in [login, select] {
            // Answered first, as the runtime does: the account handler's
            // verdict on the login is what the World link reports.
            chain.handler().answer(&message);
            let effect = chain
                .handler()
                .world_side_effect(conn, &message)
                .expect("reaches the World");
            self.apply(effect);
        }
        Client {
            conn,
            pid,
            parked: Parked::new(),
            rqid: 10,
        }
    }

    /// Send one request and return this connection's rendered reply to it.
    fn send(&mut self, client: &mut Client, request: KvMessage) -> KvMessage {
        let chain = profile(Title::Pes2021, &self.config);
        let handler = chain.handler();
        let command = request.command().expect("named").to_string();
        client.rqid += 1;
        let mut request = request;
        request
            .set_num(envelope::RQID, client.rqid)
            .set_num("pid", client.pid);
        client.parked.park(&command, client.rqid);
        // What the service checks before answering a request itself.
        assert!(
            handler.world_command(ConnId(0), &request).is_some(),
            "{command} would be answered without the World"
        );
        let routed = handler
            .world_command(client.conn, &request)
            .unwrap_or_else(|| panic!("{command} did not reach the World"));
        let outcome = self.apply(routed);
        let mut replies = Vec::new();
        for effect in &outcome.effects {
            if let Effect::Send { conn, message } = effect {
                if *conn != client.conn {
                    continue;
                }
                for mut reply in handler.render_world_for(*conn, message) {
                    reply.set_num(envelope::RQID, handler.correlation(&client.parked, message));
                    replies.push(reply);
                }
            }
        }
        assert_eq!(
            replies.len(),
            1,
            "{command}: {replies:?} from {:?}",
            outcome.effects
        );
        let reply = replies.remove(0);
        assert_eq!(reply.command(), Some(command.as_str()));
        assert_eq!(
            reply.num(envelope::RQID),
            Some(client.rqid),
            "{command} answered under another rqid"
        );
        reply
    }
}

fn request(command: &str) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(envelope::MSG, command);
    m
}

fn with_num(command: &str, key: &str, value: i64) -> KvMessage {
    let mut m = request(command);
    m.set_num(key, value);
    m
}

fn user(pid: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("pid", pid);
    m
}

fn pids(members: &[KvMessage]) -> Vec<i64> {
    members
        .iter()
        .filter_map(|m| m.record("user_id")?.num("pid"))
        .collect()
}

#[test]
fn a_clan_is_created_joined_run_and_ended_across_three_players() {
    let mut s = Server::new();
    let mut owner = s.login(111, "owner");
    let mut applicant = s.login(222, "applicant");
    let mut friend = s.login(333, "friend");

    let mut create = request("CMD_CREATE_CLAN");
    create.set_text("clan_name", "Tigers");
    assert_eq!(s.send(&mut owner, create).text("result"), Some("NOERR"));
    assert_eq!(s.db.group_name(1).unwrap().as_deref(), Some("Tigers"));

    // Found by a search, nested options as the request names them.
    let mut options = KvMessage::new();
    options
        .set_text("clan_name", "tig")
        .set_text("enable_request", "NO")
        .set_text("is_joined_clan", "NO");
    let mut search = request("CMD_GET_CLAN_LIST");
    search
        .set_record("search_options", options)
        .set_num("start_index", 0);
    let listed = s.send(&mut applicant, search);
    assert_eq!(listed.num("all_list_num"), Some(1));
    assert_eq!(listed.num("clan_list_num"), Some(1));
    let clan = &listed.list("clan_list").expect("clan_list")[0];
    let settings = clan.record("basic_settings").expect("basic_settings");
    assert_eq!(settings.text("clan_name"), Some("Tigers"));
    let owner_info = settings.record("owner_info").expect("owner_info");
    assert_eq!(
        owner_info.record("user_id").and_then(|u| u.num("pid")),
        Some(111)
    );
    assert_eq!(owner_info.text("is_join_online_mode"), Some("YES"));
    assert_eq!(clan.num("clan_member_num"), Some(1));
    assert!(clan
        .record("clan_stats_online")
        .and_then(|r| r.record("season_match_stats"))
        .is_some());

    // An entry request, listed for the owner, stored until answered.
    assert_eq!(
        s.send(
            &mut applicant,
            with_num("CMD_ENTRY_CLAN", "target_pid", 111)
        )
        .text("result"),
        Some("NOERR")
    );
    let stored = s.db.group_requests().unwrap();
    assert_eq!(
        (stored.len(), stored[0].user, stored[0].kind),
        (1, 222, GROUP_REQUEST_APPLICATION)
    );
    let requests = s.send(&mut owner, request("CMD_GET_CLAN_PENDING_LIST"));
    assert_eq!(requests.num("pending_info_list_num"), Some(1));
    let entry = &requests.list("pending_info_list").expect("list")[0];
    assert_eq!(entry.text("type"), Some("JOIN"));
    assert_eq!(entry.text("status"), Some("PENDING"));
    assert_eq!(
        entry
            .record("appliciant_user_id")
            .and_then(|u| u.num("pid")),
        Some(222)
    );
    assert_eq!(entry.text("applicant_clan_name"), Some("Tigers"));
    assert!(entry.num("date").is_some_and(|d| d > 1_600_000_000));
    let pending = s.send(&mut applicant, request("CMD_GET_CLAN_REQUEST_LIST"));
    let entry = &pending.list("request_info_list").expect("list")[0];
    assert_eq!(entry.text("status"), Some("REQUEST"));
    assert_eq!(
        entry
            .record("appliciant_user_id")
            .and_then(|u| u.num("pid")),
        Some(111)
    );

    assert_eq!(
        s.send(
            &mut owner,
            with_num("CMD_ACCEPT_CLAN_ENTRY", "target_pid", 222)
        )
        .text("result"),
        Some("NOERR")
    );
    assert!(s.db.group_requests().unwrap().is_empty());
    assert_eq!(s.db.group_members(1).unwrap().len(), 2);

    let mut info = request("CMD_GET_CLAN_INFO");
    info.set_record("owner_id", user(111));
    let info = s.send(&mut friend, info);
    let clan = info.record("clan_info").expect("clan_info");
    assert_eq!(clan.num("clan_member_num"), Some(2));
    assert_eq!(
        pids(clan.list("clan_members").expect("members")),
        vec![111, 222]
    );
    let roster = s.send(&mut applicant, request("CMD_GET_CLAN_MEMBER_MODE"));
    assert_eq!(
        pids(roster.list("clan_members").expect("members")),
        vec![111, 222]
    );

    // Settings, nested as the request names them, read back and stored.
    let mut basic = KvMessage::new();
    basic
        .set_text("clan_name", "Tigers")
        .set_text("enable_request", "YES")
        .set_text("clan_comment", "weekends");
    let mut set = request("CMD_SET_CLAN_SETTINGS");
    set.set_record("clan_basic_settings", basic);
    assert_eq!(s.send(&mut owner, set).text("result"), Some("NOERR"));
    let read = s.send(&mut applicant, request("CMD_GET_CLAN_SETTINGS"));
    let basic = read.record("clan_basic_settings").expect("settings");
    assert_eq!(basic.text("clan_comment"), Some("weekends"));
    assert_eq!(basic.text("enable_request"), Some("YES"));
    let stored =
        s.db.all_groups()
            .unwrap()
            .into_iter()
            .find(|g| g.group == 1)
            .expect("stored");
    assert_eq!(
        (stored.comment.as_str(), stored.recruiting),
        ("weekends", 1)
    );

    // An invitation to a player who has gone, waiting when they are back.
    s.apply(pes_world::Command::Disconnected { conn: friend.conn });
    let mut invite = request("CMD_INVITE_CLAN");
    invite.set_record("target_id", user(333));
    assert_eq!(s.send(&mut owner, invite).text("result"), Some("NOERR"));
    assert_eq!(
        s.db.group_requests().unwrap()[0].kind,
        GROUP_REQUEST_INVITATION
    );
    let mut friend = s.login(333, "friend");
    let incoming = s.send(&mut friend, request("CMD_GET_CLAN_PENDING_LIST"));
    let entry = incoming.list("pending_info_list").expect("list")[0].clone();
    assert_eq!(entry.text("type"), Some("INVITE"));
    assert_eq!(
        entry
            .record("appliciant_user_id")
            .and_then(|u| u.num("pid")),
        Some(111)
    );
    // Declined, by sending the entry back the way it was listed.
    let mut reject = request("CMD_REJECT_CLAN_REQUEST");
    reject.set_list("request_list", vec![entry]);
    assert_eq!(s.send(&mut friend, reject).text("result"), Some("NOERR"));
    assert!(s.db.group_requests().unwrap().is_empty());

    // A member leaves; the owner leaving ends the clan.
    assert_eq!(
        s.send(&mut applicant, with_num("CMD_LEAVE_CLAN", "owner_pid", 111))
            .text("result"),
        Some("NOERR")
    );
    assert_eq!(s.db.group_members(1).unwrap(), vec![111]);
    assert_eq!(
        s.send(&mut owner, with_num("CMD_LEAVE_CLAN", "owner_pid", 111))
            .text("result"),
        Some("NOERR")
    );
    assert!(s.db.group_members(1).unwrap().is_empty());
    let mut info = request("CMD_GET_CLAN_INFO");
    info.set_record("owner_id", user(111));
    let gone = s.send(&mut friend, info);
    assert_eq!(
        gone.text("result"),
        Some("NOERR"),
        "a co-op room's entry abandons the room on anything else"
    );
    assert!(gone.record("clan_info").is_none(), "no clan is described");
}

#[test]
fn a_refusal_reaches_the_asker_under_its_own_command() {
    let mut s = Server::new();
    let mut owner = s.login(411, "owner");
    let mut other = s.login(422, "other");

    assert_eq!(
        s.send(&mut other, with_num("CMD_ENTRY_CLAN", "target_pid", 411))
            .text("result"),
        Some("ERR_NOT_EXISTS"),
        "nobody owns a clan yet",
    );
    let mut create = request("CMD_CREATE_CLAN");
    create.set_text("clan_name", "Lions");
    s.send(&mut owner, create.clone());
    assert_eq!(
        s.send(&mut other, create).text("result"),
        Some("ERR_ALREADYEXISTS")
    );
    assert_eq!(
        s.send(
            &mut other,
            with_num("CMD_EXPEL_CLAN_MEMBER", "target_pid", 411)
        )
        .text("result"),
        Some("ERR_NOTCLANMEMBER"),
    );
    // A second clan for the same player is the client's own "joined clans is
    // full".
    let mut again = request("CMD_CREATE_CLAN");
    again.set_text("clan_name", "Cubs");
    assert_eq!(
        s.send(&mut owner, again).text("result"),
        Some("ERR_SELF_JOIN_CLAN_FULL")
    );
    // A settings read for a player in no clan.
    assert_eq!(
        s.send(&mut other, request("CMD_GET_CLAN_SETTINGS"))
            .text("result"),
        Some("ERR_NOTCLANMEMBER")
    );
}

#[test]
fn a_summary_list_names_only_owners_who_have_a_clan() {
    let mut s = Server::new();
    let mut owner = s.login(511, "owner");
    let mut other = s.login(522, "other");
    let mut create = request("CMD_CREATE_CLAN");
    create.set_text("clan_name", "Eagles");
    s.send(&mut owner, create);

    let mut ask = request("CMD_GET_CLAN_SIMPLE_INFO_LIST");
    ask.set_num_array("owner_pid_list", &[522, 511]);
    let reply = s.send(&mut other, ask);
    assert_eq!(reply.num("clan_simple_info_list_num"), Some(1));
    let entry = &reply.list("clan_simple_info_list").expect("list")[0];
    assert_eq!(entry.text("clan_name"), Some("Eagles"));
    assert_eq!(
        entry
            .record("owner_info")
            .and_then(|o| o.record("user_id"))
            .and_then(|u| u.num("pid")),
        Some(511)
    );
}
