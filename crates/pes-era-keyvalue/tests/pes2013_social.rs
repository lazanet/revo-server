//! PES 2013's friend list with its requests, match rejects and short mail, through the real lobby service and a real World, with the
//! World's events written to SQLite.
//!
//! Every request is an encrypted frame the service parses for its own
//! connection; every reply is what the service renders for the connection a
//! World message is addressed to, stamped with that connection's own request
//! number, decrypted again the way the client reads it.

use std::collections::HashMap;

use pes_era_keyvalue::envelope::{self, ENVELOPE_ID};
use pes_era_keyvalue::menu::{LobbyProfile, MenuHandler};
use pes_era_keyvalue::Context;
use pes_proto::{KvMessage, LoginCipher, Packet, Title};
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Effect, Event};
use pes_world::ids::{LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, ConnId, LobbyConfig, World};

struct Server {
    world: World,
    services: HashMap<ConnId, LobbyProfile>,
    parked: HashMap<ConnId, Parked>,
    events: Vec<Event>,
    rqid: i64,
}

enum Field<'a> {
    Text(&'a str, &'a str),
    Num(&'a str, i64),
}
use Field::{Num, Text};

impl Server {
    fn new() -> Self {
        let world = World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby".into(),
            capacity: 10,
            max_rooms: 4,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes2013,
        }]);
        Self {
            world,
            services: HashMap::new(),
            parked: HashMap::new(),
            events: Vec::new(),
            rqid: 0,
        }
    }

    /// Account `n`, profile `n` named `p<n>`, logged in and selected.
    fn seat(&mut self, n: u32) -> ConnId {
        let conn = ConnId(n as u64);
        self.services.insert(
            conn,
            LobbyProfile::menu_and_rooms(Title::Pes2013, MenuHandler::default()),
        );
        self.parked.insert(conn, Parked::new());
        self.world.apply(Command::Connected {
            conn,
            title: Title::Pes2013,
        });
        self.world.apply(Command::Authenticated {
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
        self.world.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(n as i32),
        });
        conn
    }

    fn send(
        &mut self,
        conn: ConnId,
        command: &str,
        fields: &[Field],
    ) -> HashMap<ConnId, Vec<KvMessage>> {
        self.rqid += 1;
        let cipher = LoginCipher::pes2013().unwrap();
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, self.rqid)
            .set_text(envelope::MSG, command)
            .set_text(envelope::SVRTYPE, Context::Lobby.svrtype());
        for f in fields {
            match f {
                Text(k, v) => m.set_text(k, v),
                Num(k, v) => m.set_num(k, *v),
            };
        }
        let packet = Packet::new(
            ENVELOPE_ID,
            self.rqid as u32,
            envelope::encode_body(&cipher, &m).unwrap(),
        );
        let service = &self.services[&conn];
        if let Some(park) = service.park(&packet) {
            self.parked
                .get_mut(&conn)
                .unwrap()
                .park(&park.command, park.correlation);
        }
        let mut out = PacketBuf::new();
        assert!(
            !service.handle_directly(&packet, &mut out),
            "{command} is answered by the World, not locally"
        );
        let Parsed::Command(routed) = service.parse(conn, &packet) else {
            panic!("{command} was not routed")
        };
        let outcome = self.world.apply(routed);
        self.events.extend(outcome.events.iter().cloned());

        let mut replies: HashMap<ConnId, Vec<KvMessage>> = HashMap::new();
        for effect in &outcome.effects {
            let (targets, message) = match effect {
                Effect::Send { conn, message } => (vec![*conn], message),
                Effect::Broadcast { conns, message } => (conns.clone(), message),
                Effect::Disconnect { .. } => continue,
            };
            for target in targets {
                let service = &self.services[&target];
                let correlation = service.correlation(&self.parked[&target], message);
                let mut out = PacketBuf::new();
                service.render_for(target, correlation, message, &mut out);
                for (id, body) in out.iter() {
                    assert_eq!(id, ENVELOPE_ID, "short replies, one frame each");
                    replies
                        .entry(target)
                        .or_default()
                        .push(envelope::decode_body(&cipher, body).unwrap());
                }
            }
        }
        replies
    }

    /// The reply `conn` got under `command`'s own name and number.
    fn ask(&mut self, conn: ConnId, command: &str, fields: &[Field]) -> KvMessage {
        let mut replies = self.send(conn, command, fields);
        let rqid = self.rqid;
        let mine: Vec<_> = replies
            .remove(&conn)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.command() == Some(command) && r.num(envelope::RQID) == Some(rqid))
            .collect();
        assert_eq!(
            mine.len(),
            1,
            "{command} is answered once, under its own number"
        );
        mine.into_iter().next().unwrap()
    }
}

