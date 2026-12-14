//! The public community pages that sit beside the stats service: the status
//! block, paginated live and finished matches, the transfer centre, the
//! and the home page that
//! stacks them. Everything here is behind `[web] public_stats`, answers
//! before any session exists, and shows names and results only: never an
//! address, an account or an admin-only detail.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_service_gate::http::HttpResponse;
use pes_world::command::Event;
use pes_world::world::PublicLobby;
use serde_json::{json, Value};

use crate::live_centre::{LiveFeed, TeamNames};
use crate::web_public::{fixed_scale, lobby_pool, pool_label, Standing, DIVISION_NAMES};

/// Rows a list page holds when `?limit=` does not say.
pub const PAGE_ROWS: usize = 25;
/// The most rows a list page holds.
pub const PAGE_ROWS_MAX: usize = 100;

/// The build the running binary came from: the crate version and, where the
/// build could name one, a commit or `PES_BUILD_ID`.
pub fn build() -> (&'static str, Option<&'static str>) {
    (env!("CARGO_PKG_VERSION"), option_env!("PES_BUILD_ID"))
}

/// Seconds without a World publish after which the server is called
/// degraded. The World publishes once a second (**chosen**: ten missed
/// publishes is a stall, not a slow turn).
const STALL_SECS: i64 = 10;

/// Rooms with a match under way, in every lobby. A count only: a lobby that
/// hides its matches (`show_matches = false`) still adds to the number and
/// lists nothing.
pub fn matches_in_progress(lobbies: &[PublicLobby]) -> usize {
    lobbies
        .iter()
        .flat_map(|l| l.rooms.iter())
        .filter(|r| r.game.is_some())
        .count()
}

/// `/status`: health, uptime, build, players, matches, the queue and the
/// relays, as JSON. `status` is `starting` before the World's first publish,
/// `degraded` when it has stalled or a configured endpoint is down, else `ok`.
pub fn status_json(lobbies: &[PublicLobby], feed: &LiveFeed, now: i64) -> Value {
    let counts = feed.counts(now);
    let endpoints = feed.endpoints();
    let up = endpoints.iter().filter(|e| e.up).count();
    let health = match counts.quiet_for {
        None => "starting",
        Some(q) if q > STALL_SECS => "degraded",
        _ if up < endpoints.len() => "degraded",
        _ => "ok",
    };
    let (version, id) = build();
    let waiting: usize = counts.queue.values().sum();
    json!({
        "status": health,
        "uptimeSeconds": (now - counts.started).max(0),
        "build": { "version": version, "id": id },
        "players": { "online": counts.online, "peak": counts.peak },
        "matches": { "inProgress": matches_in_progress(lobbies) },
        "queue": { "waiting": waiting, "byTitle": counts.queue },
        "relays": {
            "up": up,
            "configured": endpoints.len(),
            "endpoints": endpoints.iter().map(|e| json!({
                "kind": e.kind, "name": e.name, "up": e.up,
            })).collect::<Vec<_>>(),
        },
    })
}

/// `2d 3h`, `3h 4m`, `4m 5s` or `5s`: the two largest units.
pub fn span(secs: i64) -> String {
    let s = secs.max(0);
    let (d, h, m, r) = (s / 86_400, s / 3600 % 24, s / 60 % 60, s % 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {r}s")
    } else {
        format!("{r}s")
    }
}

