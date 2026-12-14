//! PES6 mail through the real World, on the packets the client's own code
//! builds and reads (`crate::mail`; READ from a dump of the running client).

use pes_era_fixedbinary::{ids, mail, Pes6Profile};
use pes_proto::Packet;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::{Command, Effect};
use pes_world::ids::{ConnId, LobbyId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{LobbyConfig, World};

fn world() -> World {
    World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }])
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(u64::from(n));
    w.apply(Command::Connected {
        conn,
        title: pes_proto::Title::Pes6,
    });
    w.apply(Command::Authenticated {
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
    w.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(n as i32),
    });
    w.apply(Command::JoinLobby {
        conn,
        lobby: LobbyId(1),
    });
    conn
}

/// Parse a packet as `conn` sent it, apply it, and render what reaches `conn`.
fn send(w: &mut World, conn: ConnId, id: u16, body: &[u8]) -> Vec<(u16, Vec<u8>)> {
    let profile = Pes6Profile::new();
    let packet = Packet::new(id, 1, body.to_vec());
    let Parsed::Command(command) = profile.parse(conn, &packet) else {
        panic!("{id:#06x} did not parse");
    };
    let mut out = PacketBuf::new();
    for command in std::iter::once(command).chain(profile.side_effect(conn, &packet)) {
        let outcome = w.apply(command);
        for effect in &outcome.effects {
            match effect {
                Effect::Send { conn: c, message } if *c == conn => {
                    profile.render(message, &mut out)
                }
                Effect::Broadcast { conns, message } if conns.contains(&conn) => {
                    profile.render(message, &mut out)
                }
                _ => {}
            }
        }
    }
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

/// A `0x4700` body as the client's sender writes it: u32, 512 bytes, u32.
fn send_body(to: i32, text: &str) -> Vec<u8> {
    let mut body = to.to_be_bytes().to_vec();
    let mut padded = text.as_bytes().to_vec();
    padded.resize(mail::TEXT_LEN, 0);
    body.extend_from_slice(&padded);
    body.extend_from_slice(&0u32.to_be_bytes());
    body
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn cstr(b: &[u8]) -> &str {
    std::str::from_utf8(b.split(|c| *c == 0).next().unwrap()).unwrap()
}

#[test]
fn a_sent_mail_is_answered_on_0x4702_and_listed_to_its_recipient() {
    let mut w = world();
    let (alice, bob) = (seated(&mut w, 3), seated(&mut w, 4));

    let reply = send(&mut w, alice, ids::MAIL_SEND, &send_body(4, "good game"));
    assert_eq!(
        reply,
        vec![(0x4702, vec![0, 0, 0, 0])],
        "one u32 status, 0xb6af50"
    );

    let list = send(&mut w, bob, ids::INBOX_GET, &[]);
    let ids: Vec<u16> = list.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [0x4782, 0x4784, 0x4786]);
    assert_eq!(list[0].1, [0, 0, 0, 0], "0xb6aff0 reads one u32 status");
    assert!(list[2].1.is_empty(), "0x4786 has no parser");

    // 0xb6b050's reads, in order: u32, u32, 48, 512, 19, u32, u8, u32.
    let r = &list[1].1;
    assert_eq!(r.len(), mail::RECORD_LEN);
    assert_eq!(r.len(), 596);
    assert_ne!(be32(r, 0), 0, "the mail id 0x4790 and 0x47a0 send back");
    assert_eq!(be32(r, 4), 3, "the sender's profile id");
    assert_eq!(cstr(&r[8..56]), "p3");
    assert_eq!(cstr(&r[56..568]), "good game");
    assert_eq!(r[568..587].len(), 19);
    assert_eq!(
        be32(r, 587),
        0,
        "no flags: bit 0x400 would file it in the client's second list"
    );
    assert_eq!(r[591], 0);
    assert!(be32(r, 592) > 1_700_000_000, "Unix seconds");

    let own = send(&mut w, alice, ids::INBOX_GET, &[]);
    assert_eq!(
        own.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
        [0x4782, 0x4784, 0x4786],
        "the sender's list holds only the sent copy"
    );
    assert_eq!(
        be32(&own[1].1, 587),
        mail::SENT_FLAG,
        "flag 0x400 files it in the outbox"
    );
    assert_eq!(be32(&own[1].1, 4), 4, "the outbox names the recipient");
    assert_eq!(cstr(&own[1].1[8..56]), "p4");
}

/// The first record of a `0x4780` answer.
fn first_record(list: &[(u16, Vec<u8>)]) -> Option<&Vec<u8>> {
    list.iter().find(|(id, _)| *id == 0x4784).map(|(_, b)| b)
}

#[test]
fn opening_a_mail_marks_it_read_and_the_next_list_says_so() {
    let mut w = world();
    let (alice, bob) = (seated(&mut w, 3), seated(&mut w, 4));
    send(&mut w, alice, ids::MAIL_SEND, &send_body(4, "good game"));
    let list = send(&mut w, bob, ids::INBOX_GET, &[]);
    let record = first_record(&list).unwrap();
    assert_eq!(record[591], 0, "not opened yet");
    let id = record[..4].to_vec();

    // READ: 0xa8b4f0 sends the inbox record's id and the u8 1.
    let mut opened = id.clone();
    opened.push(1);
    assert_eq!(
        send(&mut w, bob, ids::MAIL_READ, &opened),
        vec![(0x4791, vec![0; 4])]
    );
    let list = send(&mut w, bob, ids::INBOX_GET, &[]);
    assert_eq!(
        first_record(&list).unwrap()[591],
        1,
        "the client's flag, 1 once opened"
    );

    // Somebody else's mail is refused on the status the client reads.
    let refused = send(&mut w, alice, ids::MAIL_READ, &opened);
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0].0, 0x4791);
    assert_ne!(refused[0].1, [0, 0, 0, 0]);
}

