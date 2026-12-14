//! Competition standings, player tallies and match records on the public
//! stats service and the admin panel. Part of the web layer: `web_public`
//! routes to these functions and `web` serves the admin page.
//!
//! What a player could see in the game (names, score lines, scorers) is
//! public. A match record is shown whatever its verdict, marked, with the
//! reason in plain words; only **agreed** records count toward the tallies
//! and the top-scorers list, and every total says how many records it left
//! out. The qualifying table is the World's own, from the scores the rooms
//! recorded, so a dispute about client reports does not move it.
//!
//! Never public: the raw reports, anything about the sender's connection or
//! address, and the operator actions. Those are on the admin page only.

use pes_world::competition::CompetitionRecord;
use pes_world::competition_reports::{MatchReports, Report, Verdict, NO_SLOT};
use serde_json::{json, Value};

use crate::web::esc;

/// Every competition storage holds, running first, then finished.
pub fn load(storage: &pes_storage_sqlite::SqliteStorage) -> Vec<CompetitionRecord> {
    let mut all = storage.all_competitions().unwrap_or_default();
    all.extend(storage.all_finished_competitions().unwrap_or_default());
    all
}

/// The id a competition is addressed by: `title/compe`, with `/fN` for the
/// Nth finished one.
fn address(all: &[CompetitionRecord], i: usize) -> String {
    let r = &all[i];
    let running = all
        .iter()
        .position(|o| !o.finished && o.title == r.title && o.compe == r.compe);
    if !r.finished {
        return format!("{}/{}", r.title, r.compe);
    }
    let n = all[..i].iter().filter(|o| o.finished).count();
    let _ = running;
    format!("{}/{}/f{n}", r.title, r.compe)
}

fn find<'a>(all: &'a [CompetitionRecord], path: &str) -> Option<&'a CompetitionRecord> {
    (0..all.len())
        .find(|i| address(all, *i) == path)
        .map(|i| &all[i])
}

fn name_of(r: &CompetitionRecord, profile: pes_world::ProfileId) -> String {
    r.entrant(profile)
        .map(|e| e.name.clone())
        .unwrap_or_else(|| format!("Player {}", profile.get()))
}

fn counted(m: &MatchReports) -> bool {
    m.verdict == Verdict::Agreed
}

fn not_counted(r: &CompetitionRecord) -> Vec<&MatchReports> {
    r.reports
        .iter()
        .filter(|m| matches!(m.verdict, Verdict::Disputed | Verdict::Rejected))
        .collect()
}

fn score_line(m: &MatchReports) -> Value {
    m.score
        .map_or(Value::Null, |(h, a)| json!({"home": h, "away": a}))
}

/// Scorers of an agreed record, as the clients named them: a squad slot of a
/// player's side.
fn scorers(r: &CompetitionRecord, m: &MatchReports) -> Vec<Value> {
    let mut out = Vec::new();
    for side in [&m.home, &m.away] {
        let mut slots: Vec<(u8, u32)> = Vec::new();
        for rep in &side.reports {
            if let Report::Goal { scorer } = rep {
                match slots.iter_mut().find(|(s, _)| s == scorer) {
                    Some((_, n)) => *n += 1,
                    None => slots.push((*scorer, 1)),
                }
            }
        }
        for (slot, goals) in slots {
            out.push(json!({
                "player": name_of(r, side.profile),
                "profile": side.profile.get(),
                "slot": if slot == NO_SLOT { Value::Null } else { json!(slot) },
                "unattributed": slot == NO_SLOT,
                "goals": goals,
            }));
        }
    }
    out
}

/// One match record as the public sees it. The scorers are shown for an
/// agreed record only: for a disputed one they are unverified claims.
fn match_json(r: &CompetitionRecord, m: &MatchReports) -> Value {
    json!({
        "number": m.number,
        "state": m.verdict.word(),
        "reason": m.reason,
        "countedInTotals": counted(m),
        "home": name_of(r, m.home.profile),
        "homeId": m.home.profile.get(),
        "away": name_of(r, m.away.profile),
        "awayId": m.away.profile.get(),
        "score": score_line(m),
        "scorers": if counted(m) { scorers(r, m) } else { Vec::new() },
    })
}

fn disputed_json(r: &CompetitionRecord, only: Option<pes_world::ProfileId>) -> Value {
    let list: Vec<Value> = not_counted(r)
        .into_iter()
        .filter(|m| only.is_none_or(|p| m.has(p)))
        .map(|m| match_json(r, m))
        .collect();
    json!({
        "count": list.len(),
        "note": note(list.len()),
        "matches": list,
    })
}

