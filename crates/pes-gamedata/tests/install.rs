//! A synthetic install read the way a real one is: a base pack, two update
//! packs listed by `DpFileList.bin`, a later pack's copy winning.

use pes_gamedata::cpk::fixture;
use pes_gamedata::pesdb::fixture as rec;
use pes_gamedata::{esys, Database, GameDataError, PESDB_DIR};

fn pack(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let named: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(f, d)| (format!("{PESDB_DIR}/{f}"), esys::wrap(d)))
        .collect();
    let refs: Vec<(&str, &[u8])> = named
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    fixture::cpk(&refs)
}

fn base_files(players: &[(u32, &str)]) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        (
            "Player.bin",
            players
                .iter()
                .flat_map(|(id, n)| rec::player(*id, n))
                .collect(),
        ),
        (
            "PlayerAssignment.bin",
            players
                .iter()
                .enumerate()
                .flat_map(|(i, (id, _))| rec::assignment(i as u32, *id, 103, i as u8 + 1, i as u8))
                .collect(),
        ),
        ("Team.bin", rec::team(103, "HARBOUR", "HAR")),
        ("Coach.bin", rec::coach(2, "A COACH")),
        (
            "MyclubCoach.bin",
            [
                rec::myclub_coach(6, "ESPIMAS"),
                rec::myclub_coach(7, "VALENY"),
            ]
            .concat(),
        ),
    ]
}

fn file_list(names: &[(u32, &str)]) -> Vec<u8> {
    let mut out = vec![0u8; 8];
    out[4..8].copy_from_slice(&(names.len() as u32).to_le_bytes());
    for (n, name) in names {
        let mut e = vec![0u8; 0x30];
        e[0..4].copy_from_slice(&n.to_le_bytes());
        e[8..8 + name.len()].copy_from_slice(name.as_bytes());
        e[0x2c] = 1;
        out.extend_from_slice(&e);
    }
    out
}

fn install(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("pes-gamedata-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Data")).unwrap();
    std::fs::create_dir_all(dir.join("download")).unwrap();
    dir
}

#[test]
fn the_last_listed_pack_wins_and_its_number_is_the_datapack() {
    let dir = install("order");
    std::fs::write(
        dir.join("Data/dt10_x64.cpk"),
        pack(&base_files(&[(557, "PARK"), (729, "KEANE")])),
    )
    .unwrap();
    // Listed second, named first: the list's order decides, not the name.
    std::fs::write(
        dir.join("download/dt80_100E_x64.cpk"),
        pack(&[(
            "Player.bin",
            [
                rec::player(557, "PARK"),
                rec::player(729, "KEANE"),
                rec::player(793, "GIGGS"),
            ]
            .concat(),
        )]),
    )
    .unwrap();
    std::fs::write(
        dir.join("download/dt80_050E_x64.cpk"),
        pack(&[("Player.bin", rec::player(1, "OLD"))]),
    )
    .unwrap();
    std::fs::write(
        dir.join("download/DpFileList.bin"),
        file_list(&[(50, "dt80_050E_x64.cpk"), (100, "dt80_100E_x64.cpk")]),
    )
    .unwrap();

    let db = Database::from_game_dir(&dir).expect("loads");
    assert_eq!(db.players.len(), 3, "the newest Player.bin");
    assert_eq!(db.players[2].name, "GIGGS");
    assert_eq!(db.datapack, 100);
    assert_eq!(
        db.assignments.len(),
        2,
        "PlayerAssignment.bin from the base pack"
    );
    assert_eq!(
        db.myclub_coaches.iter().map(|c| c.id).collect::<Vec<_>>(),
        [6, 7]
    );
    assert!(db.sources["Player.bin"].ends_with("dt80_100E_x64.cpk"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_extracted_directory_reads_the_same() {
    let dir = install("extracted");
    let root = dir.join(PESDB_DIR);
    std::fs::create_dir_all(&root).unwrap();
    for (f, d) in base_files(&[(557, "PARK")]) {
        std::fs::write(root.join(f), esys::wrap(&d)).unwrap();
    }
    let db = Database::from_pesdb_dir(&dir).expect("loads");
    assert_eq!(db.players[0].id, 557);
    assert_eq!(db.teams[0].name, "HARBOUR");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_missing_install_names_the_path() {
    let dir = install("missing");
    let err = Database::from_game_dir(&dir).unwrap_err();
    assert!(matches!(err, GameDataError::Io { .. }));
    assert!(err.to_string().contains("dt10_x64.cpk"), "{err}");
    std::fs::write(
        dir.join("Data/dt10_x64.cpk"),
        b"this is not an archive of any kind",
    )
    .unwrap();
    let err = Database::from_game_dir(&dir).unwrap_err();
    assert!(err.to_string().contains("not a CPK"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_pack_without_a_file_is_reported() {
    let dir = install("incomplete");
    std::fs::write(
        dir.join("Data/dt10_x64.cpk"),
        pack(&[("Player.bin", rec::player(1, "A"))]),
    )
    .unwrap();
    let err = Database::from_game_dir(&dir).unwrap_err();
    assert!(err.to_string().contains("PlayerAssignment.bin"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_extract_of_a_synthetic_install_reads_back_identically() {
    let dir = install("extract-src");
    std::fs::write(
        dir.join("Data/dt10_x64.cpk"),
        pack(&base_files(&[(557, "PARK"), (729, "KEANE")])),
    )
    .unwrap();
    std::fs::write(
        dir.join("download/dt80_100E_x64.cpk"),
        pack(&[("Player.bin", rec::player(1, "NEWER"))]),
    )
    .unwrap();
    std::fs::write(
        dir.join("download/DpFileList.bin"),
        file_list(&[(100, "dt80_100E_x64.cpk")]),
    )
    .unwrap();
    let out = install("extract-out");
    let written = pes_gamedata::extract("pes2021", &dir, &out).expect("extracts");
    assert_eq!(written.len(), 6, "five data files and the pack number");
    let (a, b) = (
        Database::from_game_dir(&dir).expect("install"),
        Database::from_pesdb_dir(&out).expect("extract"),
    );
    assert_eq!(a.players, b.players);
    assert_eq!(a.assignments, b.assignments);
    assert_eq!(a.myclub_coaches, b.myclub_coaches);
    assert_eq!((a.datapack, b.datapack), (100, 100));
    assert!(pes_gamedata::extract("pes1999", &dir, &out).is_err());
    std::fs::remove_dir_all(&dir).ok();
    std::fs::remove_dir_all(&out).ok();
}
