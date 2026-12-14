//! PES 2013 communities through the whole lobby chain, a real World and SQLite.
//!
//! Each request is encoded the way the client sends it, routed by the service,
//! applied to the World, and the reply rendered back for the connection that
//! asked under the `rqid` it asked with, then decoded again. Every event goes
//! to an SQLite store.

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::Effect;
use pes_world::ids::{ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, World};

struct Server {
    service: LobbyProfile,
    world: World,
    db: SqliteStorage,
    seq: u64,
}

struct Client {
    conn: ConnId,
    parked: Parked,
    rqid: i64,
}

impl Server {
    fn new() -> Self {
        Self {
            service: LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default()),
            world: World::new([]),
            db: SqliteStorage::in_memory().unwrap(),
            seq: 0,
        }
    }

    fn apply(&mut self, command: Command) -> pes_world::Outcome {
        let outcome = self.world.apply(command);
        if !outcome.events.is_empty() {
            self.seq += 1;
            self.db.apply(self.seq, &outcome.events).expect("stored");
        }
        outcome
    }

    fn seat(&mut self, n: u32) -> Client {
        let conn = ConnId(u64::from(n));
        self.apply(Command::Connected {
            conn,
            title: Title::Pes2013,
        });
        self.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(n),
                display_name: Name::new(format!("user{n}")),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(
                ProfileId(n as i32),
                UserId(n),
                Name::new(format!("p{n}")),
            )],
        });
        self.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(n as i32),
        });
        Client {
            conn,
            parked: Parked::new(),
            rqid: 0,
        }
    }

    fn send(
        &mut self,
        client: &mut Client,
        command: &str,
        texts: &[(&str, &str)],
        nums: &[(&str, i64)],
    ) -> KvMessage {
        self.send_with(client, command, |m| {
            for (k, v) in texts {
                m.set_text(k, v);
            }
            for (k, v) in nums {
                m.set_num(k, *v);
            }
        })
    }

    fn send_with(
        &mut self,
        client: &mut Client,
        command: &str,
        fields: impl FnOnce(&mut KvMessage),
    ) -> KvMessage {
        let cipher = LoginCipher::pes2013().unwrap();
        client.rqid += 1;
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, client.rqid);
        m.set_text(envelope::MSG, command);
        m.set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        fields(&mut m);
        let packet = Packet::new(
            ENVELOPE_ID,
            client.rqid as u32,
            envelope::encode_body(&cipher, &m).unwrap(),
        );
        client.parked.park(command, client.rqid);
        let mut direct = PacketBuf::new();
        assert!(
            !self.service.handle_directly(&packet, &mut direct),
            "{command} was answered without the World"
        );
        let routed = match self.service.parse(client.conn, &packet) {
            Parsed::Command(c) => c,
            other => panic!("{command} was not routed: {other:?}"),
        };
        let mut outcome = self.apply(routed);
        if let Some(extra) = self.service.side_effect(client.conn, &packet) {
            let more = self.apply(extra);
            outcome.effects.extend(more.effects);
        }
        let mut replies = Vec::new();
        for effect in &outcome.effects {
            let Effect::Send { conn, message } = effect else {
                continue;
            };
            if *conn != client.conn {
                continue;
            }
            let correlation = self.service.correlation(&client.parked, message);
            let mut out = PacketBuf::new();
            self.service
                .render_for(*conn, correlation, message, &mut out);
            replies.extend(decode(&out));
        }
        let mut answers: Vec<_> = replies
            .into_iter()
            .filter(|r| r.command() == Some(command))
            .collect();
        assert_eq!(answers.len(), 1, "{command}: {answers:?}");
        let reply = answers.remove(0);
        assert_eq!(
            reply.num(envelope::RQID),
            Some(client.rqid),
            "{command} under another rqid"
        );
        reply
    }
}

