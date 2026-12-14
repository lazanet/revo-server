//! Competitions stored before they were per title are attributed to the title
//! their entrants play, and the same cup of two titles is two rows.

use pes_proto::Title;
use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::Event;
use pes_world::competition::{CompetitionRecord, Entrant};
use pes_world::ids::ProfileId;

fn record(compe: u32, players: &[i32]) -> CompetitionRecord {
    let mut r = CompetitionRecord::new(compe, 2);
    for n in players {
        r.entrants.push(Entrant {
            profile: ProfileId(*n),
            name: format!("P{n}"),
            team: None,
            out: false,
            withdrawn: false,
        });
    }
    r
}

fn legacy(r: &CompetitionRecord) -> Event {
    Event::CompetitionSaved {
        title: String::new(),
        compe: r.compe,
        record: Some(r.clone()),
    }
}

fn tagged(profile: i32, title: Title) -> Event {
    Event::ProfileTitled {
        profile: ProfileId(profile),
        title: title.as_str().to_string(),
    }
}

#[test]
fn a_legacy_cup_goes_to_the_title_of_its_entrants_and_is_rewritten() {
    let mut db = SqliteStorage::in_memory().unwrap();
    db.apply(
        1,
        &[
            tagged(17, Title::Pes2011),
            tagged(18, Title::Pes2011),
            tagged(30, Title::Pes2011),
            tagged(31, Title::Pes2012),
            legacy(&record(1, &[17, 18])),
            // Entrants of two titles, which no one could ever finish.
            legacy(&record(2, &[30, 31])),
            // Nobody in it.
            legacy(&record(3, &[])),
        ],
    )
    .unwrap();
    let back = db.all_competitions().unwrap();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].compe, 1);
    assert_eq!(back[0].title(), Some(Title::Pes2011));
    // Read again: the same, from the rewritten row, with none left under the
    // old key.
    assert_eq!(db.all_competitions().unwrap(), back);
}

#[test]
fn the_same_cup_of_two_titles_is_two_rows() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let a = record(1, &[17, 18]).for_title(Title::Pes2011);
    let b = record(1, &[40]).for_title(Title::Pes2012);
    let save = |r: &CompetitionRecord| Event::CompetitionSaved {
        title: r.title.clone(),
        compe: r.compe,
        record: Some(r.clone()),
    };
    db.apply(1, &[save(&a), save(&b)]).unwrap();
    assert_eq!(db.all_competitions().unwrap().len(), 2);
    db.apply(
        2,
        &[Event::CompetitionSaved {
            title: Title::Pes2011.as_str().to_string(),
            compe: 1,
            record: None,
        }],
    )
    .unwrap();
    let left = db.all_competitions().unwrap();
    assert_eq!(left, vec![b]);
}
