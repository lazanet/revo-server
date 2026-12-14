//! PES 2008's `0x4c10` list, against the layout its parser reads (0xb06250).

use pes_era_fixedbinary::pes2008;
use pes_era_fixedbinary::profile_pes2008::Pes2008Profile;
use pes_proto::Packet;
use pes_runtime::parked::Parked;
use pes_runtime::{PacketBuf, Parsed, TitleProfile};
use pes_world::command::Message;
use pes_world::ids::{ProfileId, RoomId, UserId};
use pes_world::model::{Name, Profile};
use pes_world::{Command, ConnId};

fn profile(id: i32, name: &str) -> Profile {
    Profile::new(ProfileId(id), UserId(id as u32), Name::new(name))
}

fn packet(id: u16) -> Packet {
    Packet {
        id,
        count: 0,
        body: Vec::new(),
    }
}

fn render(profile_: &Pes2008Profile, parked: &Parked, message: &Message) -> Vec<(u16, Vec<u8>)> {
    let correlation = profile_.correlation(parked, message);
    let mut out = PacketBuf::new();
    profile_.render_with(correlation, message, &mut out);
    out.iter().map(|(id, body)| (id, body.to_vec())).collect()
}

fn users() -> Message {
    Message::LobbyUserList {
        users: vec![
            profile(15, "Zoran"),
            profile(16, "Marko"),
            profile(17, "Ana"),
        ],
        seated: vec![(ProfileId(16), RoomId(3))],
    }
}

#[test]
fn the_request_asks_the_world_for_the_lobby_users() {
    let p = Pes2008Profile::new();
    let mut out = PacketBuf::new();
    assert!(!p.handle_directly(&packet(pes2008::GAMER_LIST), &mut out));
    assert!(matches!(
        p.parse(ConnId(1), &packet(pes2008::GAMER_LIST)),
        Parsed::Command(Command::ListLobbyUsers { .. })
    ));
}

#[test]
fn the_list_is_the_free_players_in_the_parsers_record_layout() {
    let p = Pes2008Profile::new();
    let mut parked = Parked::new();
    let park = p.park(&packet(pes2008::GAMER_LIST)).expect("parks");
    parked.park(&park.command, park.correlation);

    let got = render(&p, &parked, &users());
    let ids: Vec<u16> = got.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [0x4c11, 0x4c12, 0x4c13]);
    let records = &got[1].1;
    assert_eq!(records.len(), 2 * pes2008::GAMER_RECORD_LEN);
    assert_eq!(&records[..4], &15i32.to_be_bytes());
    assert_eq!(&records[4..9], b"Zoran");
    assert_eq!(records[9], 0);
    let second = &records[pes2008::GAMER_RECORD_LEN..];
    assert_eq!(&second[..4], &17i32.to_be_bytes());
    assert_eq!(&second[4..7], b"Ana");
}

#[test]
fn nobody_free_is_a_status_pair_with_no_records() {
    let p = Pes2008Profile::new();
    let mut parked = Parked::new();
    let park = p.park(&packet(pes2008::GAMER_LIST)).expect("parks");
    parked.park(&park.command, park.correlation);
    let got = render(
        &p,
        &parked,
        &Message::LobbyUserList {
            users: vec![],
            seated: vec![],
        },
    );
    let ids: Vec<u16> = got.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, [0x4c11, 0x4c13]);
}

#[test]
fn the_players_list_is_still_the_players_list_afterwards() {
    let p = Pes2008Profile::new();
    let mut parked = Parked::new();
    let park = p.park(&packet(pes2008::GAMER_LIST)).expect("parks");
    parked.park(&park.command, park.correlation);
    let park = p
        .park(&packet(pes_era_fixedbinary::ids::LOBBY_USER_LIST_GET))
        .expect("parks");
    parked.park(&park.command, park.correlation);
    let ids: Vec<u16> = render(&p, &parked, &users())
        .iter()
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(ids.first(), Some(&0x4211));
}