/// The status block as HTML, from [`status_json`]'s value.
pub fn status_block(v: &Value) -> String {
    use crate::web::esc;
    let health = v["status"].as_str().unwrap_or("starting");
    let label = match health {
        "ok" => "Online",
        "degraded" => "Degraded",
        _ => "Starting",
    };
    let build = match v["build"]["id"].as_str() {
        Some(id) => format!("{} ({})", v["build"]["version"].as_str().unwrap_or(""), id),
        None => v["build"]["version"].as_str().unwrap_or("").to_string(),
    };
    let card = |name: &str, value: String, note: String| {
        format!(
            "<div class=\"card\"><span class=\"k\">{}</span><span class=\"v\">{}</span><span class=\"n\">{}</span></div>",
            esc(name),
            esc(&value),
            esc(&note)
        )
    };
    let relays = &v["relays"];
    let relay_value = if relays["configured"].as_u64().unwrap_or(0) == 0 {
        "None".to_string()
    } else {
        format!("{} of {}", relays["up"], relays["configured"])
    };
    let server = format!(
        "<div class=\"card {health}\"><span class=\"k\">Server</span><span class=\"v\">{label}</span><span class=\"n\"></span></div>"
    );
    let cards = [
        server,
        card(
            "Uptime",
            span(v["uptimeSeconds"].as_i64().unwrap_or(0)),
            format!("Build {build}"),
        ),
        card(
            "Players online",
            v["players"]["online"].to_string(),
            format!("Peak {} since restart", v["players"]["peak"]),
        ),
        card(
            "Matches in progress",
            v["matches"]["inProgress"].to_string(),
            String::new(),
        ),
        card(
            "Waiting for a match",
            v["queue"]["waiting"].to_string(),
            String::new(),
        ),
        card("Relays up", relay_value, String::new()),
    ];
    format!(
        "<div class=\"cards\" id=\"status\">{}</div>",
        cards.concat()
    )
}

/// `?page=` (0-based) and `?limit=` of a list.
pub fn page_of(query: &std::collections::HashMap<String, String>) -> (usize, usize) {
    let num = |k: &str| query.get(k).and_then(|v| v.trim().parse::<usize>().ok());
    (
        num("page").unwrap_or(0).min(10_000),
        num("limit").unwrap_or(PAGE_ROWS).clamp(1, PAGE_ROWS_MAX),
    )
}

/// The Newer and Older links of a list at `path`, keeping `params` (the
/// query's other pairs, percent-encoded here). Nothing when both are absent.
pub fn pager(path: &str, params: &[(&str, String)], page: usize, has_more: bool) -> String {
    let link = |to: usize, label: &str| {
        let mut q: Vec<String> = params
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| format!("{k}={}", crate::steam_openid::percent_encode(v)))
            .collect();
        if to > 0 {
            q.push(format!("page={to}"));
        }
        let q = if q.is_empty() {
            String::new()
        } else {
            format!("?{}", q.join("&"))
        };
        format!("<a href=\"{path}{q}\">{label}</a>")
    };
    let newer = if page > 0 {
        link(page - 1, "Newer")
    } else {
        String::new()
    };
    let older = if has_more {
        link(page + 1, "Older")
    } else {
        String::new()
    };
    if newer.is_empty() && older.is_empty() {
        return String::new();
    }
    format!("<p class=\"pager\">{newer}{older}</p>")
}

/// Matches being played now, newest kick-off first, one page of them as
/// JSON. A lobby with `show_matches = false` lists none. `mode` is the
/// lobby's `ranked` flag (INFERRED: the room's own ranking is decided when
/// the match ends), `platform` is `PC`, the only platform any title here is
/// played on (**chosen**, as on the finished list).
pub fn live_matches_json(
    lobbies: &[PublicLobby],
    teams: &TeamNames,
    pool: Option<&str>,
    now: i64,
    page: usize,
    limit: usize,
) -> Value {
    let mut rows: Vec<(i64, Value)> = Vec::new();
    for l in lobbies
        .iter()
        .filter(|l| l.flags.show_matches && pool.is_none_or(|p| lobby_pool(l) == p))
    {
        let p = lobby_pool(l);
        for r in &l.rooms {
            let Some(g) = &r.game else { continue };
            rows.push((
                g.started_at,
                json!({
                    "title": p,
                    "game": l.title.spec().display,
                    "lobby": l.name,
                    "room": r.name,
                    "mode": if l.flags.ranked { "ranked" } else { "friendly" },
                    "platform": "PC",
                    "homeMembers": g.home,
                    "awayMembers": g.away,
                    "homeTeam": teams.label(p, g.home_team),
                    "awayTeam": teams.label(p, g.away_team),
                    "scoreHome": g.score.0,
                    "scoreAway": g.score.1,
                    "clock": g.clock,
                    // Zero where the kick-off was not seen.
                    "playingForSeconds": (g.started_at > 0).then(|| (now - g.started_at).max(0)),
                }),
            ));
        }
    }
    // Newest kick-off first; one whose kick-off is unknown goes last.
    rows.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let total = rows.len();
    let from = page.saturating_mul(limit);
    let shown: Vec<Value> = rows
        .into_iter()
        .skip(from)
        .take(limit)
        .map(|(_, v)| v)
        .collect();
    json!({
        "matches": shown,
        "page": page,
        "perPage": limit,
        "total": total,
        "hasMore": from.saturating_add(limit) < total,
    })
}

