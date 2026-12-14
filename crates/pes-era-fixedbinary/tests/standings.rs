//! A match played through the World moves both players' points and rating,
//! and the fixed-binary profile records carry them at the offsets verified
//! against the recorded session.

use pes_era_fixedbinary::{lobby, pes2009, write_profile_record, Pes6Profile};
use pes_runtime::{PacketBuf, TitleProfile};
use pes_world::command::{Effect, Message};
use pes_world::ids::{LobbyId, ProfileId, RoomId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy, Side};
use pes_world::standings::START_RATING;
use pes_world::{Command, ConnId, LobbyConfig, Outcome, World};

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn be32(b: &[u8], at: usize) -> i32 {
    i32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn seated(w: &mut World, n: u32) -> ConnId {
    let conn = ConnId(n as u64);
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

fn detail(w: &mut World, conn: ConnId, profile: i32) -> Profile {
    let out: Outcome = w.apply(Command::GetProfileDetail {
        conn,
        profile: ProfileId(profile),
    });
    out.effects
        .into_iter()
        .find_map(|e| match e {
            Effect::Send {
                message: Message::ProfileDetail(p),
                ..
            } => Some(p),
            _ => None,
        })
        .expect("a profile detail")
}

/// Players 1 and 2 play a PES6 match that ends 2-1 to the home side.
fn played() -> (World, ConnId) {
    let mut w = World::new([LobbyConfig {
        id: LobbyId(1),
        name: "Open".into(),
        capacity: 100,
        max_rooms: 8,
        type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
        title: pes_proto::Title::Pes6,
    }]);
    let (a, b) = (seated(&mut w, 1), seated(&mut w, 2));
    w.apply(Command::CreateRoom {
        conn: a,
        name: "r".into(),
        password: None,
        capacity: None,
    });
    w.apply(Command::JoinRoom {
        conn: b,
        room: RoomId(1),
        password: None,
    });
    w.apply(Command::StartMatch { conn: a });
    w.apply(Command::ReportMatchState {
        conn: a,
        playing: true,
        state: 1,
    });
    for side in [Side::Home, Side::Home, Side::Away] {
        w.apply(Command::ReportGoal { conn: a, side });
    }
    let end = w.apply(Command::EndMatch { conn: a });
    assert!(
        end.events
            .iter()
            .any(|e| matches!(e, pes_world::Event::MatchCompleted { score: (2, 1), .. })),
        "{:?}",
        end.events
    );
    (w, a)
}

#[test]
fn the_profile_list_record_carries_points_and_rating() {
    let (mut w, a) = played();
    // Points on the 0-1000 scale: one win is 467, one loss 27.
    for (profile, points, rating) in [(1, 467, START_RATING + 16), (2, 27, START_RATING - 16)] {
        let p = detail(&mut w, a, profile);
        let mut out = Vec::new();
        write_profile_record(&mut out, 0, Some(&p));
        // index, id, name (48), play time, division, points, rating, games.
        let at = 1 + 4 + 48 + 4 + 1;
        assert_eq!(be32(&out, at), points, "points of {profile}");
        assert_eq!(u32::from(be16(&out, at + 4)), rating, "rating of {profile}");
        assert_eq!(be16(&out, at + 6), 1, "games of {profile}");
    }
}

#[test]
fn the_profile_detail_record_carries_the_match() {
    let (mut w, a) = played();
    let winner = detail(&mut w, a, 1);
    let mut out = PacketBuf::new();
    Pes6Profile::new().render(&Message::ProfileDetail(winner), &mut out);
    let (id, body) = out.iter().next().expect("one packet");
    assert_eq!(id, 0x4103);
    let info = &body[4..];
    assert_eq!(info.len(), lobby::PROFILE_INFO_LEN);
    // id, name, group id, group name, group status, then division.
    let at = 4 + lobby::NAME_LEN + 4 + lobby::GROUP_NAME_LEN + 1 + 1;
    assert_eq!(be32(info, at), 467, "points");
    assert_eq!(u32::from(be16(info, at + 4)), START_RATING + 16, "rating");
    assert_eq!(
        (
            be16(info, at + 6),
            be16(info, at + 8),
            be16(info, at + 10),
            be16(info, at + 12)
        ),
        (1, 1, 0, 0),
        "matches, wins, losses, draws"
    );
    assert_eq!(
        (be16(info, at + 14), be16(info, at + 16)),
        (1, 1),
        "streak and best streak"
    );
    assert_eq!(
        (be32(info, at + 20), be32(info, at + 24)),
        (2, 1),
        "goals for and against"
    );
}

/// PES 2009's player record shows a rating where PES6's zeroes it, and a
/// player with no rated match shows the start the replayed server's players
/// sit near.
#[test]
fn pes2009_player_records_show_the_rating() {
    let (mut w, a) = played();
    let loser = detail(&mut w, a, 2);
    assert_eq!(
        u32::from(pes2009::player_info(&loser, 0).rating),
        START_RATING - 16
    );
    let fresh = Profile::new(ProfileId(9), UserId(9), Name::new("new"));
    assert_eq!(
        u32::from(pes2009::player_info(&fresh, 0).rating),
        START_RATING
    );
}