fn note(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "1 disputed match not counted".into(),
        n => format!("{n} disputed matches not counted"),
    }
}

/// `GET /competitions`.
pub fn list_json(all: &[CompetitionRecord], pool: Option<&str>) -> Value {
    let rows: Vec<Value> = (0..all.len())
        .filter(|i| pool.is_none_or(|p| all[*i].title == p))
        .map(|i| {
            let r = &all[i];
            let bad = not_counted(r).len();
            json!({
                "id": address(all, i),
                "title": r.title,
                "competition": r.compe,
                "finished": r.finished,
                "entrants": r.entrants.len(),
                "matchRecords": r.reports.len(),
                "disputed": {"count": bad, "note": note(bad)},
            })
        })
        .collect();
    json!({"competitions": rows})
}

/// `GET /competitions/<title>/<id>`.
pub fn detail_json(all: &[CompetitionRecord], path: &str) -> Option<Value> {
    let r = find(all, path)?;
    let standings: Vec<Value> = r
        .qualifying_table()
        .iter()
        .map(|row| {
            json!({
                "rank": row.rank, "profile": row.profile.get(), "name": row.name,
                "played": row.played, "won": row.won, "drawn": row.drawn, "lost": row.lost,
                "goalsFor": row.goals_for, "goalsAgainst": row.goals_against,
                "points": row.points,
            })
        })
        .collect();
    let players: Vec<Value> = r
        .entrants
        .iter()
        .map(|e| {
            let t = r.tallies.totals(e.profile);
            let bad = not_counted(r)
                .into_iter()
                .filter(|m| m.has(e.profile))
                .count();
            json!({
                "profile": e.profile.get(), "name": e.name,
                "goals": t.goals, "assists": t.assists,
                "yellows": t.yellows, "reds": t.reds, "matches": t.matches,
                "disputed": {"count": bad, "note": note(bad)},
            })
        })
        .collect();
    let mut top: Vec<_> = r.tallies.slots.iter().filter(|s| s.goals > 0).collect();
    top.sort_by(|a, b| b.goals.cmp(&a.goals).then(b.assists.cmp(&a.assists)));
    let top: Vec<Value> = top
        .into_iter()
        .take(20)
        .map(|s| {
            json!({
                "player": name_of(r, s.profile), "profile": s.profile.get(),
                "slot": s.slot, "goals": s.goals, "assists": s.assists,
            })
        })
        .collect();
    Some(json!({
        "id": path,
        "title": r.title,
        "competition": r.compe,
        "finished": r.finished,
        "standings": standings,
        "standingsSource": "scores recorded by the server for each room",
        "players": players,
        "topScorers": top,
        "totalsCount": "agreed match records only",
        "matches": r.reports.iter().map(|m| match_json(r, m)).collect::<Vec<_>>(),
        "disputed": disputed_json(r, None),
    }))
}

/// A profile's tallies and disputed records, across the competitions it is in.
pub fn profile_json(all: &[CompetitionRecord], profile: pes_world::ProfileId) -> Value {
    let mut rows = Vec::new();
    let mut bad_total = 0;
    for (i, r) in all.iter().enumerate() {
        if r.entrant(profile).is_none() {
            continue;
        }
        let t = r.tallies.totals(profile);
        let d = disputed_json(r, Some(profile));
        bad_total += d["count"].as_u64().unwrap_or(0);
        rows.push(json!({
            "id": address(all, i), "title": r.title, "competition": r.compe,
            "goals": t.goals, "assists": t.assists, "yellows": t.yellows,
            "reds": t.reds, "matches": t.matches,
            "disputed": d,
        }));
    }
    json!({
        "competitions": rows,
        "disputedCount": bad_total,
        "disputedNote": note(bad_total as usize),
    })
}

// --- HTML ---------------------------------------------------------------

fn state_label(m: &MatchReports) -> String {
    match m.verdict {
        Verdict::Agreed => "Agreed".into(),
        Verdict::Disputed => format!("<strong>Disputed</strong>: {}", esc(&m.reason)),
        Verdict::Rejected => format!("<strong>Rejected</strong>: {}", esc(&m.reason)),
        Verdict::Open => "Open".into(),
    }
}