/// The live matches page body from [`live_matches_json`].
pub fn live_matches_body(v: &Value, path: &str, pool: Option<&str>) -> String {
    let params: Vec<(&str, String)> = vec![("title", pool.unwrap_or_default().to_string())];
    format!(
        "{}{}",
        live_matches_table(v),
        pager(
            path,
            &params,
            v["page"].as_u64().unwrap_or(0) as usize,
            v["hasMore"].as_bool().unwrap_or(false),
        )
    )
}

/// The table of matches in play from [`live_matches_json`], or a line saying
/// there are none.
pub fn live_matches_table(v: &Value) -> String {
    use crate::web::esc;
    let side = |m: &Value, members: &str, team: &str| {
        let who: Vec<&str> = m[members]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let who = if who.is_empty() {
            "-".to_string()
        } else {
            who.join(" + ")
        };
        match m[team].as_str().filter(|t| !t.is_empty()) {
            Some(t) => format!("{} ({})", esc(&who), esc(t)),
            None => esc(&who),
        }
    };
    let rows: String = v["matches"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|m| {
                    format!(
                        "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}-{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                        esc(m["game"].as_str().unwrap_or("")),
                        if m["mode"] == "ranked" { "Ranked" } else { "Friendly" },
                        side(m, "homeMembers", "homeTeam"),
                        m["scoreHome"],
                        m["scoreAway"],
                        side(m, "awayMembers", "awayTeam"),
                        m["playingForSeconds"].as_i64().map(span).unwrap_or_default(),
                        esc(m["platform"].as_str().unwrap_or("")),
                        esc(&format!(
                            "{} / {}",
                            m["lobby"].as_str().unwrap_or(""),
                            m["room"].as_str().unwrap_or("")
                        )),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        "<p>No matches in play</p>".to_string()
    } else {
        format!(
            "<div class=\"scroll\"><table><tr><th>Game</th><th>Mode</th><th>Home</th><th>Score</th><th>Away</th><th>Playing for</th><th>Platform</th><th>Room</th></tr>{rows}</table></div>"
        )
    }
}

/// A country's flag as the two regional-indicator symbols its ISO 3166
/// alpha-2 code spells, or nothing for anything else.
pub fn flag(code: &str) -> String {
    let code = code.trim();
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
        return String::new();
    }
    code.bytes()
        .map(|b| char::from_u32(0x1F1E6 + u32::from(b.to_ascii_uppercase() - b'A')).unwrap_or(' '))
        .collect()
}

/// A division's label: the PES5/PES6 names for the points-scale titles, the
/// number (1 is the top) for the rest.
fn division_label(s: &Standing, rules: &pes_world::standings::DivisionRules) -> String {
    if fixed_scale(s.pool) {
        s.division
            .and_then(|d| DIVISION_NAMES.get(usize::from(d)))
            .map_or_else(|| "-".to_string(), |n| (*n).to_string())
    } else {
        rules.placed(s.stats.standing).division.to_string()
    }
}

/// What `?division=` asks of a title: a PES5/PES6 name (`A`, `3B`, `3A`, `2`,
/// `1`) or a key-value division number. A value that is neither matches
/// nothing.
fn division_is(wanted: &str, label: &str) -> bool {
    wanted.eq_ignore_ascii_case(label)
}

/// One leaderboard filter: `?title=` (as a pool), `?division=`, `?country=`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardFilter {
    pub division: Option<String>,
}

impl BoardFilter {
    pub fn from_query(query: &std::collections::HashMap<String, String>) -> Self {
        Self {
            division: query
                .get("division")
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty() && d.len() <= 8),
        }
    }
}

