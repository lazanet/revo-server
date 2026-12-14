//! The Master League transfer centre: the recent signings and releases of
//! Master League Online clubs (PES 2011 to PES 2014) and the signing window.
//!
//! READ from `pes_era_keyvalue::pes2013_ml`: every club keeps its last
//! [`ml::TRADES_KEPT`] trades (`Trade`: when, signed or sold, the player id,
//! the price), the handler refuses a signing once a club has made
//! [`ml::WEEKLY_SIGNINGS`] in the window, and the window is Monday 00:00 UTC
//! to the next Monday. PES 2011 to PES 2014 share that handler, so the same
//! limit applies to all four. PES 2014 prices a signing in capacity points.
//!
//! Names come from the player table of the install `[pes2011]`..`[pes2014]`
//! `game_dir` names (`ml_names`); an id the table lacks is `Player <id>`.
//! **Seam:** no position is read for a Master League player (the server loads
//! names only), so the positions column is empty until a title's position
//! table is read from its install. A club only remembers its last 30 trades,
//! so the feed is the recent past, not a ledger.

use pes_era_keyvalue::pes2013_ml::{self as ml, Club};
use pes_proto::Title;
use serde_json::{json, Value};

use crate::web_clubs::ClubsView;
use crate::web_site::{pager, span};

/// The titles with a Master League Online club, in menu order.
pub const ML_TITLES: [Title; 4] = [
    Title::Pes2011,
    Title::Pes2012,
    Title::Pes2013,
    Title::Pes2014,
];

fn club_key(title: Title) -> &'static str {
    if title == Title::Pes2014 {
        ml::PES2014_CLUB_KEY
    } else {
        ml::CLUB_KEY
    }
}

/// The unit a title's fee is counted in.
fn unit(title: Title) -> &'static str {
    if title == Title::Pes2014 {
        "capacity"
    } else {
        "funds"
    }
}

/// Every club of `titles` that has played the Master League, with its title.
fn clubs(view: Option<&ClubsView>, titles: &[Title]) -> Vec<(Title, Club)> {
    let mut out = Vec::new();
    let Some(view) = view else { return out };
    for &title in titles {
        for (_, fields) in view.settings.every_in(club_key(title), title.as_str()) {
            if !fields.is_empty() {
                out.push((title, Club::from_fields(&fields)));
            }
        }
    }
    out
}

/// The titles `pool` (a ranking pool, from `?title=`) selects among the
/// Master League titles; all of them for none.
pub fn titles_for(pool: Option<&str>) -> Vec<Title> {
    ML_TITLES
        .iter()
        .copied()
        .filter(|t| pool.is_none_or(|p| pes_world::records::ranking_pool(t.as_str()) == p))
        .collect()
}

/// The Master League titles this deployment serves that `pool` selects.
pub fn served(config: &crate::config::Config, pool: Option<&str>) -> Vec<Title> {
    titles_for(pool)
        .into_iter()
        .filter(|t| crate::client_config::serves_title(config, *t))
        .collect()
}

/// The ranking pools of the Master League titles this deployment serves.
pub fn served_pools(config: &crate::config::Config) -> Vec<&'static str> {
    served(config, None)
        .into_iter()
        .map(|t| pes_world::records::ranking_pool(t.as_str()))
        .collect()
}

/// `?type=`: `signing` or `release`, anything else is no filter.
pub fn kind_of(query: &std::collections::HashMap<String, String>) -> Option<&'static str> {
    match query.get("type").map(String::as_str) {
        Some("signing") => Some("signing"),
        Some("release") => Some("release"),
        _ => None,
    }
}

/// `/transfers/recent`: the signing window, and one page of signings and
/// releases, newest first. `kind` is `signing` or `release` to narrow it.
pub fn feed_json(
    view: Option<&ClubsView>,
    titles: &[Title],
    kind: Option<&str>,
    now: i64,
    page: usize,
    limit: usize,
) -> Value {
    let all = clubs(view, titles);
    let (start, end) = ml::signing_window(now);
    let mut used_total = 0i64;
    let mut closest: Vec<(i64, &str, Title)> = Vec::new();
    let mut rows: Vec<(i64, Value)> = Vec::new();
    for (title, club) in &all {
        let used = ml::WEEKLY_SIGNINGS - club.signings_left(now);
        used_total += used;
        if used > 0 {
            closest.push((used, club.name.as_str(), *title));
        }
        for t in &club.trades {
            let signing = !t.sold;
            if kind.is_some_and(|k| (k == "signing") != signing) {
                continue;
            }
            rows.push((
                t.date,
                json!({
                    "at": crate::web::utc_time(t.date),
                    "agoSeconds": (now - t.date).max(0),
                    "title": pes_world::records::ranking_pool(title.as_str()),
                    "type": if signing { "signing" } else { "release" },
                    "player": view.map_or_else(
                        || format!("Player {}", t.gameplayer_id),
                        |v| v.names.player(*title, t.gameplayer_id),
                    ),
                    // Not read for any Master League player; see the module doc.
                    "positions": Value::Null,
                    "club": club.name,
                    "fee": t.price,
                    "feeUnit": unit(*title),
                }),
            ));
        }
    }
    rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    closest.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    let total = rows.len();
    let from = page.saturating_mul(limit);
    let shown: Vec<Value> = rows
        .into_iter()
        .skip(from)
        .take(limit)
        .map(|(_, v)| v)
        .collect();
    json!({
        "window": {
            "start": crate::web::utc_time(start),
            "end": crate::web::utc_time(end),
            "endsInSeconds": (end - now).max(0),
            "limitPerClub": ml::WEEKLY_SIGNINGS,
            "signingsUsed": used_total,
            "clubs": all.len(),
            "closestToLimit": closest.iter().take(10).map(|(used, club, title)| json!({
                "club": club,
                "title": pes_world::records::ranking_pool(title.as_str()),
                "used": used,
            })).collect::<Vec<_>>(),
        },
        "transfers": shown,
        "page": page,
        "perPage": limit,
        "total": total,
        "hasMore": from.saturating_add(limit) < total,
    })
}

