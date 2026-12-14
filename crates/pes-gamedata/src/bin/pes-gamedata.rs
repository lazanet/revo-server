//! What the server would load from an install, so an operator can write
//! myClub pools without guessing.
//!
//!     revoserver-gamedata <game_dir> [--tsv <out.pesdb.tsv>]
//!     revoserver-gamedata --pesdb <dir> [--tsv <out.pesdb.tsv>]
//!
//! The TSV lists one player per club they are assigned to: id, name, short
//! name, club id, club name, shirt number, squad order. It is an extract of
//! the operator's own game files; `.gitignore` keeps `*.pesdb.tsv` out of
//! the repository.

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut source: Option<(bool, PathBuf)> = None;
    let mut tsv: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--pesdb" => source = it.next().map(|p| (true, PathBuf::from(p))),
            "--tsv" => tsv = it.next().map(PathBuf::from),
            "-h" | "--help" => source = None,
            other => source = Some((false, PathBuf::from(other))),
        }
    }
    let Some((extracted, path)) = source else {
        eprintln!("usage: revoserver-gamedata <game_dir> [--tsv out.pesdb.tsv]\n       revoserver-gamedata --pesdb <dir> [--tsv out.pesdb.tsv]");
        return ExitCode::from(2);
    };
    let db = match if extracted {
        pes_gamedata::Database::from_pesdb_dir(&path)
    } else {
        pes_gamedata::Database::from_game_dir(&path)
    } {
        Ok(db) => db,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    println!("players          {}", db.players.len());
    println!("assignments      {}", db.assignments.len());
    println!("teams            {}", db.teams.len());
    println!("coaches          {}", db.coaches.len());
    println!("myclub coaches   {}", db.myclub_coaches.len());
    println!("datapack         {}", db.datapack);
    for (file, from) in &db.sources {
        println!("  {file:<22} {from}");
    }
    if let Some(out) = tsv {
        let teams: HashMap<u32, &str> = db.teams.iter().map(|t| (t.id, t.name.as_str())).collect();
        let players: HashMap<u32, &pes_gamedata::pesdb::Player> =
            db.players.iter().map(|p| (p.id, p)).collect();
        let write = || -> std::io::Result<()> {
            let mut f = std::io::BufWriter::new(std::fs::File::create(&out)?);
            writeln!(
                f,
                "gameplayer_id\tname\tshort_name\tteam_id\tteam\tnumber\torder"
            )?;
            for a in &db.assignments {
                let Some(p) = players.get(&a.player_id) else {
                    continue;
                };
                writeln!(
                    f,
                    "{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    p.id,
                    p.name,
                    p.short_name,
                    a.team_id,
                    teams.get(&a.team_id).copied().unwrap_or(""),
                    a.number,
                    a.order
                )?;
            }
            f.flush()
        };
        if let Err(e) = write() {
            eprintln!("{}: {e}", out.display());
            return ExitCode::FAILURE;
        }
        println!("wrote {}", out.display());
    }
    ExitCode::SUCCESS
}