/// The leaderboard as JSON rows: each title's players by rank, narrowed to
/// `pool` and the filter's division, one page of them. The country is the
/// account's site-side code (none where the account set no country).
pub fn leaderboard_json(
    all: &[Standing],
    countries: &std::collections::HashMap<i32, String>,
    rules: &pes_world::standings::DivisionRules,
    pool: Option<&str>,
    filter: &BoardFilter,
    page: usize,
    limit: usize,
) -> Value {
    let rows: Vec<&Standing> = all
        .iter()
        .filter(|s| pool.is_none_or(|p| s.pool == p))
        .filter(|s| {
            filter
                .division
                .as_deref()
                .is_none_or(|d| division_is(d, &division_label(s, rules)))
        })
        .collect();
    let total = rows.len();
    let from = page.saturating_mul(limit);
    let shown: Vec<Value> = rows
        .into_iter()
        .skip(from)
        .take(limit)
        .map(|s| {
            // A code no longer offered (XK) reads as no country, as on the panel.
            let country = countries
                .get(&s.profile)
                .cloned()
                .filter(|c| !c.eq_ignore_ascii_case("XK"));
            json!({
                "rank": s.rank,
                "title": s.pool,
                "profile": s.profile,
                "name": s.name,
                "country": country,
                "flag": country.as_deref().map(flag).filter(|f| !f.is_empty()),
                "points": s.points,
                "division": division_label(s, rules),
                "played": s.stats.won + s.stats.drawn + s.stats.lost,
                "won": s.stats.won,
                "drawn": s.stats.drawn,
                "lost": s.stats.lost,
                "disconnects": s.stats.disconnects,
            })
        })
        .collect();
    json!({
        "players": shown,
        "page": page,
        "perPage": limit,
        "total": total,
        "hasMore": from.saturating_add(limit) < total,
    })
}