fn match_rows(r: &CompetitionRecord) -> String {
    r.reports
        .iter()
        .map(|m| {
            let score = m
                .score
                .map_or("-".to_string(), |(h, a)| format!("{h}-{a}"));
            let who = if counted(m) {
                scorers(r, m)
                    .iter()
                    .map(|s| {
                        format!(
                            "{} {}{}",
                            esc(s["player"].as_str().unwrap_or("")),
                            if s["unattributed"].as_bool() == Some(true) {
                                "scorer not named".to_string()
                            } else {
                                format!("slot {}", s["slot"])
                            },
                            if s["goals"].as_u64() > Some(1) {
                                format!(" x{}", s["goals"])
                            } else {
                                String::new()
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                String::new()
            };
            format!(
                "<tr id=\"m{n}\"><td>{n}</td><td>{h} v {a}</td><td>{score}</td><td>{state}</td><td>{who}</td></tr>",
                n = m.number,
                h = esc(&name_of(r, m.home.profile)),
                a = esc(&name_of(r, m.away.profile)),
                state = state_label(m),
            )
        })
        .collect()
}

/// `GET /competitions` as a page body.
pub fn list_body(all: &[CompetitionRecord], pool: Option<&str>) -> String {
    let rows: String = (0..all.len())
        .filter(|i| pool.is_none_or(|p| all[*i].title == p))
        .map(|i| {
            let r = &all[i];
            let bad = not_counted(r).len();
            format!(
                "<tr><td><a href=\"/competition/{id}\">{t} cup {c}</a></td><td>{e}</td><td>{f}</td><td>{n}</td></tr>",
                id = address(all, i),
                t = esc(&crate::web_public::pool_label(&r.title)),
                c = r.compe,
                e = r.entrants.len(),
                f = if r.finished { "Finished" } else { "Running" },
                n = esc(&note(bad)),
            )
        })
        .collect();
    if rows.is_empty() {
        return "<p>No competitions yet.</p>".into();
    }
    format!("<table><tr><th>Competition</th><th>Entrants</th><th>State</th><th>Reports</th></tr>{rows}</table>")
}

/// `GET /competition/<title>/<id>` as a page body.
pub fn detail_body(all: &[CompetitionRecord], path: &str) -> Option<String> {
    let r = find(all, path)?;
    let table: String = r
        .qualifying_table()
        .iter()
        .map(|row| {
            format!(
                "<tr><td>{}</td><td><a href=\"/player/{}\">{}</a></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                row.rank,
                row.profile.get(),
                esc(&row.name),
                row.played,
                row.goals_for as i64 - row.goals_against as i64,
                row.points
            )
        })
        .collect();
    let bad = not_counted(r).len();
    let flag = if bad == 0 {
        String::new()
    } else {
        format!(
            "<p><strong>{}</strong>, see <a href=\"#records\">the records</a>.</p>",
            esc(&note(bad))
        )
    };
    let mut slots: Vec<_> = r.tallies.slots.iter().collect();
    slots.sort_by(|a, b| b.goals.cmp(&a.goals).then(b.assists.cmp(&a.assists)));
    let tallies: String = slots
        .iter()
        .map(|s| {
            format!(
                "<tr><td><a href=\"/player/{}\">{}</a></td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                s.profile.get(),
                esc(&name_of(r, s.profile)),
                s.slot,
                s.goals,
                s.assists,
                s.yellows,
                s.reds
            )
        })
        .collect();
    Some(format!(
        "<h2>Standings</h2><p>From the scores the server recorded for each match.</p>\
         <table><tr><th>#</th><th>Player</th><th>Played</th><th>GD</th><th>Points</th></tr>{table}</table>\
         <h2>Top scorers and tallies</h2><p>Agreed match records only.</p>{flag}\
         <table><tr><th>Player</th><th>Slot</th><th>Goals</th><th>Assists</th><th>Yellows</th><th>Reds</th></tr>{tallies}</table>\
         <h2 id=\"records\">Match records</h2>\
         <table><tr><th>#</th><th>Match</th><th>Score</th><th>State</th><th>Scorers</th></tr>{rows}</table>",
        rows = match_rows(r),
    ))
}

/// The tallies block of a player page.
pub fn profile_body(all: &[CompetitionRecord], profile: pes_world::ProfileId) -> String {
    let v = profile_json(all, profile);
    let Some(rows) = v["competitions"].as_array().filter(|a| !a.is_empty()) else {
        return String::new();
    };
    let lines: String = rows
        .iter()
        .map(|c| {
            let d = &c["disputed"];
            format!(
                "<tr><td><a href=\"/competition/{id}\">{id}</a></td><td>{g}</td><td>{a}</td><td>{y}</td><td>{r}</td><td>{m}</td><td>{n}</td></tr>",
                id = esc(c["id"].as_str().unwrap_or("")),
                g = c["goals"], a = c["assists"], y = c["yellows"], r = c["reds"], m = c["matches"],
                n = if d["count"].as_u64() > Some(0) {
                    format!("<a href=\"/competition/{}#records\">{}</a>", esc(c["id"].as_str().unwrap_or("")), esc(d["note"].as_str().unwrap_or("")))
                } else { String::new() },
            )
        })
        .collect();
    format!("<h2>Competitions</h2><table><tr><th>Competition</th><th>Goals</th><th>Assists</th><th>Yellows</th><th>Reds</th><th>Matches</th><th></th></tr>{lines}</table><p>Agreed match records only.</p>")
}

// --- Admin ----------------------------------------------------------------

fn reports_dump(side: &pes_world::competition_reports::SideReports) -> String {
    let lines: Vec<String> = side
        .reports
        .iter()
        .map(|r| match r {
            Report::Summary {
                slot,
                first,
                second,
                ..
            } => format!("Summary slot {slot} {first} {second}"),
            other => format!("{other:?}"),
        })
        .collect();
    format!(
        "<li>Sender profile {} ({} reports){}<pre>{}</pre></li>",
        side.profile.get(),
        side.reports.len(),
        side.tainted
            .map_or(String::new(), |t| format!(", refused: {}", esc(t.words()))),
        esc(&lines.join("\n")),
    )
}

/// The admin list of disputed and rejected records, with the raw reports and
/// an accept and a void form each.
pub fn admin_body(
    all: &[CompetitionRecord],
    csrf: &str,
    wanted: Option<pes_proto::Title>,
) -> String {
    let flagged = |r: &&CompetitionRecord| !not_counted(r).is_empty() || !r.rejections.is_empty();
    let present =
        crate::web::ui::games_present(all.iter().filter(flagged).map(|r| r.title.as_str()));
    let head = format!(
        "{}{}",
        crate::web::ui::games_line("PES 5, WE9, PES 6 and WE 2007"),
        crate::web::ui::game_filter("/admin/competition-reports", &present, wanted, &[])
    );
    let mut out = String::new();
    for r in all
        .iter()
        .filter(|r| wanted.is_none_or(|w| w.as_str() == r.title))
    {
        let rejected = r.rejections.len();
        for m in not_counted(r) {
            out.push_str(&format!(
                "<div class=\"card\"><h2>{t} cup {c}, match {n}: {state}</h2><p>{h} v {a}, score {score}. Reason: {reason}</p>\
                 <ul>{hs}{as_}</ul>\
                 <form method=\"post\" action=\"/admin/competitions\" style=\"display:inline\">{csrf}\
                 <input type=\"hidden\" name=\"title\" value=\"{tv}\"><input type=\"hidden\" name=\"compe\" value=\"{c}\">\
                 <input type=\"hidden\" name=\"report\" value=\"{n}\"><input type=\"hidden\" name=\"action\" value=\"accept-report\">\
                 <button type=\"submit\">Count this record</button></form> \
                 <form method=\"post\" action=\"/admin/competitions\" style=\"display:inline\">{csrf}\
                 <input type=\"hidden\" name=\"title\" value=\"{tv}\"><input type=\"hidden\" name=\"compe\" value=\"{c}\">\
                 <input type=\"hidden\" name=\"report\" value=\"{n}\"><input type=\"hidden\" name=\"action\" value=\"void-report\">\
                 <button type=\"submit\">Void</button></form></div>",
                t = esc(&crate::web::ui::game_name(&r.title)),
                tv = esc(&r.title),
                c = r.compe,
                n = m.number,
                state = m.verdict.word(),
                h = esc(&name_of(r, m.home.profile)),
                a = esc(&name_of(r, m.away.profile)),
                score = m.score.map_or("-".into(), |(h, a)| format!("{h}-{a}")),
                reason = esc(&m.reason),
                hs = reports_dump(&m.home),
                as_ = reports_dump(&m.away),
            ));
        }
        if rejected > 0 {
            let lines: String = r
                .rejections
                .iter()
                .map(|x| {
                    format!(
                        "<li>Profile {}: {}</li>",
                        x.profile.get(),
                        esc(x.why.words())
                    )
                })
                .collect();
            out.push_str(&format!(
                "<div class=\"card\"><h2>{} cup {}: reports refused outside a match</h2><ul>{lines}</ul></div>",
                esc(&crate::web::ui::game_name(&r.title)),
                r.compe
            ));
        }
    }
    if out.is_empty() {
        out.push_str(
            "<div class=\"card\"><p>No disputed or rejected competition reports.</p></div>",
        );
    }
    format!("{head}{out}")
}