/// Every frame a render produced, split replies put back together.
fn decode(out: &PacketBuf) -> Vec<KvMessage> {
    let cipher = LoginCipher::pes2013().unwrap();
    let mut messages = Vec::new();
    let mut pieces: Vec<u8> = Vec::new();
    for (id, body) in out.iter() {
        match envelope::Chunk::of(id) {
            None => messages.push(envelope::decode_body(&cipher, body).expect("decodes")),
            Some(kind) => {
                let plain = envelope::decrypt_body(&cipher, body).expect("decrypts");
                let (slice, _) = envelope::chunk_slice(kind, &plain).expect("parses");
                pieces.extend_from_slice(slice);
                if kind == envelope::Chunk::Last {
                    let text = String::from_utf8_lossy(&pieces)
                        .trim_end_matches('\0')
                        .to_string();
                    messages.push(KvMessage::parse_payload(&text));
                    pieces.clear();
                }
            }
        }
    }
    messages
}

#[test]
fn a_community_is_created_found_joined_listed_and_left() {
    let mut s = Server::new();
    let mut owner = s.seat(1);
    let mut joiner = s.seat(2);

    let created = s.send(
        &mut owner,
        "CMD_CREATE_COMMU",
        &[
            ("commu_name", "House"),
            ("commu_description", "weekday nights"),
            ("commu_card_open_level", "MEMBER_ALL"),
        ],
        &[],
    );
    assert_eq!(created.text("result"), Some("NOERR"));
    assert_eq!(s.db.group_name(1).unwrap().as_deref(), Some("House"));
    assert_eq!(s.db.all_groups().unwrap()[0].comment, "weekday nights");

    let found = s.send(
        &mut joiner,
        "CMD_SEARCH_COMMU",
        &[("keyword", "hou")],
        &[("index", 0)],
    );
    assert_eq!(found.num("commu_list_num"), Some(1));
    assert_eq!(found.num("total_found_num"), Some(1));
    let record = &found.list("commu_list").expect("commu_list")[0];
    assert_eq!(record.num("commu_id"), Some(1));
    assert_eq!(record.text("commu_name"), Some("House"));
    // Values the client checks against its own tables.
    assert_eq!(record.text("commu_type"), Some("OWNER_COMMU"));
    // An owner community starts in the bottom division of the standings.
    assert_eq!(record.text("commu_division"), Some("DIVISION_5"));
    assert_eq!(record.text("lang"), Some("ANY"));
    assert_eq!(record.text("commu_card_open_level"), Some("MEMBER_ALL"));

    assert_eq!(
        s.send(
            &mut joiner,
            "CMD_JOIN_COMMU",
            &[("password", "")],
            &[("commu_id", 1)]
        )
        .text("result"),
        Some("NOERR")
    );
    assert_eq!(s.db.group_members(1).unwrap().len(), 2);

    let info = s.send(&mut joiner, "CMD_GET_COMMU_INFO", &[], &[("commu_id", 1)]);
    let record = &info.list("commu_info").expect("a one-element list")[0];
    assert_eq!(record.num("member_num"), Some(2));
    assert_eq!(record.num("login_member_num"), Some(2));
    assert_eq!(record.num("owner_pid"), Some(1));
    assert_eq!(record.text("owner_name"), Some("p1"));
    assert_eq!(record.text("commu_description"), Some("weekday nights"));

    let members = s.send(
        &mut owner,
        "CMD_GET_COMMU_MEMBERLIST",
        &[],
        &[("commu_id", 1), ("index", 0)],
    );
    assert_eq!(members.num("member_list_num"), Some(2));
    let list = members.list("member_list").expect("member_list");
    assert_eq!(
        list.iter().filter_map(|m| m.num("pid")).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(list
        .iter()
        .all(|m| m.text("is_login") == Some("YES")
            && m.text("contribution_prize") == Some("NO_LEVEL")));

    let joined = s.send(&mut joiner, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    assert_eq!(joined.num("commu_num"), Some(1));
    assert_eq!(
        joined.list("clist").expect("clist")[0].num("commu_id"),
        Some(1)
    );

    assert_eq!(
        s.send(&mut joiner, "CMD_WITHDRAW_COMMU", &[], &[("commu_id", 1)])
            .text("result"),
        Some("NOERR")
    );
    assert_eq!(s.db.group_members(1).unwrap(), vec![1]);
    assert_eq!(
        s.send(&mut joiner, "CMD_GET_JOINEDCOMMULIST", &[], &[])
            .num("commu_num"),
        Some(0)
    );
}

#[test]
fn refusals_carry_the_clients_own_names() {
    let mut s = Server::new();
    let mut owner = s.seat(11);
    let mut other = s.seat(12);

    assert_eq!(
        s.send(&mut other, "CMD_GET_COMMU_INFO", &[], &[("commu_id", 99)])
            .text("result"),
        Some("ERR_COMMUNOTEXIST"),
    );
    assert_eq!(
        s.send(&mut other, "CMD_JOIN_COMMU", &[], &[("commu_id", 99)])
            .text("result"),
        Some("ERR_COMMUNOTEXIST"),
    );
    s.send(
        &mut owner,
        "CMD_CREATE_COMMU",
        &[("commu_name", "Club")],
        &[],
    );
    assert_eq!(
        s.send(
            &mut other,
            "CMD_CREATE_COMMU",
            &[("commu_name", "club")],
            &[]
        )
        .text("result"),
        Some("ERR_ALREADYEXISTS"),
    );
    // A second community for the same player.
    assert_eq!(
        s.send(
            &mut owner,
            "CMD_CREATE_COMMU",
            &[("commu_name", "Other")],
            &[]
        )
        .text("result"),
        Some("ERR_TOOMANYCOMMU"),
    );
    assert_eq!(
        s.send(&mut other, "CMD_DEL_COMMU", &[], &[]).text("result"),
        Some("ERR_NOTCOMMUOWNER"),
    );
}

// The home city's Open Community: chosen once, kept, and reported back.

use pes_era_keyvalue::pes2013_commu::{DEFAULT_COMMU_BASE, DEFAULT_COMMU_KEY};
use pes_era_keyvalue::player_settings::PlayerSettings;

impl Server {
    /// A server whose player records are `settings`, as `pes-server` builds
    /// one after seeding them from the database.
    fn with_settings(settings: PlayerSettings, db: SqliteStorage) -> Self {
        Self {
            service: LobbyProfile::menu_and_rooms(
                Title::Pes2013,
                MenuHandler::default().with_player_settings(settings),
            ),
            world: World::new([]),
            db,
            seq: 0,
        }
    }

    /// Seat a player and render the World's answer to the selection, which
    /// is how the lobby chain learns whose connection this is.
    fn seat_selected(&mut self, n: u32) -> Client {
        let client = self.seat(n);
        let selected = Command::SelectProfile {
            conn: client.conn,
            profile: ProfileId(n as i32),
        };
        for effect in self.apply(selected).effects {
            if let Effect::Send { conn, message } = effect {
                self.service
                    .render_for(conn, 0, &message, &mut PacketBuf::new());
            }
        }
        client
    }

    /// A request the lobby answers itself, as the runtime handles one: the
    /// reply straight back, and whatever it asks the World to keep.
    fn send_direct(
        &mut self,
        client: &mut Client,
        command: &str,
        nums: &[(&str, i64)],
    ) -> KvMessage {
        let cipher = LoginCipher::pes2013().unwrap();
        client.rqid += 1;
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, client.rqid);
        m.set_text(envelope::MSG, command);
        m.set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        for (k, v) in nums {
            m.set_num(k, *v);
        }
        let packet = Packet::new(
            ENVELOPE_ID,
            client.rqid as u32,
            envelope::encode_body(&cipher, &m).unwrap(),
        );
        let mut direct = PacketBuf::new();
        assert!(
            self.service.handle_directly(&packet, &mut direct),
            "{command} was not answered directly"
        );
        if let Some(extra) = self.service.side_effect(client.conn, &packet) {
            self.apply(extra);
        }
        let mut replies = decode(&direct);
        assert_eq!(replies.len(), 1, "{command}: {replies:?}");
        replies.remove(0)
    }
}

#[test]
fn a_home_city_is_chosen_once_and_reported_at_every_login() {
    let mut s = Server::with_settings(
        PlayerSettings::default(),
        SqliteStorage::in_memory().unwrap(),
    );
    let mut player = s.seat_selected(31);

    // A first login: no community at all, which is what makes the client
    // offer the home-city choice.
    assert_eq!(
        s.send(&mut player, "CMD_GET_JOINEDCOMMULIST", &[], &[])
            .num("commu_num"),
        Some(0)
    );
    let chosen = s.send_direct(&mut player, "CMD_SET_DEFAULT_COMMU", &[("city_id", 1)]);
    assert_eq!(chosen.text("result"), Some("NOERR"));
    let stored = s.db.all_profile_data().unwrap();
    assert!(
        stored
            .iter()
            .any(|r| r.profile == 31 && r.key == DEFAULT_COMMU_KEY),
        "{stored:?}"
    );

    let joined = s.send(&mut player, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    assert_eq!(joined.num("commu_num"), Some(1));
    let city = &joined.list("clist").expect("clist")[0];
    assert_eq!(
        city.text("commu_type"),
        Some("DEFAULT_COMMU"),
        "the value the client looks for"
    );
    assert_eq!(city.num("commu_id"), Some(DEFAULT_COMMU_BASE + 1));
    assert_eq!(city.num("member_num"), Some(1));
    // Values the client checks against its own tables.
    assert_eq!(city.text("commu_division"), Some("DIVISION_NO"));
    assert_eq!(city.text("lang"), Some("ANY"));
    assert_eq!(city.text("commu_card_open_level"), Some("MEMBER_ALL"));

    // An owned community comes after the city's.
    s.send(
        &mut player,
        "CMD_CREATE_COMMU",
        &[("commu_name", "Mine")],
        &[],
    );
    let joined = s.send(&mut player, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    let types: Vec<_> = joined
        .list("clist")
        .unwrap()
        .iter()
        .map(|c| c.text("commu_type").unwrap().to_string())
        .collect();
    assert_eq!(types, ["DEFAULT_COMMU", "OWNER_COMMU"]);

    let info = s.send_direct(
        &mut player,
        "CMD_GET_COMMU_INFO",
        &[("commu_id", DEFAULT_COMMU_BASE + 1)],
    );
    assert_eq!(
        info.list("commu_info").expect("commu_info")[0].text("commu_type"),
        Some("DEFAULT_COMMU")
    );
    let members = s.send_direct(
        &mut player,
        "CMD_GET_COMMU_MEMBERLIST",
        &[("commu_id", DEFAULT_COMMU_BASE + 1), ("index", 0)],
    );
    let list = members.list("member_list").expect("member_list");
    assert_eq!(list[0].num("pid"), Some(31));
    assert_eq!(list[0].text("name"), Some("p31"));
    assert_eq!(list[0].text("is_login"), Some("YES"));
    // Nobody leaves a home city's community, and asking must not reach the
    // World, where leaving would take the player out of the one they own.
    let left = s.send_direct(
        &mut player,
        "CMD_WITHDRAW_COMMU",
        &[("commu_id", DEFAULT_COMMU_BASE + 1)],
    );
    assert_eq!(left.text("result"), Some("ERR_DEFAULTCOMMUNITY"));
    assert_eq!(s.db.group_members(1).unwrap(), vec![31]);

    // A new process, seeded from the database the way `pes-server` seeds one.
    let restored = PlayerSettings::default();
    restored.restore(
        s.db.all_profile_data()
            .unwrap()
            .into_iter()
            .map(|r| (r.profile, r.key, r.fields)),
    );
    let mut again = Server::with_settings(restored, SqliteStorage::in_memory().unwrap());
    let mut back = again.seat_selected(31);
    let joined = again.send(&mut back, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    assert_eq!(joined.num("commu_num"), Some(1));
    assert_eq!(
        joined.list("clist").unwrap()[0].text("commu_type"),
        Some("DEFAULT_COMMU")
    );
}

/// A player's community card: the community of the first listed player who
/// has one, a World group before a home city, and the client's own refusal
/// for a player with neither.
#[test]
fn a_community_card_shows_the_players_community() {
    let mut s = Server::with_settings(
        PlayerSettings::default(),
        SqliteStorage::in_memory().unwrap(),
    );
    let mut owner = s.seat_selected(41);
    let mut viewer = s.seat_selected(42);
    let mut drifter = s.seat_selected(43);
    s.send(
        &mut owner,
        "CMD_CREATE_COMMU",
        &[("commu_name", "Harbour"), ("commu_description", "sundays")],
        &[],
    );

    let card = s.send_with(&mut viewer, "CMD_GET_COMMU_CARD", |m| {
        m.set_num_array("plist", &[43, 41]);
    });
    assert_eq!(card.text("result"), Some("NOERR"));
    assert_eq!(
        (card.num("pid"), card.text("pname"), card.num("xuid")),
        (Some(41), Some("p41"), Some(0))
    );
    let community = card.record("commu_info").expect("commu_info is a record");
    assert_eq!(community.text("commu_name"), Some("Harbour"));
    assert_eq!(community.text("commu_description"), Some("sundays"));
    assert_eq!(community.num("member_num"), Some(1));
    assert_eq!(community.text("lang"), Some("ANY"));

    let none = s.send_with(&mut viewer, "CMD_GET_COMMU_CARD", |m| {
        m.set_num_array("plist", &[43]);
    });
    assert_eq!(none.text("result"), Some("ERR_DATANOTFOUND"));

    s.send_direct(&mut drifter, "CMD_SET_DEFAULT_COMMU", &[("city_id", 7)]);
    let city = s.send_with(&mut viewer, "CMD_GET_COMMU_CARD", |m| {
        m.set_num_array("plist", &[43]);
    });
    assert_eq!(
        city.record("commu_info").and_then(|c| c.num("commu_id")),
        Some(DEFAULT_COMMU_BASE + 7)
    );
    assert_eq!(city.text("pname"), Some("p43"));
}

/// The card is asked for only after a match, to recommend the other players'
/// communities, and the client shows whatever it gets: a community the asker
/// is already in is never the answer, a World group or a home city alike.
#[test]
fn a_community_card_never_recommends_the_askers_own_community() {
    let mut s = Server::with_settings(
        PlayerSettings::default(),
        SqliteStorage::in_memory().unwrap(),
    );
    let mut owner = s.seat_selected(51);
    let mut member = s.seat_selected(52);
    let mut outsider = s.seat_selected(53);
    s.send(
        &mut owner,
        "CMD_CREATE_COMMU",
        &[("commu_name", "Quay")],
        &[],
    );
    assert_eq!(
        s.send(
            &mut member,
            "CMD_JOIN_COMMU",
            &[("password", "")],
            &[("commu_id", 1)]
        )
        .text("result"),
        Some("NOERR")
    );
    let card = |s: &mut Server, who: &mut Client, plist: &[i64]| {
        s.send_with(who, "CMD_GET_COMMU_CARD", |m| {
            m.set_num_array("plist", plist);
        })
    };

    // Both members after a match together: nothing to recommend either way.
    assert_eq!(
        card(&mut s, &mut member, &[51]).text("result"),
        Some("ERR_DATANOTFOUND")
    );
    assert_eq!(
        card(&mut s, &mut owner, &[52]).text("result"),
        Some("ERR_DATANOTFOUND")
    );
    // Someone outside it is still offered it.
    let offered = card(&mut s, &mut outsider, &[51]);
    assert_eq!(offered.text("result"), Some("NOERR"));
    assert_eq!(
        offered
            .record("commu_info")
            .and_then(|c| c.text("commu_name")),
        Some("Quay")
    );
    // A listed player whose group the asker shares is passed over for the next.
    s.send_direct(&mut outsider, "CMD_SET_DEFAULT_COMMU", &[("city_id", 4)]);
    let next = card(&mut s, &mut member, &[51, 53]);
    assert_eq!(next.num("pid"), Some(53));
    assert_eq!(
        next.record("commu_info").and_then(|c| c.num("commu_id")),
        Some(DEFAULT_COMMU_BASE + 4)
    );

    // A home city the asker shares is not recommended either.
    s.send_direct(&mut member, "CMD_SET_DEFAULT_COMMU", &[("city_id", 4)]);
    assert_eq!(
        card(&mut s, &mut member, &[51, 53]).text("result"),
        Some("ERR_DATANOTFOUND")
    );
}

/// A home city's members are named, by the name a player was selected under
/// in the lobby (by slot, `LobbyProfileSelected`), even when the name kept
/// with the city is empty, as older records hold it; and the asker's own
/// empty name is kept again.
#[test]
fn a_home_citys_members_are_named_when_their_kept_name_is_empty() {
    let kept = PlayerSettings::default();
    for player in [41, 42] {
        kept.restore([(
            player,
            DEFAULT_COMMU_KEY.to_string(),
            pes_era_keyvalue::player_settings::fields(&[
                ("city_id", "2".to_string()),
                ("name", String::new()),
            ]),
        )]);
    }
    let mut s = Server::with_settings(kept, SqliteStorage::in_memory().unwrap());
    let seat_by_slot = |s: &mut Server, n: u32| {
        let conn = ConnId(u64::from(n));
        s.apply(Command::Connected {
            conn,
            title: Title::Pes2013,
        });
        s.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(n),
                display_name: Name::new(format!("user{n}")),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(
                ProfileId(n as i32),
                UserId(n),
                Name::new(format!("p{n}")),
            )],
        });
        for effect in s
            .apply(Command::SelectProfileSlot { conn, slot: 0 })
            .effects
        {
            if let Effect::Send { conn, message } = effect {
                assert!(matches!(
                    message,
                    pes_world::command::Message::LobbyProfileSelected(_)
                ));
                s.service
                    .render_for(conn, 0, &message, &mut PacketBuf::new());
            }
        }
        Client {
            conn,
            parked: Parked::new(),
            rqid: 0,
        }
    };
    let mut first = seat_by_slot(&mut s, 41);
    let mut second = seat_by_slot(&mut s, 42);

    let city = DEFAULT_COMMU_BASE + 2;
    let members = s.send_direct(
        &mut first,
        "CMD_GET_COMMU_MEMBERLIST",
        &[("commu_id", city), ("index", 0)],
    );
    let names: Vec<(i64, String)> = members
        .list("member_list")
        .expect("member_list")
        .iter()
        .map(|m| (m.num("pid").unwrap(), m.text("name").unwrap().to_string()))
        .collect();
    assert_eq!(names, [(41, "p41".to_string()), (42, "p42".to_string())]);

    // The community home's rankings (the match rank here, the contribution
    // ranking through the standings) read the same members.
    let ranked = s.send_direct(
        &mut second,
        "CMD_GET_COMMU_MATCH_RANK",
        &[("commu_id", city), ("start_index", 0)],
    );
    let ranked: Vec<String> = ranked
        .list("rank_list")
        .expect("rank_list")
        .iter()
        .map(|m| m.text("name").unwrap().to_string())
        .collect();
    assert_eq!(ranked, ["p41", "p42"]);

    // Both askers' names are now kept with their city, for after a restart.
    let stored = s.db.all_profile_data().unwrap();
    for (player, name) in [(41, "p41"), (42, "p42")] {
        let record = stored
            .iter()
            .find(|r| r.profile == player && r.key == DEFAULT_COMMU_KEY)
            .expect("kept again");
        assert!(
            record.fields.iter().any(|(k, v)| k == "name" && v == name),
            "{record:?}"
        );
    }
}

/// RT/R2 on the match screen switches the current community among the ones
/// the player is in. A switch to one it is not in is refused under the
/// client's own name and leaves the current community where it was.
#[test]
fn switching_communities_is_refused_for_one_the_player_is_not_in() {
    let mut s = Server::with_settings(
        PlayerSettings::default(),
        SqliteStorage::in_memory().unwrap(),
    );
    let mut owner = s.seat_selected(91);
    let mut outsider = s.seat_selected(92);
    s.send(
        &mut owner,
        "CMD_CREATE_COMMU",
        &[("commu_name", "Mine")],
        &[],
    );
    let mine = s
        .send(&mut owner, "CMD_GET_JOINEDCOMMULIST", &[], &[])
        .list("clist")
        .unwrap()[0]
        .num("commu_id")
        .unwrap();
    s.send_direct(&mut owner, "CMD_SET_DEFAULT_COMMU", &[("city_id", 4)]);
    let city = DEFAULT_COMMU_BASE + 4;
    s.send(&mut owner, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    s.send(&mut outsider, "CMD_GET_JOINEDCOMMULIST", &[], &[]);

    // The test's one shared chain learns whose request it is answering from
    // the last request routed to the World; a connection's own chain, as the
    // server runs, needs no such nudge.
    let as_player = |s: &mut Server, c: &mut Client| {
        s.send(c, "CMD_GET_COMMU_INFO", &[], &[("commu_id", 1)]);
    };
    let current = |s: &mut Server, c: &mut Client| {
        as_player(s, c);
        let r = s.send_direct(c, "CMD_GET_MYCOMMUINFO", &[]);
        r.list("commu_info").map(|l| l[0].num("commu_id").unwrap())
    };
    // Round the ring: city, community, city.
    for id in [city, mine, city] {
        as_player(&mut s, &mut owner);
        let set = s.send_direct(&mut owner, "CMD_SET_CURRENT_COMMU", &[("commu_id", id)]);
        assert_eq!(set.text("result"), Some("NOERR"), "{id}");
        assert_eq!(current(&mut s, &mut owner), Some(id));
    }
    // The outsider is in neither: refused, and still in none.
    for id in [mine, city] {
        as_player(&mut s, &mut outsider);
        let set = s.send_direct(&mut outsider, "CMD_SET_CURRENT_COMMU", &[("commu_id", id)]);
        assert_eq!(set.text("result"), Some("ERR_NOTJOINEDCOMMU"), "{id}");
    }
    assert_eq!(current(&mut s, &mut outsider), None);
    // A refused switch keeps the one the owner had.
    let set = s.send_direct(&mut owner, "CMD_SET_CURRENT_COMMU", &[("commu_id", 4_242)]);
    assert_eq!(set.text("result"), Some("ERR_NOTJOINEDCOMMU"));
    assert_eq!(current(&mut s, &mut owner), Some(city));
    // Joining one makes it a valid target without another joined list.
    s.send(&mut outsider, "CMD_JOIN_COMMU", &[], &[("commu_id", mine)]);
    as_player(&mut s, &mut outsider);
    let set = s.send_direct(
        &mut outsider,
        "CMD_SET_CURRENT_COMMU",
        &[("commu_id", mine)],
    );
    assert_eq!(set.text("result"), Some("NOERR"));
    // And leaving takes it away again.
    s.send(
        &mut outsider,
        "CMD_WITHDRAW_COMMU",
        &[],
        &[("commu_id", mine)],
    );
    as_player(&mut s, &mut outsider);
    let set = s.send_direct(
        &mut outsider,
        "CMD_SET_CURRENT_COMMU",
        &[("commu_id", mine)],
    );
    assert_eq!(set.text("result"), Some("ERR_NOTJOINEDCOMMU"));
}

/// Picking a city again moves the home community; two players opening the
/// same city each keep their own record, so there is no shared row to clash
/// on.
#[test]
fn picking_a_city_moves_the_home_community_and_two_players_can_share_one() {
    let mut s = Server::with_settings(
        PlayerSettings::default(),
        SqliteStorage::in_memory().unwrap(),
    );
    let mut a = s.seat_selected(61);
    let mut b = s.seat_selected(62);
    s.send_direct(&mut a, "CMD_SET_DEFAULT_COMMU", &[("city_id", 1)]);
    s.send_direct(&mut b, "CMD_SET_DEFAULT_COMMU", &[("city_id", 1)]);
    let joined = s.send(&mut a, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    assert_eq!(joined.list("clist").unwrap()[0].num("member_num"), Some(2));

    s.send_direct(&mut a, "CMD_SET_DEFAULT_COMMU", &[("city_id", 2)]);
    let joined = s.send(&mut a, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    assert_eq!(joined.num("commu_num"), Some(1), "moved, not added");
    let city = &joined.list("clist").unwrap()[0];
    assert_eq!(city.num("commu_id"), Some(DEFAULT_COMMU_BASE + 2));
    assert_eq!(city.num("member_num"), Some(1));
    // The city it left lost a resident; the other player's record is whole.
    let old = s.send(&mut b, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    let old = &old.list("clist").unwrap()[0];
    assert_eq!(old.num("commu_id"), Some(DEFAULT_COMMU_BASE + 1));
    assert_eq!(old.num("member_num"), Some(1));
}

/// A player is in the home city plus one community. The client's limit is
/// three; the second community and the third are refused with its own
/// `ERR_TOOMANYCOMMU`, creating or joining.
#[test]
fn a_player_in_a_community_is_refused_another_by_creating_or_joining() {
    let mut s = Server::new();
    let mut a = s.seat(71);
    let mut b = s.seat(72);
    s.send(&mut a, "CMD_CREATE_COMMU", &[("commu_name", "One")], &[]);
    s.send(&mut b, "CMD_CREATE_COMMU", &[("commu_name", "Two")], &[]);
    let refused = s.send(&mut a, "CMD_JOIN_COMMU", &[], &[("commu_id", 2)]);
    assert_eq!(refused.text("result"), Some("ERR_TOOMANYCOMMU"));
    // Still in the first.
    let joined = s.send(&mut a, "CMD_GET_JOINEDCOMMULIST", &[], &[]);
    assert_eq!(joined.num("commu_num"), Some(1));
}

/// The owner cannot leave a community by withdrawing from it. The refusal is
/// a refusal, not an acceptance that leaves the community without an owner.
#[test]
fn the_owner_cannot_withdraw_from_their_own_community() {
    let mut s = Server::new();
    let mut owner = s.seat(81);
    let mut member = s.seat(82);
    s.send(
        &mut owner,
        "CMD_CREATE_COMMU",
        &[("commu_name", "Club")],
        &[],
    );
    s.send(&mut member, "CMD_JOIN_COMMU", &[], &[("commu_id", 1)]);
    let left = s.send(&mut owner, "CMD_WITHDRAW_COMMU", &[], &[("commu_id", 1)]);
    assert_eq!(
        left.text("result"),
        Some("ERR_COMMUNITY_PLAYERISCOMMUOWNER")
    );
    assert_eq!(s.db.group_members(1).unwrap().len(), 2);
}