fn states(list: &KvMessage) -> Vec<(i64, String)> {
    list.list("flist")
        .unwrap_or(&[])
        .iter()
        .map(|e| (e.num("pid").unwrap(), e.text("state").unwrap().to_string()))
        .collect()
}

#[test]
fn the_friend_list_carries_requests_in_both_directions_with_the_clients_states() {
    let mut s = Server::new();
    let (a, b, c) = (s.seat(1), s.seat(2), s.seat(3));

    // A asks B; B is told on the watch it registered, with a bare NOERR.
    let replies = s.send(
        a,
        "CMD_SEND_FRIENDREQ",
        &[Text("to_pid", "2"), Text("mes_body", "hi")],
    );
    let pushed = &replies[&b];
    assert!(
        pushed
            .iter()
            .any(|m| m.command() == Some("CMD_WATCH_FRIENDREQ")
                && m.text(envelope::RESULT) == Some("NOERR")),
        "{pushed:?}"
    );
    s.send(c, "CMD_SEND_FRIENDREQ", &[Text("to_pid", "1")]);

    let list = s.ask(a, "CMD_GET_FRIENDLIST", &[Num("target_pid", 1)]);
    assert_eq!(list.num("friend_num"), Some(2));
    assert_eq!(
        states(&list),
        vec![(2, "SentReq".into()), (3, "RecievedReq".into())]
    );
    assert_eq!(list.list("flist").unwrap()[0].text("name"), Some("p2"));

    // B accepts; both are told on the list watch, and the list has moved.
    let replies = s.send(b, "CMD_REPLY_FRIENDREQ", &[Text("answer", "YES")]);
    assert!(replies[&a]
        .iter()
        .any(|m| m.command() == Some("CMD_WATCH_FRIENDLIST")));
    let list = s.ask(a, "CMD_GET_FRIENDLIST", &[]);
    assert_eq!(
        states(&list),
        vec![(2, "Friend".into()), (3, "RecievedReq".into())]
    );
    assert!(s.events.contains(&Event::FriendAdded {
        a: UserId(2),
        b: UserId(1)
    }));
}

#[test]
fn a_match_reject_is_stored_listed_and_withdrawn() {
    let mut s = Server::new();
    let (a, _b) = (s.seat(1), s.seat(2));
    let set = s.ask(
        a,
        "CMD_SET_MATCHREJECTPID",
        &[Num("pid", 2), Text("is_reject", "YES")],
    );
    assert_eq!(set.text(envelope::RESULT), Some("NOERR"));
    let list = s.ask(a, "CMD_GET_MATCHREJECTLIST", &[]);
    assert_eq!(list.num("reject_list_num"), Some(1));
    let entry = &list.list("reject_list").unwrap()[0];
    assert_eq!(
        (entry.num("pid"), entry.text("pname")),
        (Some(2), Some("p2"))
    );

    s.ask(
        a,
        "CMD_SET_MATCHREJECTPID",
        &[Num("pid", 2), Text("is_reject", "NO")],
    );
    assert_eq!(
        s.ask(a, "CMD_GET_MATCHREJECTLIST", &[])
            .num("reject_list_num"),
        Some(0)
    );
}