/// The leaderboard table from [`leaderboard_json`]'s rows.
pub fn leaderboard_table(v: &Value) -> String {
    use crate::web::esc;
    let rows: String = v["players"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|p| {
                    let country = match (p["flag"].as_str(), p["country"].as_str()) {
                        (Some(_), Some(c)) => {
                            format!("{}{}", crate::web::flags::flag_img(c), esc(c))
                        }
                        (None, Some(c)) => esc(c),
                        _ => String::new(),
                    };
                    let pool = p["title"].as_str().unwrap_or("");
                    format!(
                        "<tr><td>{}</td><td>{}<a href=\"/player/{}\">{}</a></td><td>{}</td><td>{}</td><td>{}</td><td>{}/{}/{}</td></tr>",
                        p["rank"],
                        crate::web_public::avatar_img(pool, p["profile"].as_i64().unwrap_or(0) as i32),
                        p["profile"],
                        esc(p["name"].as_str().unwrap_or("")),
                        country,
                        p["points"],
                        esc(p["division"].as_str().unwrap_or("")),
                        p["won"],
                        p["drawn"],
                        p["lost"],
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        return "<p>No ranked players yet</p>".to_string();
    }
    format!(
        "<div class=\"scroll\"><table><tr><th>Pos</th><th>Player</th><th>Country</th><th>Points</th><th>Division</th><th>W/D/L</th></tr>{rows}</table></div>"
    )
}

/// `/leaderboard`: one title's players paged, or, with no title chosen, each
/// title's top rows with a link to its full board.
#[allow(clippy::too_many_arguments)]
pub fn leaderboard_body(
    all: &[Standing],
    countries: &std::collections::HashMap<i32, String>,
    rules: &pes_world::standings::DivisionRules,
    shown: &[&'static str],
    want: Option<&str>,
    filter: &BoardFilter,
    country: Option<&str>,
    page: usize,
    limit: usize,
) -> String {
    use crate::web::esc;
    let division = filter.division.clone().unwrap_or_default();
    let form = format!(
        "<form method=\"get\" action=\"/leaderboard\">{}\
         <label>Division <input name=\"division\" size=\"4\" maxlength=\"8\" value=\"{}\"></label> \
         <label>Country <input name=\"country\" size=\"2\" maxlength=\"2\" value=\"{}\"></label> \
         <button>Show</button></form>",
        want.map_or(String::new(), |w| format!(
            "<input type=\"hidden\" name=\"title\" value=\"{}\">",
            esc(w)
        )),
        esc(&division),
        esc(country.unwrap_or("")),
    );
    let params = |pool: &str| -> Vec<(&'static str, String)> {
        vec![
            ("title", pool.to_string()),
            ("division", division.clone()),
            ("country", country.unwrap_or("").to_string()),
        ]
    };
    let body: String = if let Some(w) = want {
        let v = leaderboard_json(all, countries, rules, Some(w), filter, page, limit);
        format!(
            "<h2>{}</h2>{}{}",
            esc(&pool_label(w)),
            leaderboard_table(&v),
            pager(
                "/leaderboard",
                &params(w),
                page,
                v["hasMore"].as_bool().unwrap_or(false)
            )
        )
    } else {
        shown
            .iter()
            .map(|pool| {
                let v =
                    leaderboard_json(all, countries, rules, Some(pool), filter, 0, limit.min(10));
                let more = v["total"].as_u64().unwrap_or(0)
                    > v["players"].as_array().map_or(0, |a| a.len() as u64);
                format!(
                    "<h2>{}</h2>{}{}",
                    esc(&pool_label(pool)),
                    leaderboard_table(&v),
                    if more {
                        format!("<p><a href=\"/leaderboard?title={pool}\">View all</a></p>")
                    } else {
                        String::new()
                    }
                )
            })
            .collect()
    };
    format!("{form}{body}")
}

// --- The operator's pages: Rules, FAQ, Support and the community link ------

/// The `server_settings` keys the operator's pages are kept under.
pub const RULES_KEY: &str = "site.rules";
pub const FAQ_KEY: &str = "site.faq";
pub const SUPPORT_KEY: &str = "site.support";
pub const COMMUNITY_URL_KEY: &str = "site.community_url";
pub const COMMUNITY_LABEL_KEY: &str = "site.community_label";

/// The longest text a page holds (**chosen**).
pub const TEXT_MAX: usize = 20_000;
/// The longest community link and label (**chosen**).
pub const URL_MAX: usize = 200;
pub const LABEL_MAX: usize = 30;

/// What the operator wrote for the public pages. An empty text is a page
/// with nothing yet; no community link is no menu entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Site {
    pub rules: String,
    pub faq: String,
    pub support: String,
    pub community: Option<(String, String)>,
}

impl Site {
    pub fn load(storage: Option<&Arc<Mutex<pes_storage_sqlite::SqliteStorage>>>) -> Self {
        let Some(storage) = storage else {
            return Self::default();
        };
        let db = storage.lock().expect("no panic holds this lock");
        let get = |key: &str| db.setting(key).ok().flatten().unwrap_or_default();
        let url = get(COMMUNITY_URL_KEY);
        let label = get(COMMUNITY_LABEL_KEY);
        Self {
            rules: get(RULES_KEY),
            faq: get(FAQ_KEY),
            support: get(SUPPORT_KEY),
            // Checked again here: only a stored link that passes is linked.
            community: safe_url(&url).map(|u| {
                let label = label.trim();
                (
                    if label.is_empty() {
                        "Community".to_string()
                    } else {
                        label.to_string()
                    },
                    u,
                )
            }),
        }
    }

    /// The menu entries after the fixed ones: the transfer centre where a
    /// Master League title is served, then the community link.
    pub fn menu(&self, config: &crate::config::Config) -> String {
        use crate::web::esc;
        let mut out = String::new();
        if !crate::web_transfers::served(config, None).is_empty() {
            out.push_str("<a href=\"/transfers\">Transfers</a>");
        }
        if let Some((label, url)) = &self.community {
            out.push_str(&format!(
                "<a href=\"{}\" rel=\"noopener\">{}</a>",
                esc(url),
                esc(label)
            ));
        }
        out
    }
}

/// A link the pages may carry: `http` or `https`, no whitespace, quotes or
/// angle brackets, at most [`URL_MAX`] bytes. Anything else is no link.
pub fn safe_url(url: &str) -> Option<String> {
    let url = url.trim();
    let host = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let ok = !host.is_empty()
        && url.len() <= URL_MAX
        && !url.chars().any(|c| {
            c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '\\')
        });
    ok.then(|| url.to_string())
}

/// Inline marks of the operator's text: `**bold**` and `[label](https-link)`,
/// after everything is escaped. A link that is not [`safe_url`] stays text.
fn inline(text: &str) -> String {
    use crate::web::esc;
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end) = after.find("**").filter(|e| *e > 0) {
                out.push_str(&format!("<strong>{}</strong>", esc(&after[..end])));
                rest = &after[end + 2..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(mid) = after.find("](") {
                if let Some(close) = after[mid + 2..].find(')') {
                    let (label, url) = (&after[..mid], &after[mid + 2..mid + 2 + close]);
                    if !label.is_empty() && !label.contains('[') {
                        if let Some(url) = safe_url(url) {
                            out.push_str(&format!(
                                "<a href=\"{}\" rel=\"noopener\">{}</a>",
                                esc(&url),
                                esc(label)
                            ));
                            rest = &after[mid + 2 + close + 1..];
                            continue;
                        }
                    }
                }
            }
        }
        let c = rest.chars().next().expect("rest is not empty");
        out.push_str(&esc(&c.to_string()));
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// The operator's text as HTML: paragraphs split on blank lines, `# ` and
/// `## ` headings, `- ` lists, `**bold**` and `[label](https://link)`. Raw
/// HTML in the text is shown as text.
pub fn render_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n");
    let mut out = String::new();
    for block in text.split("\n\n").map(str::trim).filter(|b| !b.is_empty()) {
        let lines: Vec<&str> = block.lines().map(str::trim).collect();
        if lines.iter().all(|l| l.starts_with("- ")) {
            out.push_str("<ul>");
            for l in &lines {
                out.push_str(&format!("<li>{}</li>", inline(&l[2..])));
            }
            out.push_str("</ul>");
        } else if let Some(h) = block.strip_prefix("## ").filter(|_| lines.len() == 1) {
            out.push_str(&format!("<h3>{}</h3>", inline(h)));
        } else if let Some(h) = block.strip_prefix("# ").filter(|_| lines.len() == 1) {
            out.push_str(&format!("<h2>{}</h2>", inline(h)));
        } else {
            let joined: Vec<String> = lines.iter().map(|l| inline(l)).collect();
            out.push_str(&format!("<p>{}</p>", joined.join("<br>")));
        }
    }
    out
}

/// A public text page: the operator's text, or a line saying there is none.
pub fn text_page_body(text: &str) -> String {
    if text.trim().is_empty() {
        "<p>Nothing here yet</p>".to_string()
    } else {
        render_text(text)
    }
}

fn done_message(code: Option<&str>) -> Option<&'static str> {
    match code {
        Some("save") => Some("Saved."),
        _ => None,
    }
}

