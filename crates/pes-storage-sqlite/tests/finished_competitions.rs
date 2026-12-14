//! Finished competitions are filed apart from running ones and come back,
//! oldest first, after the file is reopened.

use pes_storage::storage::Storage;
use pes_storage_sqlite::SqliteStorage;
use pes_world::command::Event;
use pes_world::competition::{CompetitionRecord, Entrant, Tie, FINISHED_KEPT};
use pes_world::ids::ProfileId;

fn finished(compe: u32) -> CompetitionRecord {
    let mut r = CompetitionRecord::new(compe, 2).for_title(pes_proto::Title::Pes2013);
    for n in 1..=2 {
        r.entrants.push(Entrant {
            profile: ProfileId(n),
            name: format!("P{n}"),
            team: None,
            out: n == 2,
            withdrawn: false,
        });
    }
    let mut tie = Tie::new(ProfileId(1), ProfileId(2));
    tie.winner = Some(ProfileId(1));
    r.playoff = vec![ProfileId(1), ProfileId(2)];
    r.rounds = vec![vec![tie]];
    r.finished = true;
    r
}

fn saved(r: &CompetitionRecord) -> Event {
    Event::CompetitionSaved {
        title: r.title.clone(),
        compe: r.compe,
        record: Some(r.clone()),
    }
}

#[test]
fn a_finished_competition_survives_reopening_and_leaves_the_running_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pes.db");
    let done = finished(5);
    {
        let mut db = SqliteStorage::open(&path).unwrap();
        let mut running = done.clone();
        running.finished = false;
        db.apply(1, &[saved(&running)]).unwrap();
        assert_eq!(db.all_competitions().unwrap().len(), 1);
        db.apply(2, &[saved(&done), saved(&done)]).unwrap();
    }
    let db = SqliteStorage::open(&path).unwrap();
    assert!(db.all_competitions().unwrap().is_empty());
    let back = db.all_finished_competitions().unwrap();
    assert_eq!(back, vec![done.clone()]);
    assert_eq!(back[0].champion(), Some(ProfileId(1)));
}

#[test]
fn only_the_newest_finished_competitions_are_kept() {
    let mut db = SqliteStorage::in_memory().unwrap();
    let total = FINISHED_KEPT as u32 + 3;
    let events: Vec<Event> = (1..=total).map(|c| saved(&finished(c))).collect();
    db.apply(1, &events).unwrap();
    let back = db.all_finished_competitions().unwrap();
    assert_eq!(back.len(), FINISHED_KEPT);
    assert_eq!(back.first().unwrap().compe, 4);
    assert_eq!(back.last().unwrap().compe, total);
}