/// The table of signings and releases from [`feed_json`], or a line saying
/// there are none.
pub fn feed_table(v: &Value) -> String {
    use crate::web::esc;
    let rows: String = v["transfers"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|t| {
                    let positions = t["positions"]
                        .as_array()
                        .map(|p| {
                            p.iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        })
                        .unwrap_or_default();
                    format!(
                        "<tr><td>{} ({} ago)</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{} {}</td></tr>",
                        esc(t["at"].as_str().unwrap_or("")),
                        span(t["agoSeconds"].as_i64().unwrap_or(0)),
                        esc(&crate::web_public::pool_label(t["title"].as_str().unwrap_or(""))),
                        if t["type"] == "signing" { "Signing" } else { "Release" },
                        esc(t["player"].as_str().unwrap_or("")),
                        esc(&positions),
                        esc(t["club"].as_str().unwrap_or("")),
                        t["fee"],
                        esc(t["feeUnit"].as_str().unwrap_or("")),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        "<p>No signings or releases yet</p>".to_string()
    } else {
        format!(
            "<div class=\"scroll\"><table><tr><th>When</th><th>Game</th><th>Type</th><th>Player</th><th>Positions</th><th>Club</th><th>Fee</th></tr>{rows}</table></div>"
        )
    }
}

/// The `/transfers` page body from [`feed_json`].
pub fn body(v: &Value, pool: Option<&str>, kind: Option<&str>) -> String {
    use crate::web::esc;
    let w = &v["window"];
    let cards = format!(
        "<div class=\"cards\">\
         <div class=\"card\"><span class=\"k\">Signing window</span><span class=\"v\">Ends in {}</span><span class=\"n\">{} to {}</span></div>\
         <div class=\"card\"><span class=\"k\">Signings this window</span><span class=\"v\">{}</span><span class=\"n\">{} clubs, {} each at most</span></div>\
         </div>",
        span(w["endsInSeconds"].as_i64().unwrap_or(0)),
        esc(w["start"].as_str().unwrap_or("")),
        esc(w["end"].as_str().unwrap_or("")),
        w["signingsUsed"],
        w["clubs"],
        w["limitPerClub"],
    );
    let closest: String = w["closestToLimit"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| {
                    format!(
                        "<tr><td>{}</td><td>{}</td><td>{} of {}</td></tr>",
                        esc(c["club"].as_str().unwrap_or("")),
                        esc(&crate::web_public::pool_label(
                            c["title"].as_str().unwrap_or("")
                        )),
                        c["used"],
                        w["limitPerClub"],
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let used = if closest.is_empty() {
        String::new()
    } else {
        format!(
            "<h2>Signings used</h2><div class=\"scroll\"><table><tr><th>Club</th><th>Game</th><th>Used</th></tr>{closest}</table></div>"
        )
    };
    let feed = feed_table(v);
    let params = [
        ("title", pool.unwrap_or_default().to_string()),
        ("type", kind.unwrap_or_default().to_string()),
    ];
    let filter = format!(
        "<p><a href=\"/transfers{}\">All</a> <a href=\"/transfers?type=signing{}\">Signings</a> <a href=\"/transfers?type=release{}\">Releases</a></p>",
        pool.map_or(String::new(), |p| format!("?title={p}")),
        pool.map_or(String::new(), |p| format!("&title={p}")),
        pool.map_or(String::new(), |p| format!("&title={p}")),
    );
    format!(
        "{cards}{filter}<h2>Recent transfers</h2>{feed}{}{used}",
        pager(
            "/transfers",
            &params,
            v["page"].as_u64().unwrap_or(0) as usize,
            v["hasMore"].as_bool().unwrap_or(false),
        )
    )
}