impl crate::web::WebApp {
    /// `GET /admin/site`: the editable pages and the community link.
    pub(crate) fn admin_site_page(
        &self,
        session: &crate::web::Session,
        query: &str,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let flash = done_message(
            crate::web::form_fields(query)
                .get("done")
                .map(String::as_str),
        );
        HttpResponse::html(
            200,
            self.site_form(session, flash, &Site::load(self.storage.as_ref())),
        )
    }

    fn site_form(&self, session: &crate::web::Session, flash: Option<&str>, site: &Site) -> String {
        use crate::web::{csrf_field, esc, page};
        let (label, url) = site.community.clone().unwrap_or_default();
        let area = |name: &str, title: &str, value: &str| {
            format!(
                "<p><label>{title}<br><textarea name=\"{name}\" rows=\"10\" maxlength=\"{TEXT_MAX}\">{}</textarea></label></p>",
                esc(value)
            )
        };
        let body = format!(
            "<p class=\"muted\">Shown on /rules, /faq and /support when the public pages are on. \
             Blank lines make paragraphs; a line starting with # or ## is a heading; lines starting with - are a list; \
             **bold** and [label](https://link) work. Nothing else is interpreted.</p>\
             <form method=\"post\" action=\"/admin/site\">{}{}{}\
             <p><label>Community link <input type=\"url\" name=\"community_url\" size=\"50\" maxlength=\"{URL_MAX}\" value=\"{}\" placeholder=\"https://\"></label> \
             <label>Label <input name=\"community_label\" size=\"16\" maxlength=\"{LABEL_MAX}\" value=\"{}\"></label></p>\
             <p class=\"muted\">The link is shown in the public menu. Leave it blank for none.</p>\
             {}<button type=\"submit\">Save</button></form>",
            area("rules", "Rules", &site.rules),
            area("faq", "FAQ", &site.faq),
            area("support", "Support", &site.support),
            esc(&url),
            esc(&label),
            csrf_field(session),
        );
        page("Site pages", session, flash, &body)
    }