#[test]
fn a_delete_takes_the_mail_out_of_the_folder_its_byte_names() {
    let mut w = world();
    let (alice, bob) = (seated(&mut w, 3), seated(&mut w, 4));
    send(&mut w, alice, ids::MAIL_SEND, &send_body(4, "good game"));
    let list = send(&mut w, bob, ids::INBOX_GET, &[]);
    let id = first_record(&list).unwrap()[..4].to_vec();

    // From the inbox: the id, 1, the other party (READ, 0xa8b5e0).
    let mut from_inbox = id.clone();
    from_inbox.push(1);
    from_inbox.extend_from_slice(&3u32.to_be_bytes());
    assert_eq!(
        send(&mut w, bob, ids::MAIL_DELETE, &from_inbox),
        vec![(0x47a1, vec![0; 4])]
    );
    let list = send(&mut w, bob, ids::INBOX_GET, &[]);
    assert!(
        first_record(&list).is_none(),
        "gone from the recipient's inbox"
    );
    assert!(
        first_record(&send(&mut w, alice, ids::INBOX_GET, &[])).is_some(),
        "the sender's copy stays"
    );

    // From the outbox: the u8 is 0 (READ, 0xa8b0a0).
    let mut from_outbox = id;
    from_outbox.push(0);
    from_outbox.extend_from_slice(&4u32.to_be_bytes());
    assert_eq!(
        send(&mut w, alice, ids::MAIL_DELETE, &from_outbox),
        vec![(0x47a1, vec![0; 4])]
    );
    assert!(
        first_record(&send(&mut w, alice, ids::INBOX_GET, &[])).is_none(),
        "gone from the outbox"
    );
    let again = send(&mut w, alice, ids::MAIL_DELETE, &from_outbox);
    assert_eq!(again[0].0, 0x47a1);
    assert_ne!(again[0].1, [0, 0, 0, 0], "a second delete is refused");
}

#[test]
fn a_mail_to_nobody_is_refused_on_the_status_the_client_reads() {
    let mut w = world();
    let alice = seated(&mut w, 3);
    let reply = send(&mut w, alice, ids::MAIL_SEND, &send_body(99, "hello"));
    assert_eq!(reply.len(), 1);
    assert_eq!(reply[0].0, 0x4702);
    assert_ne!(reply[0].1, [0, 0, 0, 0], "a refusal carries a failure code");
}

#[test]
fn the_list_holds_the_newest_twenty_five() {
    let mut w = world();
    let (alice, bob) = (seated(&mut w, 3), seated(&mut w, 4));
    for n in 0..30 {
        send(
            &mut w,
            alice,
            ids::MAIL_SEND,
            &send_body(4, &format!("m{n}")),
        );
    }
    let list = send(&mut w, bob, ids::INBOX_GET, &[]);
    let records: Vec<&Vec<u8>> = list
        .iter()
        .filter(|(id, _)| *id == 0x4784)
        .map(|(_, b)| b)
        .collect();
    assert_eq!(
        records.len(),
        mail::MAX_LISTED,
        "the client's first list is 25 records long"
    );
}

#[test]
fn a_send_shorter_than_its_text_field_is_malformed() {
    let parsed = Pes6Profile::new().parse(ConnId(1), &Packet::new(ids::MAIL_SEND, 1, vec![0; 100]));
    assert!(matches!(parsed, Parsed::Malformed));
}
