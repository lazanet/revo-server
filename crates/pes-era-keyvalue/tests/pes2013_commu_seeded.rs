//! PES 2013's community boards know a community storage holds before any of
//! its members has described it since the start. Its own test binary,
//! because the communities known are remembered process-wide.

use pes_era_keyvalue::pes2013_commu_stats::{known_groups, members, observe_groups};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_proto::Title;
use pes_world::ids::{ConnId, ProfileId, UserId};
use pes_world::model::{Account, Name, Profile, RelayPolicy};
use pes_world::{Command, World};

fn seat(world: &mut World, pid: i64, title: Title) -> ConnId {
    let conn = ConnId(pid as u64);
    let name = Name::new(format!("p{pid}"));
    world.apply(Command::Connected { conn, title });
    world.apply(Command::Authenticated {
        conn,
        account: Account {
            id: UserId(pid as u32),
            display_name: name.clone(),
            external_id: None,
            relay: RelayPolicy::Direct,
        },
        profiles: vec![Profile::new(
            ProfileId(pid as i32),
            UserId(pid as u32),
            name,
        )],
    });
    world.apply(Command::SelectProfile {
        conn,
        profile: ProfileId(pid as i32),
    });
    conn
}

#[test]
fn communities_from_the_world_are_known_without_a_view() {
    let mut world = World::new([]);
    let a = seat(&mut world, 7101, Title::Pes2013);
    let other = seat(&mut world, 7102, Title::Pes2021);
    world.apply(Command::CreateGroup {
        conn: a,
        name: "Harbour".into(),
    });
    world.apply(Command::CreateGroup {
        conn: other,
        name: "Clan".into(),
    });
    assert!(known_groups().is_empty(), "nothing described yet");

    observe_groups(&world.group_records_of_title(Title::Pes2013.as_str()));
    let known = known_groups();
    assert_eq!(
        known.len(),
        1,
        "a PES 2021 clan is not a PES 2013 community: {known:?}"
    );
    assert_eq!(known[0].1, "Harbour");
    let roster = members(&PlayerSettings::default(), known[0].0);
    assert_eq!(roster.get(&7101).map(String::as_str), Some("p7101"));
}