#[test]
fn mail_goes_to_the_recipient_and_both_folders_list_it() {
    let mut s = Server::new();
    let (a, b) = (s.seat(1), s.seat(2));
    let replies = s.send(
        a,
        "CMD_SEND_SHORTMAIL",
        &[
            Num("to_pid", 2),
            Text("mes_subject", "Match?"),
            Text("mes_body", "now"),
        ],
    );
    let sent = replies[&a]
        .iter()
        .find(|m| m.command() == Some("CMD_SEND_SHORTMAIL"))
        .unwrap();
    assert_eq!(sent.text(envelope::RESULT), Some("NOERR"));
    let id = sent.num("smail_id").unwrap();
    assert!(
        replies[&b]
            .iter()
            .any(|m| m.command() == Some("CMD_WATCH_SHORTMAIL")),
        "pushed to the recipient"
    );

    // The sender's list, in the shape the client's parser reads.
    let outbox = s.ask(a, "CMD_GET_SENDSHORTMAILLIST", &[]);
    assert_eq!(outbox.num("smail_num"), Some(1));
    let entry = &outbox.list("smlist").unwrap()[0];
    assert_eq!(entry.num("smail_id"), Some(id));
    assert_eq!(entry.num("to_pid"), Some(2));
    assert_eq!(entry.text("to_name"), Some("p2"));
    assert_eq!(entry.text("mes_subject"), Some("Match?"));
    assert!(entry.num("date").is_some());

    let inbox = s.ask(b, "CMD_GET_SHORTMAILLIST", &[]);
    assert_eq!(
        inbox.list("smlist").unwrap()[0].text("from_name"),
        Some("p1")
    );
    let read = s.ask(b, "CMD_GET_SHORTMAIL", &[Num("smail_id", id)]);
    assert_eq!(read.text("mes_body"), Some("now"));

    s.ask(b, "CMD_DEL_SHORTMAIL", &[Num("smail_id", id)]);
    assert_eq!(
        s.ask(b, "CMD_GET_SHORTMAILLIST", &[]).num("smail_num"),
        Some(0)
    );
    assert_eq!(
        s.ask(a, "CMD_GET_SENDSHORTMAILLIST", &[]).num("smail_num"),
        Some(1),
        "the sender keeps its copy"
    );
}

#[test]
fn mail_to_nobody_is_refused_with_the_clients_own_token() {
    let mut s = Server::new();
    let a = s.seat(1);
    let reply = s.ask(
        a,
        "CMD_SEND_SHORTMAIL",
        &[Num("to_pid", 99), Text("mes_subject", "x")],
    );
    assert_eq!(reply.text(envelope::RESULT), Some("ERR_NOTFOUNDCLIENT"));
}

#[test]
fn every_change_lands_in_sqlite() {
    let mut s = Server::new();
    let (a, _b) = (s.seat(1), s.seat(2));
    s.send(
        a,
        "CMD_SET_MATCHREJECTPID",
        &[Num("pid", 2), Text("is_reject", "YES")],
    );
    s.send(
        a,
        "CMD_SEND_SHORTMAIL",
        &[
            Num("to_pid", 2),
            Text("mes_subject", "s"),
            Text("mes_body", "b"),
        ],
    );

    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            Event::ProfileCreated {
                profile: ProfileId(1),
                user: UserId(1),
                name: "p1".into(),
                slot: 0,
            },
            Event::ProfileCreated {
                profile: ProfileId(2),
                user: UserId(2),
                name: "p2".into(),
                slot: 0,
            },
        ],
    )
    .unwrap();
    db.apply(2, &s.events).unwrap();
    assert_eq!(
        db.all_match_rejects().unwrap(),
        vec![(1, 2, pes_world::model::RejectList::Match)]
    );
    let mail = db.all_mail().unwrap();
    assert_eq!(mail.len(), 1);
    assert_eq!(
        (
            mail[0].from_name.as_str(),
            mail[0].to_name.as_str(),
            mail[0].subject.as_str()
        ),
        ("p1", "p2", "s")
    );
}

/// A friend request that cannot be made names why, with a result the client's
/// table for `CMD_SEND_FRIENDREQ` lists.
#[test]
fn a_request_already_waiting_is_refused_under_the_clients_own_name() {
    let mut s = Server::new();
    let (a, b) = (s.seat(1), s.seat(2));
    s.send(a, "CMD_SEND_FRIENDREQ", &[Text("to_pid", "2")]);
    for (from, to) in [(a, "2"), (b, "1")] {
        let replies = s.send(from, "CMD_SEND_FRIENDREQ", &[Text("to_pid", to)]);
        let refusal = replies[&from]
            .iter()
            .find(|m| m.command() == Some("CMD_SEND_FRIENDREQ"))
            .unwrap_or_else(|| panic!("{replies:?}"));
        assert_eq!(
            refusal.text(envelope::RESULT),
            Some("ERR_FRIEND_PERMISSION_WAITING_STATE")
        );
    }
}
