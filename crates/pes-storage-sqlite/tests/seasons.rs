//! A closed fixed-binary season is kept as history and the placed players'
//! counts start again in storage, as they do in the World.

use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::{Event, MatchEndReason};
use pes_world::ids::{MatchId, ProfileId};
use pes_world::model::{Period, Side};
use pes_world::records::{MatchRecord, MatchSide, SeasonRow};

fn side(profile: i32, goals: [u8; 5]) -> MatchSide {
    MatchSide {
        profile: ProfileId(profile),
        name: format!("p{profile}"),
        team: None,
        goals,
        progress: None,
    }
}

#[test]
fn a_closed_season_is_history_and_resets_the_counts() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let won = MatchRecord {
        match_id: MatchId(1),
        date: 1_790_000_000,
        home: side(7, [2, 0, 0, 0, 0]),
        away: side(8, [0, 1, 0, 0, 0]),
        winner: Some(Side::Home),
        reason: MatchEndReason::Normal,
        abandoned_by: None,
        last_period: Period::SecondHalf,
        duration: 0,
        started_at: 0,
        extras: Vec::new(),
        ranked: true,
        coop: None,
        season: 1,
        extra: None,
    };
    db.apply(
        1,
        &[Event::MatchCompleted {
            match_id: MatchId(1),
            home: ProfileId(7),
            away: ProfileId(8),
            score: (2, 1),
            record: Some(Box::new(won)),
        }],
    )
    .unwrap();
    assert_eq!(db.stats(7).unwrap().won, 1);
    let row = SeasonRow {
        season: 1,
        pool: "pes6".into(),
        profile: ProfileId(7),
        name: "p7".into(),
        position: 1,
        points: 467,
        games: 1,
        won: 1,
        lost: 0,
        drawn: 0,
        disconnects: 0,
    };
    db.apply(
        2,
        &[Event::SeasonClosed {
            season: 1,
            rows: vec![row.clone()],
            closed_at: 1_790_000_000,
        }],
    )
    .unwrap();
    assert_eq!(db.season_history().unwrap(), vec![row]);
    assert_eq!(db.season_dates().unwrap(), vec![(1, 1_790_000_000)]);
    assert_eq!(db.max_season().unwrap(), 1);
    let after = db.stats(7).unwrap();
    assert_eq!((after.played, after.won, after.goals_for), (0, 0, 0));
    assert_eq!(
        (after.win_streak, after.best_win_streak),
        (1, 1),
        "streaks kept"
    );
}

#[test]
fn an_accounts_roster_hash_is_kept_and_replaced() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let seen = |roster: &str| Event::RosterHashSeen {
        account: pes_world::ids::UserId(4),
        roster: roster.into(),
    };
    db.apply(1, &[seen("aa")]).unwrap();
    db.apply(2, &[seen("bb")]).unwrap();
    assert_eq!(db.account_roster(4).unwrap().as_deref(), Some("bb"));
    assert_eq!(db.account_roster(5).unwrap(), None);
}

#[test]
fn a_saved_lobby_list_and_server_name_read_back() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let lobby = pes_world::world::LobbyEdit {
        id: Some(pes_world::ids::LobbyId(3)),
        name: "Europe".into(),
        capacity: 80,
        max_rooms: 20,
        type_code: Some(0x5f),
        flags: Default::default(),
    };
    db.apply(
        1,
        &[
            Event::LobbiesSaved {
                title: "pes6".into(),
                lobbies: vec![lobby.clone()],
            },
            Event::SettingSaved {
                key: "server_name".into(),
                value: "Sixty".into(),
            },
        ],
    )
    .unwrap();
    assert_eq!(
        db.saved_lobbies().unwrap(),
        vec![("pes6".to_string(), vec![lobby])]
    );
    assert_eq!(db.setting("server_name").unwrap().as_deref(), Some("Sixty"));
}

#[test]
fn an_edited_match_and_its_recount_are_stored() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let mut played = MatchRecord {
        match_id: MatchId(9),
        date: 1,
        home: side(7, [1, 0, 0, 0, 0]),
        away: side(8, [0, 0, 0, 0, 0]),
        winner: Some(Side::Home),
        reason: MatchEndReason::Normal,
        abandoned_by: None,
        last_period: Period::SecondHalf,
        duration: 0,
        started_at: 0,
        extras: Vec::new(),
        ranked: true,
        coop: None,
        season: 1,
        extra: None,
    };
    db.apply(
        1,
        &[Event::MatchCompleted {
            match_id: MatchId(9),
            home: ProfileId(7),
            away: ProfileId(8),
            score: (1, 0),
            record: Some(Box::new(played.clone())),
        }],
    )
    .unwrap();
    played.away.goals = [3, 0, 0, 0, 0];
    let stats = pes_world::records::PlayerStats {
        played: 1,
        lost: 1,
        goals_for: 1,
        goals_against: 3,
        ..Default::default()
    };
    db.apply(
        2,
        &[
            Event::MatchEdited {
                match_id: MatchId(9),
                record: Some(Box::new(played)),
            },
            Event::StatsRecounted {
                profile: ProfileId(7),
                stats: Box::new(stats),
            },
        ],
    )
    .unwrap();
    assert_eq!(db.match_record(9).unwrap().unwrap().away.total(), 3);
    assert_eq!(db.matches_of(&[8]).unwrap().len(), 1);
    db.apply(
        3,
        &[Event::MatchEdited {
            match_id: MatchId(9),
            record: None,
        }],
    )
    .unwrap();
    assert!(db.match_record(9).unwrap().is_none());
}