    /// `POST /admin/site`.
    pub(crate) fn admin_site_save(
        &self,
        session: &crate::web::Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(events) = &self.events else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let text = |name: &str| {
            fields
                .get(name)
                .map(|v| v.replace("\r\n", "\n").trim().to_string())
                .unwrap_or_default()
        };
        let (rules, faq, support) = (text("rules"), text("faq"), text("support"));
        let (url, label) = (text("community_url"), text("community_label"));
        let mut site = Site {
            rules,
            faq,
            support,
            community: None,
        };
        let refuse = |site: &Site, why: &str| {
            let mut again = site.clone();
            again.community = Some((label.clone(), url.clone())).filter(|(_, u)| !u.is_empty());
            HttpResponse::html(400, self.site_form(session, Some(why), &again))
        };
        if [&site.rules, &site.faq, &site.support]
            .iter()
            .any(|t| t.chars().count() > TEXT_MAX)
        {
            return refuse(&site, "A page is longer than 20,000 characters.");
        }
        if label.chars().count() > LABEL_MAX || label.chars().any(char::is_control) {
            return refuse(&site, "The label is too long.");
        }
        let stored_url = if url.is_empty() {
            String::new()
        } else {
            match safe_url(&url) {
                Some(u) => u,
                None => return refuse(&site, "The link must be an http or https address."),
            }
        };
        site.community = None;
        let batch: Vec<Event> = [
            (RULES_KEY, site.rules.clone()),
            (FAQ_KEY, site.faq.clone()),
            (SUPPORT_KEY, site.support.clone()),
            (COMMUNITY_URL_KEY, stored_url),
            (COMMUNITY_LABEL_KEY, label),
        ]
        .into_iter()
        .map(|(key, value)| Event::SettingSaved {
            key: key.into(),
            value,
        })
        .collect();
        let _ = events.try_send(batch);
        self.audit(session, "site-pages", "rules, faq, support, community", "");
        HttpResponse::redirect("/admin/site?done=save")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_show_the_two_largest_units() {
        assert_eq!(span(5), "5s");
        assert_eq!(span(245), "4m 5s");
        assert_eq!(span(3 * 3600 + 4 * 60 + 9), "3h 4m");
        assert_eq!(span(2 * 86_400 + 3 * 3600), "2d 3h");
        assert_eq!(span(-4), "0s");
    }

    #[test]
    fn the_status_is_starting_until_the_world_publishes_then_ok() {
        let feed = LiveFeed::new();
        let now = crate::ops::unix_now();
        let v = status_json(&[], &feed, now);
        assert_eq!(v["status"], "starting");
        assert_eq!(v["players"]["online"], 0);
        assert_eq!(v["relays"]["configured"], 0);
        feed.observe_queue(&[], &[], now);
        assert_eq!(status_json(&[], &feed, now)["status"], "ok");
        assert_eq!(status_json(&[], &feed, now + 60)["status"], "degraded");
    }

    #[test]
    fn a_down_endpoint_degrades_the_status_and_counts_against_the_relays() {
        let feed = LiveFeed::new();
        let now = crate::ops::unix_now();
        feed.observe_queue(&[], &[], now);
        feed.add_endpoint("relay", "UDP relay", std::sync::Arc::new(|| true));
        feed.add_endpoint("stun", "STUN", std::sync::Arc::new(|| false));
        let v = status_json(&[], &feed, now);
        assert_eq!(v["status"], "degraded");
        assert_eq!(v["relays"]["up"], 1);
        assert_eq!(v["relays"]["configured"], 2);
        assert!(status_block(&v).contains("1 of 2"));
    }

    #[test]
    fn the_status_json_never_carries_an_address() {
        let feed = LiveFeed::new();
        feed.add_endpoint("turn", "TURN", std::sync::Arc::new(|| true));
        let text = status_json(&[], &feed, crate::ops::unix_now()).to_string();
        assert!(!text.contains("127.0.0.1") && !text.contains("0.0.0.0"));
    }

    fn standing(
        pool: &'static str,
        rank: usize,
        profile: i32,
        name: &str,
        points: u32,
    ) -> Standing {
        Standing {
            pool,
            rank,
            profile,
            name: name.into(),
            points,
            stats: Default::default(),
            division: fixed_scale(pool).then_some(4),
        }
    }

    #[test]
    fn a_country_code_becomes_its_flag_and_nothing_else_does() {
        assert_eq!(flag("RS"), "\u{1F1F7}\u{1F1F8}");
        assert_eq!(flag("rs"), flag("RS"));
        assert_eq!(flag(""), "");
        assert_eq!(flag("R"), "");
        assert_eq!(flag("R1"), "");
        assert_eq!(flag("<b>"), "");
    }

    #[test]
    fn the_leaderboard_filters_by_title_and_division_and_pages() {
        let rules = pes_world::standings::DivisionRules::default();
        let all = vec![
            standing("pes6", 1, 1, "Ana", 900),
            standing("pes6", 2, 2, "Ben", 800),
            standing("pes6", 3, 3, "Cy", 700),
            standing("pes2013", 1, 4, "Dee", 30),
        ];
        let countries: std::collections::HashMap<i32, String> =
            [(1, "RS".to_string()), (4, "DE".to_string())].into();
        let none = BoardFilter::default();
        let v = leaderboard_json(&all, &countries, &rules, Some("pes6"), &none, 0, 2);
        assert_eq!(v["total"], 3);
        assert_eq!(v["hasMore"], true);
        assert_eq!(v["players"][0]["name"], "Ana");
        assert_eq!(v["players"][0]["country"], "RS");
        assert_eq!(v["players"][0]["flag"], flag("RS"));
        assert!(v["players"][1]["country"].is_null());
        assert!(v["players"][1]["flag"].is_null());
        let last = leaderboard_json(&all, &countries, &rules, Some("pes6"), &none, 1, 2);
        assert_eq!(last["players"].as_array().unwrap().len(), 1);
        assert_eq!(last["hasMore"], false);
        let beyond = leaderboard_json(&all, &countries, &rules, Some("pes6"), &none, 9, 2);
        assert!(beyond["players"].as_array().unwrap().is_empty());
        // A fixed-scale division is its name; a key-value one is its number.
        let top = BoardFilter {
            division: Some("1".into()),
        };
        assert_eq!(
            leaderboard_json(&all, &countries, &rules, Some("pes6"), &top, 0, 9)["total"],
            3
        );
        let other = BoardFilter {
            division: Some("3a".into()),
        };
        assert_eq!(
            leaderboard_json(&all, &countries, &rules, Some("pes6"), &other, 0, 9)["total"],
            0
        );
        let kv = BoardFilter {
            division: Some(rules.placed(Default::default()).division.to_string()),
        };
        assert_eq!(
            leaderboard_json(&all, &countries, &rules, Some("pes2013"), &kv, 0, 9)["total"],
            1
        );
        // All titles at once, in the order given.
        assert_eq!(
            leaderboard_json(&all, &countries, &rules, None, &none, 0, 9)["total"],
            4
        );
    }

    #[test]
    fn the_leaderboard_table_is_empty_text_when_nobody_is_ranked() {
        let v = json!({"players": []});
        assert!(leaderboard_table(&v).contains("No ranked players yet"));
    }
}
