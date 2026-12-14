//! The public stats service: what is happening on the server and how each
//! player stands, as JSON, with no login. Off unless `[web] public_stats` is
//! set.
//!
//! Answered before the panel's session lookup, so a request costs no session
//! and sets no cookie. Never an address, an account or anything an operator
//! sees only on the admin pages: player names, lobbies, rooms, chat already
//! shown to everyone in the lobby, and results.
//!
//! - `GET /stats`: every lobby, with its players, rooms, the last ten lines
//!   of lobby chat and, where the lobby shows them, the matches in progress.
//! - `GET /profiles?offset=&limit=`: profiles by name, thirty at a time.
//! - `GET /profiles/<id or name>`: one profile's record.
//! - `GET /users/online`: who is online, by name, and where.
//! - `GET /matches/history`: the hundred most recent results.
//! - `GET /seasons`: every closed fixed-binary season's places, and the hall
//!   of fame counted from them.
//!
//! Each title ranks its own players (`pes_world::records::ranking_pool`), and
//! every path, page or JSON, takes `?title=<id>` to show one title only. A
//! profile is placed in the title it was last played on (`profile_titles`); a
//! profile with no such tag is in no title's ranking, as in the World.
//!
//! The field names are chosen to be what a stats page for these titles is
//! usually given (inferred); the numbers are the World's own.

use std::sync::{Arc, Mutex};

use std::collections::BTreeMap;

use pes_service_gate::http::{HttpRequest, HttpResponse};
use pes_world::records::{ranking_pool, PlayerStats, RankOrder};
use pes_world::world::PublicLobby;
use pes_world::ProfileId;
use serde_json::{json, Value};

use crate::live_centre::{LiveFeed, TeamNames};

/// What the game World last published for the public stats service.
pub type PublicBoard = Arc<Mutex<Vec<PublicLobby>>>;

/// What the live pages read beside the board: the event feed with the
/// queue and relay figures, and the team names a result can carry.
pub struct PublicCtx<'a> {
    pub feed: &'a LiveFeed,
    pub teams: &'a TeamNames,
    /// The deployment's configuration: the divisions rule.
    pub config: &'a crate::config::Config,
    /// The Master League clubs, where the deployment keeps any.
    pub clubs: Option<&'a crate::web_clubs::ClubsView>,
}

/// Profiles one `/profiles` page lists by default, and at most.
pub const PROFILES_PAGE: usize = 30;
const PROFILES_PAGE_MAX: usize = 100;

/// Results `/matches/history` lists a page, and at most.
pub const HISTORY_LEN: usize = 100;

/// Rows a section of the home page shows, and how many titles' boards.
const HOME_ROWS: usize = 5;
const HOME_BOARDS: usize = 3;

/// Stored matches read from the database at a time while a page is found.
const SCAN_CHUNK: usize = 250;
/// Stored matches looked at for one request before the list stops
/// (**chosen**: a name that matches nothing must not read the whole history
/// on every request). A page deeper than this into a narrowed list is empty.
const SCAN_CAP: usize = 5_000;

/// The title ids whose avatars the site can draw: PES 2013 (own layout) and
/// PES 2017 / PES 2021 (one layout; PES 2017 is INFERRED, see
/// `pes_era_keyvalue::avatar`).
fn avatar_title(title: &str) -> Option<(&'static str, pes_era_keyvalue::avatar::Generation)> {
    use pes_era_keyvalue::avatar::Generation;
    match title {
        "pes2013" => Some(("pes2013", Generation::Pes2013)),
        "pes2017" => Some(("pes2017", Generation::Pes2017)),
        "pes2021" => Some(("pes2021", Generation::Pes2021)),
        _ => None,
    }
}

/// A small image tag for one profile's in-game avatar, or nothing for a title
/// that has none. The image hides itself when the server has no avatar for the
/// profile, so a row keeps its layout either way.
pub fn avatar_img(pool: &str, profile: i32) -> String {
    match avatar_title(pool) {
        Some((title, _)) => format!(
            "<img class=\"av\" src=\"/avatar/{title}/{profile}.png\" width=\"24\" height=\"24\" \
             alt=\"\" loading=\"lazy\" onerror=\"this.style.visibility='hidden'\">"
        ),
        None => String::new(),
    }
}

/// `GET /avatar/<title>/<profile>.png`: the stored avatar as a PNG, 404 when
/// the profile has none or it does not decode.
fn avatar_png(
    path: &str,
    storage: Option<&Arc<Mutex<pes_storage_sqlite::SqliteStorage>>>,
) -> HttpResponse {
    let not_found = || HttpResponse::text(404, "Not found\n");
    let Some(rest) = path.strip_prefix("/avatar/") else {
        return not_found();
    };
    let Some((title, file)) = rest.split_once('/') else {
        return not_found();
    };
    let Some(profile) = file
        .strip_suffix(".png")
        .and_then(|p| p.parse::<i32>().ok())
    else {
        return not_found();
    };
    let (Some((title, generation)), Some(storage)) = (avatar_title(title), storage) else {
        return not_found();
    };
    let key = if title == "pes2013" {
        pes_era_keyvalue::pes2013_settings::AVATAR_KEY
    } else {
        pes_era_keyvalue::pes2021_settings::AVATAR_KEY
    };
    let fields = storage
        .lock()
        .expect("no panic holds this lock")
        .profile_data(profile, key)
        .ok()
        .flatten();
    let png = fields
        .and_then(|f| pes_era_keyvalue::avatar::decode_record(generation, &f))
        .and_then(|a| crate::png::encode_rgba(a.width, a.height, &a.rgba));
    match png {
        Some(body) => HttpResponse {
            status: 200,
            content_type: "image/png",
            body,
            headers: Vec::new(),
        }
        .with_header("Cache-Control", "public, max-age=300"),
        None => not_found(),
    }
}

/// The paths this service answers.
pub fn is_public_path(path: &str) -> bool {
    path.starts_with("/avatar/")
        || matches!(
            path,
            "/stats"
                | "/query"
                | "/profiles"
                | "/users/online"
                | "/matches/history"
                | "/seasons"
                | "/live/events"
                | "/competitions"
                | "/status"
                | "/matches/live"
                | "/leaderboard.json"
                | "/transfers/recent"
        )
        || path.starts_with("/profiles/")
        || path.starts_with("/competitions/")
}

/// Answer a public stats request, or `None` when the path is not one.
pub fn route(
    request: &HttpRequest,
    path: &str,
    board: &PublicBoard,
    storage: Option<&Arc<Mutex<pes_storage_sqlite::SqliteStorage>>>,
    now: i64,
    ctx: &PublicCtx,
) -> Option<HttpResponse> {
    if request.method != "GET" || !is_public_path(path) {
        return None;
    }
    if path.starts_with("/avatar/") {
        return Some(avatar_png(path, storage));
    }
    if path == "/status" {
        let all = board.lock().expect("no panic holds this lock");
        return Some(HttpResponse::json(
            200,
            crate::web_site::status_json(&all, ctx.feed, now).to_string(),
        ));
    }
    let query = crate::web::form_fields(&request.query);
    let pool = wanted_pool(&query);
    let lobbies: Vec<PublicLobby> = board
        .lock()
        .expect("no panic holds this lock")
        .iter()
        .filter(|l| pool.is_none_or(|p| lobby_pool(l) == p))
        .cloned()
        .collect();
    // `?format=xml`: a plain XML element and attribute layout
    // for widgets that parse it; addresses stay out.
    if query.get("format").is_some_and(|f| f == "xml") {
        match path {
            "/stats" => return Some(HttpResponse::xml(200, stats_xml(&stats(&lobbies, now)))),
            "/users/online" => return Some(HttpResponse::xml(200, online_xml(&online(&lobbies)))),
            _ => {}
        }
    }
    if path == "/query" {
        let text = query_text(&query, &lobbies, storage);
        return Some(HttpResponse::text(200, text));
    }
    let body = match path {
        "/stats" => stats(&lobbies, now),
        "/users/online" => online(&lobbies),
        "/live/events" => {
            let since = query
                .get("since")
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            let (items, last) = ctx.feed.since(since, pool);
            json!({
                "last": last,
                "events": items.iter().map(|i| json!({
                    "id": i.id,
                    "kind": i.kind,
                    "title": i.pool,
                    "time": hh_mm(i.at),
                    "text": i.text,
                })).collect::<Vec<_>>(),
            })
        }
        "/profiles" => {
            let offset = query
                .get("offset")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0);
            let limit = query
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(PROFILES_PAGE)
                .clamp(1, PROFILES_PAGE_MAX);
            let Some(storage) = storage else {
                return Some(not_available());
            };
            profiles(
                &storage.lock().expect("no panic holds this lock"),
                pool,
                offset,
                limit,
            )
        }
        "/matches/history" => {
            let Some(storage) = storage else {
                return Some(not_available());
            };
            history_filtered(
                &storage.lock().expect("no panic holds this lock"),
                pool,
                ctx.teams,
                &MatchFilter::from_query(&query),
                now,
            )
        }
        "/transfers/recent" => {
            let ml_titles = crate::web_transfers::served(ctx.config, pool);
            if ml_titles.is_empty() {
                return Some(HttpResponse::json(
                    404,
                    "{\"error\":\"no Master League here\"}",
                ));
            }
            let (page, limit) = crate::web_site::page_of(&query);
            let kind = crate::web_transfers::kind_of(&query);
            crate::web_transfers::feed_json(ctx.clubs, &ml_titles, kind, now, page, limit)
        }
        "/leaderboard.json" => {
            let Some(storage) = storage else {
                return Some(not_available());
            };
            let (page, limit) = crate::web_site::page_of(&query);
            let db = storage.lock().expect("no panic holds this lock");
            let all = StandingsFilter::from_query(&query).apply(&db, standings(&db));
            let countries = db
                .profile_countries()
                .unwrap_or_default()
                .into_iter()
                .collect();
            crate::web_site::leaderboard_json(
                &all,
                &countries,
                &ctx.config.divisions,
                pool,
                &crate::web_site::BoardFilter::from_query(&query),
                page,
                limit,
            )
        }
        "/matches/live" => {
            let (page, limit) = crate::web_site::page_of(&query);
            crate::web_site::live_matches_json(&lobbies, ctx.teams, pool, now, page, limit)
        }
        "/seasons" => {
            let Some(storage) = storage else {
                return Some(not_available());
            };
            seasons(&storage.lock().expect("no panic holds this lock"), pool)
        }
        "/competitions" => {
            let Some(storage) = storage else {
                return Some(not_available());
            };
            let all =
                crate::web_competitions::load(&storage.lock().expect("no panic holds this lock"));
            crate::web_competitions::list_json(&all, pool)
        }
        p if p.starts_with("/competitions/") => {
            let Some(storage) = storage else {
                return Some(not_available());
            };
            let all =
                crate::web_competitions::load(&storage.lock().expect("no panic holds this lock"));
            match crate::web_competitions::detail_json(&all, p.trim_start_matches("/competitions/"))
            {
                Some(v) => v,
                None => {
                    return Some(HttpResponse::json(
                        404,
                        "{\"error\":\"no such competition\"}",
                    ))
                }
            }
        }
        p => {
            let key = crate::web::form_fields(&format!("k={}", p.trim_start_matches("/profiles/")))
                .remove("k")
                .unwrap_or_default();
            let Some(storage) = storage else {
                return Some(not_available());
            };
            match profile(&storage.lock().expect("no panic holds this lock"), &key) {
                Some(v) => v,
                None => return Some(HttpResponse::json(404, "{\"error\":\"no such profile\"}")),
            }
        }
    };
    Some(HttpResponse::json(200, body.to_string()))
}

fn not_available() -> HttpResponse {
    HttpResponse::json(503, "{\"error\":\"no database configured\"}")
}

/// The pool `?title=` asks for, by any title id of it (`we2007` is PES6's).
/// An id no title has is a pool nothing is in, so it shows nothing.
fn wanted_pool(query: &std::collections::HashMap<String, String>) -> Option<&'static str> {
    query
        .get("title")
        .filter(|t| !t.is_empty())
        .map(|t| match ranking_pool(t) {
            "" => "-",
            p => p,
        })
}

pub(crate) fn lobby_pool(l: &PublicLobby) -> &'static str {
    ranking_pool(l.title.as_str())
}

/// What a page calls a pool. **CHOSEN**: the title's own name, with the
/// titles ranked alongside it.
pub fn pool_label(pool: &str) -> String {
    crate::web::ui::pool_label(pool)
}

/// Whether a pool's players are ranked on the PES5/PES6 points scale
/// (`PlayerStats::fixed_points`, 0 to 1000). The key-value titles rank by
/// the World's own order instead (`RankOrder::Points`: league points, goal
/// difference, goals, profile id), which is what their in-game boards read.
pub(crate) fn fixed_scale(pool: &str) -> bool {
    pes_proto::Title::from_str(pool).is_some_and(|t| t.era() == pes_proto::Era::FixedBinary)
}

/// A player's points as their title counts them.
pub fn points_in(pool: &str, s: &PlayerStats) -> u32 {
    if fixed_scale(pool) {
        s.fixed_points()
    } else {
        s.points()
    }
}

/// One profile as the public service names and places it.
#[derive(Debug, Clone)]
pub struct Known {
    pub id: i32,
    pub name: String,
    /// The ranking pool of the title it was last played on; `None` for a
    /// profile not played since titles were kept, which no title ranks.
    pub pool: Option<&'static str>,
}

/// Every profile the database knows of, by id.
///
/// A key-value title keeps no `profiles` row, so its name is the one its
/// latest stored match recorded. **CHOSEN**: a profile with neither is
/// shown as `Profile <id>`, never as an empty name.
pub fn directory(storage: &pes_storage_sqlite::SqliteStorage) -> BTreeMap<i32, Known> {
    let mut out: BTreeMap<i32, Known> = BTreeMap::new();
    for (id, name) in storage.all_profiles().unwrap_or_default() {
        out.insert(
            id,
            Known {
                id,
                name,
                pool: None,
            },
        );
    }
    let mut from_matches: BTreeMap<i32, String> = BTreeMap::new();
    let mut matches = storage.recent_matches(1).unwrap_or_default();
    matches.sort_by_key(|m| m.match_id.get());
    for m in &matches {
        for side in [&m.home, &m.away] {
            // Profile 0 is the computer's side of a match against it.
            if side.profile.get() != 0 && !side.name.is_empty() {
                from_matches.insert(side.profile.get(), side.name.clone());
            }
        }
    }
    let tagged = storage.profile_titles().unwrap_or_default();
    let counted = storage.all_profile_stats().unwrap_or_default();
    let ids: Vec<i32> = tagged
        .iter()
        .map(|(p, _)| *p)
        .chain(counted.iter().map(|(p, _)| *p))
        .chain(from_matches.keys().copied())
        .collect();
    for id in ids.into_iter().filter(|id| *id != 0) {
        out.entry(id).or_insert_with(|| Known {
            id,
            name: String::new(),
            pool: None,
        });
    }
    for (id, title) in tagged {
        if let Some(k) = out.get_mut(&id) {
            k.pool = Some(ranking_pool(&title)).filter(|p| !p.is_empty());
        }
    }
    for k in out.values_mut() {
        if k.name.is_empty() {
            k.name = from_matches
                .get(&k.id)
                .cloned()
                .unwrap_or_else(|| format!("Profile {}", k.id));
        }
    }
    out
}

/// Whether any profile is stored, or was recorded in a match, under `name`
/// (case ignored).
pub fn is_known_name(storage: &pes_storage_sqlite::SqliteStorage, name: &str) -> bool {
    storage
        .all_profiles()
        .unwrap_or_default()
        .iter()
        .any(|(_, n)| n.eq_ignore_ascii_case(name))
        || storage
            .recent_matches(1)
            .unwrap_or_default()
            .iter()
            .any(|m| {
                [&m.home, &m.away]
                    .iter()
                    .any(|s| s.profile.get() != 0 && s.name.eq_ignore_ascii_case(name))
            })
}

/// The pool a stored match was played in: its home player's, or failing
/// that its away player's.
fn match_pool(
    dir: &BTreeMap<i32, Known>,
    m: &pes_world::records::MatchRecord,
) -> Option<&'static str> {
    [m.home.profile.get(), m.away.profile.get()]
        .iter()
        .find_map(|p| dir.get(p).and_then(|k| k.pool))
}

/// `HH:MM`, UTC, of a Unix time.
fn hh_mm(at: i64) -> String {
    let secs = at.rem_euclid(86_400);
    format!("{:02}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// `H:MM:SS` of a number of seconds.
fn h_mm_ss(secs: u32) -> String {
    format!("{}:{:02}:{:02}", secs / 3600, secs % 3600 / 60, secs % 60)
}

/// The five PES5/PES6 divisions' names, lowest first (observed, a recorded
/// PES6 session).
pub(crate) const DIVISION_NAMES: [&str; 5] = ["A", "3B", "3A", "2", "1"];

/// What kind of lobby a type code makes: `open`, `noStats`, or the list of
/// divisions it admits, lowest first.
fn lobby_type(code: u8) -> Value {
    if code == pes_world::model::LOBBY_TYPE_NO_STATS {
        return json!("noStats");
    }
    if code < pes_world::model::LOBBY_TYPE_NO_STATS {
        return json!(DIVISION_NAMES
            .iter()
            .enumerate()
            .filter(|(i, _)| code & (1 << i) != 0)
            .map(|(_, n)| *n)
            .collect::<Vec<_>>());
    }
    json!("open")
}

fn phase_name(phase: pes_world::model::MatchPhase) -> &'static str {
    use pes_world::model::MatchPhase::*;
    match phase {
        Idle => "idle",
        Ready => "ready",
        TeamSelect => "teamSelect",
        Playing => "playing",
        Finished => "finished",
        SeriesEnding => "seriesEnding",
    }
}

fn stats(lobbies: &[PublicLobby], now: i64) -> Value {
    let lobby_values: Vec<Value> = lobbies
        .iter()
        .map(|l| {
            let matches: Vec<&pes_world::world::PublicRoom> = l.rooms.iter().filter(|r| r.game.is_some()).collect();
            let mut v = json!({
                "name": l.name,
                "title": lobby_pool(l),
                "game": l.title.as_str(),
                "type": lobby_type(l.type_code),
                "showMatches": l.flags.show_matches,
                "checkRosterHash": l.flags.check_roster_hash,
                "playerCount": l.users.len(),
                "roomCount": l.rooms.len(),
                "matchesInProgress": matches.len(),
                "users": l.users.iter().map(|(_, n)| n.clone()).collect::<Vec<_>>(),
                "rooms": l.rooms.iter().map(|r| json!({
                    "name": r.name,
                    "phase": phase_name(r.phase),
                    "owner": r.owner,
                    "players": r.players,
                })).collect::<Vec<_>>(),
                "chat": l.chat.iter().map(|(at, user, text)| json!({
                    "user": user,
                    "text": text,
                    "time": hh_mm(*at),
                })).collect::<Vec<_>>(),
            });
            if l.flags.show_matches {
                v["matches"] = json!(matches
                    .iter()
                    .filter_map(|r| {
                        let g = r.game.as_ref()?;
                        Some(json!({
                            "roomName": r.name,
                            "matchTime": if g.started_at > 0 { h_mm_ss(now.saturating_sub(g.started_at).max(0) as u32) } else { String::new() },
                            "score": format!("{}:{}", g.score.0, g.score.1),
                            "homeTeamId": g.home_team,
                            "awayTeamId": g.away_team,
                            "clock": g.clock,
                            "state": g.state,
                            "homeTeam": g.home,
                            "awayTeam": g.away,
                        }))
                    })
                    .collect::<Vec<_>>());
            }
            v
        })
        .collect();
    let players: usize = lobbies.iter().map(|l| l.users.len()).sum();
    // Players online by title, since the total mixes every title served.
    let mut by_title: BTreeMap<&str, usize> = BTreeMap::new();
    for l in lobbies {
        *by_title.entry(lobby_pool(l)).or_default() += l.users.len();
    }
    json!({ "playerCount": players, "titles": by_title, "lobbies": lobby_values })
}

fn xml_attr(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn xml_value(v: &Value) -> String {
    match v {
        Value::String(s) => xml_attr(s),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_string(),
        Value::Null => String::new(),
        other => xml_attr(&other.to_string()),
    }
}

/// `/query?cmd=...`, the pipe-delimited lines that existing
/// widgets read (the field order is fixed by those widgets):
/// `getNumPlayers` is the count alone, `getLobbyList` a line per lobby of
/// `index|type|name|players`, and `getPlayerList` (`&lobby=index` for one
/// lobby) a line per player of `index|profile|name|group|group
/// name|category|division`. Category is the rating a PES6 client is shown,
/// division the one its points fall in. An unknown command is an empty
/// body, as there.
fn query_text(
    query: &std::collections::HashMap<String, String>,
    lobbies: &[PublicLobby],
    storage: Option<&Arc<Mutex<pes_storage_sqlite::SqliteStorage>>>,
) -> String {
    let Some(cmd) = query.get("cmd").filter(|c| !c.is_empty()) else {
        return "ERROR! no command specified".into();
    };
    match cmd.as_str() {
        "getNumPlayers" => lobbies
            .iter()
            .map(|l| l.users.len())
            .sum::<usize>()
            .to_string(),
        "getLobbyList" => lobbies
            .iter()
            .enumerate()
            .map(|(i, l)| format!("{i}|{}|{}|{}\n", l.type_code, l.name, l.users.len()))
            .collect(),
        "getPlayerList" => {
            let chosen: Vec<&PublicLobby> = match query.get("lobby") {
                Some(n) => match n.parse::<usize>().ok().and_then(|n| lobbies.get(n)) {
                    Some(l) => vec![l],
                    None => return "That lobby doesn't exist!".into(),
                },
                None => lobbies.iter().collect(),
            };
            let guard = storage.map(|s| s.lock().expect("no panic holds this lock"));
            let owners: BTreeMap<i32, u32> = guard
                .as_ref()
                .and_then(|s| s.all_profile_owners().ok())
                .unwrap_or_default()
                .into_iter()
                .map(|p| (p.profile, p.user))
                .collect();
            let mut out = String::new();
            let players = chosen.iter().flat_map(|l| l.users.iter());
            for (i, (id, name)) in players.enumerate() {
                let (mut group, mut group_name, mut category, mut division) =
                    (0, String::new(), 0, 0);
                if let Some(s) = &guard {
                    let stats = s.stats(id.get()).unwrap_or_default();
                    category = if stats.rating == 0 {
                        pes_world::standings::START_RATING
                    } else {
                        stats.rating
                    };
                    division = stats.fixed_division();
                    if let Some(g) = owners
                        .get(&id.get())
                        .and_then(|u| s.groups_of(*u).ok())
                        .and_then(|g| g.first().copied())
                    {
                        group = g;
                        group_name = s.group_name(g as i32).ok().flatten().unwrap_or_default();
                    }
                }
                out.push_str(&format!(
                    "{i}|{}|{name}|{group}|{group_name}|{category}|{division}\n",
                    id.get()
                ));
            }
            out
        }
        _ => String::new(),
    }
}

const XML_HEADER: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>";

/// [`stats`] as `<stats>`, `<lobbies>`, `<lobby>`, `<user>`, `<matches>` and
/// `<match>` with that server's attribute names.
fn stats_xml(v: &Value) -> String {
    let mut out = format!(
        "{XML_HEADER}<stats playerCount=\"{}\" href=\"/home\">",
        xml_value(&v["playerCount"])
    );
    let lobbies = v["lobbies"].as_array().cloned().unwrap_or_default();
    out.push_str(&format!("<lobbies count=\"{}\">", lobbies.len()));
    for l in &lobbies {
        out.push_str("<lobby");
        for key in [
            "type",
            "showMatches",
            "checkRosterHash",
            "name",
            "playerCount",
            "roomCount",
            "matchesInProgress",
        ] {
            out.push_str(&format!(" {key}=\"{}\"", xml_value(&l[key])));
        }
        out.push('>');
        for u in l["users"].as_array().into_iter().flatten() {
            out.push_str(&format!("<user profile=\"{}\"/>", xml_value(u)));
        }
        if let Some(matches) = l["matches"].as_array().filter(|m| !m.is_empty()) {
            out.push_str("<matches>");
            for m in matches {
                out.push_str("<match");
                for key in [
                    "roomName",
                    "matchTime",
                    "score",
                    "homeTeamId",
                    "awayTeamId",
                    "clock",
                    "state",
                ] {
                    if !m[key].is_null() {
                        out.push_str(&format!(" {key}=\"{}\"", xml_value(&m[key])));
                    }
                }
                out.push('>');
                for (side, key) in [("homeTeam", "homeTeam"), ("awayTeam", "awayTeam")] {
                    out.push_str(&format!("<{side}>"));
                    for name in m[key].as_array().into_iter().flatten() {
                        out.push_str(&format!("<profile name=\"{}\"/>", xml_value(name)));
                    }
                    out.push_str(&format!("</{side}>"));
                }
                out.push_str("</match>");
            }
            out.push_str("</matches>");
        }
        out.push_str("</lobby>");
    }
    out.push_str("</lobbies></stats>");
    out
}

/// [`online`] as `<users count>` with a `<user>` per player.
fn online_xml(v: &Value) -> String {
    let users = v["users"].as_array().cloned().unwrap_or_default();
    let mut out = format!(
        "{XML_HEADER}<users count=\"{}\" href=\"/home\">",
        users.len()
    );
    for u in &users {
        out.push_str(&format!(
            "<user profile=\"{}\" lobby=\"{}\"/>",
            xml_value(&u["name"]),
            xml_value(&u["lobby"])
        ));
    }
    out.push_str("</users>");
    out
}

fn online(lobbies: &[PublicLobby]) -> Value {
    let users: Vec<Value> = lobbies
        .iter()
        .flat_map(|l| {
            l.users.iter().map(move |(id, name)| {
                let room = l.rooms.iter().find(|r| r.players.contains(name)).map(|r| r.name.clone());
                json!({ "id": id.get(), "name": name, "title": lobby_pool(l), "game": l.title.as_str(), "lobby": l.name, "room": room })
            })
        })
        .collect();
    json!({ "count": users.len(), "users": users })
}

fn profiles(
    storage: &pes_storage_sqlite::SqliteStorage,
    pool: Option<&str>,
    offset: usize,
    limit: usize,
) -> Value {
    let mut all: Vec<Known> = directory(storage)
        .into_values()
        .filter(|k| pool.is_none_or(|p| k.pool == Some(p)))
        .collect();
    all.sort_by(|a, b| {
        a.name
            .to_uppercase()
            .cmp(&b.name.to_uppercase())
            .then(a.id.cmp(&b.id))
    });
    let page: Vec<Value> = all
        .iter()
        .skip(offset)
        .take(limit)
        .map(|k| json!({ "id": k.id, "name": k.name, "title": k.pool }))
        .collect();
    json!({ "total": all.len(), "offset": offset, "limit": limit, "profiles": page })
}

/// A profile by id, or failing that by name (case ignored).
fn find(dir: &BTreeMap<i32, Known>, key: &str) -> Option<Known> {
    match key.parse::<i32>() {
        Ok(id) => dir.get(&id).cloned(),
        Err(_) => dir
            .values()
            .find(|k| k.name.eq_ignore_ascii_case(key))
            .cloned(),
    }
}

fn profile(storage: &pes_storage_sqlite::SqliteStorage, key: &str) -> Option<Value> {
    let dir = directory(storage);
    let Known { id, name, pool } = find(&dir, key)?;
    let s = storage.stats(id).unwrap_or_default();
    // Ranked among its own title's players only; `null` when it is in no
    // title's ranking.
    let rank = standings_with(storage, &dir)
        .into_iter()
        .find(|r| r.profile == id)
        .map(|r| r.rank);
    let points = pool.map_or(0, |p| points_in(p, &s));
    let extras = storage
        .profile_data(id, pes_world::world::PROFILE_EXTRAS_KEY)
        .ok()
        .flatten()
        .unwrap_or_default();
    let extra = |k: &str| {
        extras
            .iter()
            .find(|(f, _)| f == k)
            .and_then(|(_, v)| v.parse::<i64>().ok())
            .unwrap_or(0)
    };
    let fav_player = extra("favourite_player") as u32;
    let games = s.won + s.drawn + s.lost;
    let competitions = crate::web_competitions::profile_json(
        &crate::web_competitions::load(storage),
        ProfileId(id),
    );
    let per_game = |n: u32| {
        if games == 0 {
            0.0
        } else {
            f64::from(n) / f64::from(games)
        }
    };
    Some(json!({
        "id": id,
        "name": name,
        "title": pool,
        "rank": rank,
        "points": points,
        // The PES5/PES6 division follows from its points; the key-value
        // titles' divisions are a standing of their own, not shown here.
        "division": pool.filter(|p| fixed_scale(p)).map(|_| s.fixed_division()),
        // The favourite player is a player id in the low 16 bits and their
        // team in the high 16 (inferred).
        "favPlayer": { "id": fav_player & 0xffff, "team": fav_player >> 16 },
        "favTeam": extra("favourite_team"),
        "disconnects": s.disconnects,
        "playTime": h_mm_ss(s.play_seconds),
        "games": games,
        "wins": s.won,
        "draws": s.drawn,
        "losses": s.lost,
        "goalsScored": s.goals_for,
        "goalsAllowed": s.goals_against,
        "winningStreakCurrent": s.win_streak,
        "winningStreakBest": s.best_win_streak,
        "winningPct": format!("{:.1}%", per_game(s.won) * 100.0),
        "goalsScoredAverage": format!("{:.2}", per_game(s.goals_for)),
        "goalsAllowedAverage": format!("{:.2}", per_game(s.goals_against)),
        "competitions": competitions["competitions"],
        "disputed": {
            "count": competitions["disputedCount"],
            "note": competitions["disputedNote"],
        },
    }))
}

fn seasons(storage: &pes_storage_sqlite::SqliteStorage, pool: Option<&str>) -> Value {
    let rows: Vec<_> = storage
        .season_history()
        .unwrap_or_default()
        .into_iter()
        .filter(|r| pool.is_none_or(|p| r.pool == p))
        .collect();
    let mut fame: BTreeMap<(String, i32), (String, u32)> = BTreeMap::new();
    for r in &rows {
        let entry = fame
            .entry((r.pool.clone(), r.profile.get()))
            .or_insert_with(|| (r.name.clone(), 0));
        entry.1 += pes_world::records::hall_of_fame_points(r.position);
    }
    let mut hall: Vec<Value> = fame
        .into_iter()
        .filter(|(_, (_, points))| *points > 0)
        .map(|((pool, id), (name, points))| json!({ "title": pool, "id": id, "name": name, "points": points }))
        .collect();
    // Each title's hall of fame together, best first within it.
    hall.sort_by(|a, b| {
        a["title"]
            .as_str()
            .cmp(&b["title"].as_str())
            .then(b["points"].as_u64().cmp(&a["points"].as_u64()))
            .then(a["name"].as_str().cmp(&b["name"].as_str()))
    });
    let history: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "season": r.season, "title": r.pool, "position": r.position, "id": r.profile.get(), "name": r.name,
                "points": r.points, "games": r.games, "wins": r.won, "losses": r.lost, "draws": r.drawn,
                "disconnects": r.disconnects,
            })
        })
        .collect();
    json!({ "seasons": history, "hallOfFame": hall })
}

/// What a match list is narrowed to: `?player=<part of a name>` and
/// `?page=N` (from 0, [`HISTORY_LEN`] a page, newest first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchFilter {
    pub player: Option<String>,
    pub page: usize,
    /// Rows a page holds, 1 to [`HISTORY_LEN`].
    pub limit: usize,
}

impl MatchFilter {
    pub fn from_query(query: &std::collections::HashMap<String, String>) -> Self {
        Self {
            player: query
                .get("player")
                .map(|p| p.trim().to_lowercase())
                .filter(|p| !p.is_empty()),
            page: query
                .get("page")
                .and_then(|p| p.trim().parse().ok())
                .unwrap_or(0)
                .min(1000),
            limit: query
                .get("limit")
                .and_then(|p| p.trim().parse().ok())
                .unwrap_or(HISTORY_LEN)
                .clamp(1, HISTORY_LEN),
        }
    }

    /// The form and the newer/older links for a page.
    pub fn controls(&self, has_more: bool, title: Option<&str>) -> String {
        use crate::web::esc;
        let player = self.player.as_deref().unwrap_or("");
        let params = [
            ("player", player.to_string()),
            ("title", title.unwrap_or_default().to_string()),
        ];
        format!(
            "<form method=\"get\" action=\"/matches\"><label>Player <input name=\"player\" value=\"{}\"></label> \
             <button>Show</button></form>{}",
            esc(player),
            crate::web_site::pager("/matches", &params, self.page, has_more)
        )
    }
}

fn history_filtered(
    storage: &pes_storage_sqlite::SqliteStorage,
    pool: Option<&str>,
    teams: &TeamNames,
    filter: &MatchFilter,
    now: i64,
) -> Value {
    use pes_world::model::{Period, Side};
    let dir = directory(storage);
    let goals = |side: &pes_world::records::MatchSide| {
        side.goals.iter().map(|g| u32::from(*g)).sum::<u32>()
    };
    let profile_name = |p: i32| match p {
        // CHOSEN: the computer's side of a match against it.
        0 => "COM".to_string(),
        p => dir
            .get(&p)
            .map_or_else(|| format!("Profile {p}"), |k| k.name.clone()),
    };
    let name = |side: &pes_world::records::MatchSide| {
        if side.name.is_empty() || side.profile.get() == 0 {
            profile_name(side.profile.get())
        } else {
            side.name.clone()
        }
    };
    // Newest first through the whole history, a chunk at a time: the page's
    // rows are the filtered matches after the pages before it, and one more
    // tells whether an older page exists.
    let wanted = filter.limit + 1;
    let skip = filter.page * filter.limit;
    let mut selected: Vec<(pes_world::records::MatchRecord, Option<&'static str>)> = Vec::new();
    let (mut before, mut seen, mut passed) = (u64::MAX, 0usize, 0usize);
    'scan: loop {
        let chunk = storage
            .matches_before(before, SCAN_CHUNK)
            .unwrap_or_default();
        let Some(last) = chunk.last() else { break };
        before = last.match_id.get();
        for m in chunk {
            seen += 1;
            let p = match_pool(&dir, &m);
            let keep = pool.is_none_or(|want| p == Some(want))
                && filter.player.as_deref().is_none_or(|want| {
                    let mut names = vec![name(&m.home), name(&m.away)];
                    names.extend(m.extras.iter().map(|(p, _)| profile_name(p.get())));
                    names.iter().any(|n| n.to_lowercase().contains(want))
                });
            if keep {
                passed += 1;
                if passed > skip {
                    selected.push((m, p));
                    if selected.len() >= wanted {
                        break 'scan;
                    }
                }
            }
            if seen >= SCAN_CAP {
                break 'scan;
            }
        }
    }
    let has_more = selected.len() > filter.limit;
    selected.truncate(filter.limit);
    let unfiltered = pool.is_none() && filter.player.is_none();
    let rows: Vec<Value> = selected
        .iter()
        .map(|(m, p)| (m, *p))
        .map(|(m, p)| {
            let team = |t: Option<u16>| teams.label(p.unwrap_or(""), t);
            // A two-a-side match: the captain, then the partner the record
            // holds for that side (names from the directory).
            let members = |side: Side, captain: &pes_world::records::MatchSide| {
                let mut who = vec![name(captain)];
                who.extend(
                    m.extras
                        .iter()
                        .filter(|(_, s)| *s == side)
                        .map(|(e, _)| profile_name(e.get())),
                );
                who
            };
            let member_ids = |side: Side, captain: &pes_world::records::MatchSide| {
                let mut ids = vec![captain.profile.get()];
                ids.extend(
                    m.extras
                        .iter()
                        .filter(|(_, s)| *s == side)
                        .map(|(e, _)| e.get()),
                );
                ids
            };
            let mut v = json!({
                "id": m.match_id.get(),
                "title": p,
                "homeProfiles": member_ids(Side::Home, &m.home),
                "awayProfiles": member_ids(Side::Away, &m.away),
                "homePlayer": name(&m.home),
                "awayPlayer": name(&m.away),
                "homeMembers": members(Side::Home, &m.home),
                "awayMembers": members(Side::Away, &m.away),
                "scoreHome": goals(&m.home),
                "scoreAway": goals(&m.away),
                "homeTeamId": m.home.team,
                "awayTeamId": m.away.team,
                "homeTeam": team(m.home.team),
                "awayTeam": team(m.away.team),
                "playedOn": crate::web::utc_time(m.date),
                // Seconds since full time, by the server's clock.
                "endedAgoSeconds": (now - m.date).max(0),
                "ranked": m.ranked,
                "mode": if m.ranked { "ranked" } else { "friendly" },
                // Zero for a match whose kickoff the server did not see.
                "kickoff": (m.started_at > 0).then(|| crate::web::utc_time(m.started_at)),
                // PC is the only platform any title here is played on; a
                // console client would set its own value on the record.
                "platform": "PC",
            });
            // Scorers where the title's goal report names them (PES 2009).
            // Assists and cards are held by no record, so they are not here.
            let scorers: Vec<Value> = m
                .extra
                .as_ref()
                .map(|e| {
                    e.scorers
                        .iter()
                        .map(|g| {
                            json!({
                                "side": match g.side { Side::Home => "home", Side::Away => "away" },
                                "player": (g.player.get() != 0).then(|| profile_name(g.player.get())),
                                "half": match g.period {
                                    Period::FirstHalf => 1,
                                    Period::SecondHalf => 2,
                                    Period::ExtraFirst | Period::ExtraSecond => 3,
                                    Period::Penalties => 4,
                                },
                                "clock": g.clock,
                                "ownGoal": g.own_goal,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !scorers.is_empty() {
                v["scorers"] = json!(scorers);
            }
            v
        })
        .collect();
    json!({
        "matches": rows,
        "page": filter.page,
        "perPage": filter.limit,
        "hasMore": has_more,
        // Known without a scan only when nothing narrows the list.
        "total": unfiltered.then(|| storage.match_count().ok()).flatten(),
    })
}

// --- Public pages -----------------------------------------------------------

/// The public HTML pages, beside the JSON service and under the same switch.
pub fn is_public_page(path: &str) -> bool {
    matches!(
        path,
        "/" | "/live"
            | "/live/matches"
            | "/matches"
            | "/leaderboard"
            | "/transfers"
            | "/standings"
            | "/champions"
            | "/connect"
            | "/rules"
            | "/faq"
            | "/support"
            | "/competitions"
    ) || path.starts_with("/player/")
        || path.starts_with("/competition/")
        || path.starts_with("/connect/")
}

/// One standings row: shared rank, profile id, name and record, within one
/// title's ranking.
pub struct Standing {
    pub pool: &'static str,
    pub rank: usize,
    pub profile: i32,
    pub name: String,
    /// On the title's own scale ([`points_in`]).
    pub points: u32,
    pub stats: PlayerStats,
    /// Index into [`DIVISION_NAMES`] on the PES5/PES6 scale; `None` for a
    /// title whose divisions are not read from the record.
    pub division: Option<u8>,
}

/// Every title's ranking, title by title.
///
/// A PES5/PES6 title ranks every profile with a match or a disconnect by its
/// points, equal points sharing a rank (inferred). A key-value title ranks
/// every profile with a counted match by the World's own order, one rank each,
/// so a rank here is the one its in-game board gives.
pub fn standings(storage: &pes_storage_sqlite::SqliteStorage) -> Vec<Standing> {
    standings_with(storage, &directory(storage))
}

pub(crate) fn standings_with(
    storage: &pes_storage_sqlite::SqliteStorage,
    dir: &BTreeMap<i32, Known>,
) -> Vec<Standing> {
    let mut pools: BTreeMap<&'static str, Vec<(i32, PlayerStats)>> = BTreeMap::new();
    let unranked: std::collections::HashSet<i32> = storage
        .unranked_profiles()
        .unwrap_or_default()
        .into_iter()
        .collect();
    for (id, s) in storage.all_profile_stats().unwrap_or_default() {
        if unranked.contains(&id) {
            continue;
        }
        let Some(pool) = dir.get(&id).and_then(|k| k.pool) else {
            continue;
        };
        let counted = if fixed_scale(pool) {
            s.won + s.drawn + s.lost + s.disconnects > 0
        } else {
            s.played > 0
        };
        if counted {
            pools.entry(pool).or_default().push((id, s));
        }
    }
    let name = |id: i32| dir.get(&id).map(|k| k.name.clone()).unwrap_or_default();
    let mut out = Vec::new();
    for (pool, mut rows) in pools {
        if fixed_scale(pool) {
            rows.sort_by(|a, b| {
                b.1.fixed_points()
                    .cmp(&a.1.fixed_points())
                    .then_with(|| name(a.0).cmp(&name(b.0)))
            });
        } else {
            rows.sort_by(|a, b| {
                RankOrder::Points.compare(&(ProfileId(a.0), a.1), &(ProfileId(b.0), b.1))
            });
        }
        let points: Vec<u32> = rows.iter().map(|(_, s)| points_in(pool, s)).collect();
        for (i, (profile, stats)) in rows.into_iter().enumerate() {
            let mine = points_in(pool, &stats);
            let rank = if fixed_scale(pool) {
                1 + points.iter().take(i).filter(|p| **p > mine).count()
            } else {
                i + 1
            };
            out.push(Standing {
                pool,
                rank,
                profile,
                name: name(profile),
                points: mine,
                stats,
                division: fixed_scale(pool).then(|| stats.fixed_division()),
            });
        }
    }
    out
}

/// What `/standings` is narrowed to: `?country=XX`, `?group=<id>` and
/// `?view=alltime`, which ranks every season's results together (closed
/// seasons from `PlayerStats::past`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StandingsFilter {
    pub country: Option<String>,
    pub group: Option<i32>,
    pub all_time: bool,
}

impl StandingsFilter {
    pub fn from_query(query: &std::collections::HashMap<String, String>) -> Self {
        Self {
            country: query
                .get("country")
                .map(|c| c.trim().to_ascii_uppercase())
                .filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphabetic())),
            group: query.get("group").and_then(|g| g.trim().parse().ok()),
            all_time: query.get("view").is_some_and(|v| v == "alltime"),
        }
    }

    /// Narrow and, for all time, re-rank `all` (rank within its title).
    pub fn apply(
        &self,
        storage: &pes_storage_sqlite::SqliteStorage,
        mut all: Vec<Standing>,
    ) -> Vec<Standing> {
        if *self == Self::default() {
            return all;
        }
        if let Some(country) = &self.country {
            let of: std::collections::HashSet<i32> = storage
                .profile_countries()
                .unwrap_or_default()
                .into_iter()
                .filter(|(_, c)| c == country)
                .map(|(p, _)| p)
                .collect();
            all.retain(|s| of.contains(&s.profile));
        }
        if let Some(group) = self.group {
            let users: std::collections::HashSet<u32> = storage
                .all_group_members()
                .unwrap_or_default()
                .into_iter()
                .filter(|(g, _, _)| *g == group)
                .map(|(_, u, _)| u)
                .collect();
            let profiles: std::collections::HashSet<i32> = storage
                .all_profile_owners()
                .unwrap_or_default()
                .into_iter()
                .filter(|p| users.contains(&p.user))
                .map(|p| p.profile)
                .collect();
            all.retain(|s| profiles.contains(&s.profile));
        }
        if self.all_time {
            for s in &mut all {
                let st = &mut s.stats;
                st.won += st.past.won;
                st.drawn += st.past.drawn;
                st.lost += st.past.lost;
                st.disconnects += st.past.disconnects;
                st.played += st.past.won + st.past.drawn + st.past.lost;
                s.points = points_in(s.pool, st);
                if s.division.is_some() {
                    s.division = Some(s.stats.fixed_division());
                }
            }
            all.sort_by(|a, b| {
                a.pool
                    .cmp(b.pool)
                    .then(b.points.cmp(&a.points))
                    .then_with(|| a.name.cmp(&b.name))
            });
        }
        let mut last: Option<(&'static str, usize, u32, usize)> = None;
        for s in &mut all {
            s.rank = match last {
                Some((pool, n, points, rank)) if pool == s.pool => {
                    if points == s.points {
                        rank
                    } else {
                        n + 1
                    }
                }
                _ => 1,
            };
            let n = match last {
                Some((pool, n, _, _)) if pool == s.pool => n + 1,
                _ => 1,
            };
            last = Some((s.pool, n, s.points, s.rank));
        }
        all
    }

    /// The form that sets it, keeping the current choices.
    pub fn form(&self) -> String {
        use crate::web::esc;
        format!(
            "<form method=\"get\" action=\"/standings\"><label>Country <input name=\"country\" size=\"2\" maxlength=\"2\" value=\"{}\"></label> \
             <label>Group id <input name=\"group\" size=\"5\" value=\"{}\"></label> \
             <label><input type=\"checkbox\" name=\"view\" value=\"alltime\"{}> All time</label> \
             <button>Show</button></form>",
            esc(self.country.as_deref().unwrap_or("")),
            self.group.map(|g| g.to_string()).unwrap_or_default(),
            if self.all_time { " checked" } else { "" }
        )
    }
}

/// `/champions`: each title's season winners, newest first, with when each
/// season ran, then its hall of fame (`pes_world::records::hall_of_fame_points`).
fn champions_body(
    rows: &[pes_world::records::SeasonRow],
    dates: &[(u32, i64)],
    shown: &[&'static str],
) -> String {
    use crate::web::esc;
    let closed = |season: u32| dates.iter().find(|(s, _)| *s == season).map(|d| d.1);
    let day = |at: Option<i64>| {
        at.filter(|t| *t > 0)
            .map(|t| crate::web::utc_time(t).chars().take(10).collect::<String>())
            .unwrap_or_else(|| "-".into())
    };
    let mut out = String::new();
    for pool in shown {
        let winners: Vec<&pes_world::records::SeasonRow> = rows
            .iter()
            .filter(|r| r.pool == *pool && r.position == 1)
            .collect();
        if winners.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "<h2>{}</h2><table><tr><th>Season</th><th>From</th><th>To</th><th>Champion</th><th>Points</th><th>W/D/L</th></tr>",
            esc(&pool_label(pool))
        ));
        for r in &winners {
            let from = r.season.checked_sub(1).and_then(closed);
            out.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td><a href=\"/player/{}\">{}</a></td><td>{}</td><td>{}/{}/{}</td></tr>",
                r.season,
                day(from),
                day(closed(r.season)),
                r.profile.get(),
                esc(&r.name),
                r.points,
                r.won,
                r.drawn,
                r.lost
            ));
        }
        out.push_str("</table>");
        let mut fame: BTreeMap<(i32, String), u32> = BTreeMap::new();
        for r in rows.iter().filter(|r| r.pool == *pool) {
            *fame.entry((r.profile.get(), r.name.clone())).or_default() +=
                pes_world::records::hall_of_fame_points(r.position);
        }
        let mut fame: Vec<_> = fame.into_iter().filter(|(_, p)| *p > 0).collect();
        fame.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0 .1.cmp(&b.0 .1)));
        if !fame.is_empty() {
            out.push_str("<h3>Hall of fame</h3><table><tr><th>Player</th><th>Points</th></tr>");
            for ((id, name), points) in fame {
                out.push_str(&format!(
                    "<tr><td><a href=\"/player/{id}\">{}</a></td><td>{points}</td></tr>",
                    esc(&name)
                ));
            }
            out.push_str("</table>");
        }
    }
    if out.is_empty() {
        out.push_str("<p>No season has closed yet.</p>");
    }
    out
}

/// One player's line on the public disconnect table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisconnectLine {
    pub pool: &'static str,
    pub profile: i32,
    pub name: String,
    pub week: u32,
    pub month: u32,
    pub total: u32,
    /// Disconnects over matches counted with them, in tenths of a percent.
    pub share_permille: u32,
}

/// Every ranked player with a disconnect: the last 7 and 30 days from the
/// disconnect log, the total and share from the record, most first.
pub fn disconnect_table(
    standings: &[Standing],
    week: &[(i32, u32)],
    month: &[(i32, u32)],
) -> Vec<DisconnectLine> {
    let find = |rows: &[(i32, u32)], p: i32| rows.iter().find(|(q, _)| *q == p).map_or(0, |r| r.1);
    let mut out: Vec<DisconnectLine> = standings
        .iter()
        .filter(|s| s.stats.disconnects > 0)
        .map(|s| {
            let st = &s.stats;
            let n = st.won + st.drawn + st.lost + st.disconnects;
            DisconnectLine {
                pool: s.pool,
                profile: s.profile,
                name: s.name.clone(),
                week: find(week, s.profile),
                month: find(month, s.profile),
                total: st.disconnects,
                share_permille: st.disconnects * 1000 / n.max(1),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        a.pool
            .cmp(b.pool)
            .then(b.total.cmp(&a.total))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

fn disconnect_body(rows: &[DisconnectLine]) -> String {
    use crate::web::esc;
    if rows.is_empty() {
        return String::new();
    }
    let lines: String = rows
        .iter()
        .map(|d| {
            format!(
                "<tr><td>{}</td><td><a href=\"/player/{}\">{}</a></td><td>{}</td><td>{}</td><td>{}</td><td>{}.{}</td></tr>",
                esc(&pool_label(d.pool)),
                d.profile,
                esc(&d.name),
                d.week,
                d.month,
                d.total,
                d.share_permille / 10,
                d.share_permille % 10
            )
        })
        .collect();
    format!(
        "<h2>Disconnects</h2><table><tr><th>Game</th><th>Player</th><th>7 days</th><th>30 days</th><th>Total</th><th>%</th></tr>{lines}</table>"
    )
}

/// One pair's line on the team standings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamStanding {
    pub pool: &'static str,
    pub rank: usize,
    pub players: [(i32, String); 2],
    pub won: u32,
    pub drawn: u32,
    pub lost: u32,
    pub points: u32,
}

/// Days a pair's 2 vs 2 matches count for, and the matches it needs to be
/// listed. CHOSEN: 90 days, 5 games.
pub const TEAM_DAYS: i64 = 90;
pub const TEAM_MIN_GAMES: u32 = 5;
/// Matches read per profile for the team standings. CHOSEN.
const TEAM_HISTORY: usize = 500;

/// Standings of two-player sides: every 2 vs 2 match of the last
/// [`TEAM_DAYS`], each side counted for its pair, pairs with at least
/// [`TEAM_MIN_GAMES`] listed by performance points (`performance_points`).
pub fn team_standings(
    matches: &[pes_world::records::MatchRecord],
    dir: &BTreeMap<i32, Known>,
    unranked: &std::collections::HashSet<i32>,
    now: i64,
) -> Vec<TeamStanding> {
    use pes_world::model::Side;
    let mut tally: BTreeMap<(i32, i32), (u32, u32, u32)> = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    for m in matches {
        if m.date < now - TEAM_DAYS * 86_400 || !m.ranked || !seen.insert(m.match_id) {
            continue;
        }
        let players = m.participants();
        if players.len() != 4 {
            continue;
        }
        for side in [Side::Home, Side::Away] {
            let pair: Vec<i32> = players
                .iter()
                .filter(|p| m.side_of(**p) == Some(side))
                .map(|p| p.get())
                .collect();
            let [a, b] = pair[..] else { continue };
            if unranked.contains(&a) || unranked.contains(&b) {
                continue;
            }
            let key = (a.min(b), a.max(b));
            let t = tally.entry(key).or_default();
            match m.winner {
                None => t.1 += 1,
                Some(w) if w == side => t.0 += 1,
                Some(_) => t.2 += 1,
            }
        }
    }
    let name = |id: i32| dir.get(&id).map(|k| k.name.clone()).unwrap_or_default();
    let mut rows: Vec<TeamStanding> = tally
        .into_iter()
        .filter(|(_, (w, d, l))| w + d + l >= TEAM_MIN_GAMES)
        .filter_map(|((a, b), (w, d, l))| {
            let pool = dir.get(&a).and_then(|k| k.pool)?;
            Some(TeamStanding {
                pool,
                rank: 0,
                players: [(a, name(a)), (b, name(b))],
                won: w,
                drawn: d,
                lost: l,
                points: pes_world::records::performance_points(w, d, l, 0),
            })
        })
        .collect();
    rows.sort_by(|x, y| {
        x.pool
            .cmp(y.pool)
            .then(y.points.cmp(&x.points))
            .then_with(|| x.players[0].1.cmp(&y.players[0].1))
    });
    let mut last: Option<(&'static str, usize)> = None;
    for r in &mut rows {
        let n = match last {
            Some((pool, n)) if pool == r.pool => n + 1,
            _ => 1,
        };
        r.rank = n;
        last = Some((r.pool, n));
    }
    rows
}

fn team_standings_body(rows: &[TeamStanding]) -> String {
    use crate::web::esc;
    if rows.is_empty() {
        return String::new();
    }
    let mut out = String::from("<h2>Teams (2 vs 2)</h2>");
    let mut pool: Option<&str> = None;
    for r in rows {
        if pool != Some(r.pool) {
            if pool.is_some() {
                out.push_str("</table>");
            }
            out.push_str(&format!(
                "<h3>{}</h3><table><tr><th>Pos</th><th>Pair</th><th>Points</th><th>W/D/L</th></tr>",
                esc(&pool_label(r.pool))
            ));
            pool = Some(r.pool);
        }
        out.push_str(&format!(
            "<tr><td>{}</td><td><a href=\"/player/{}\">{}</a> and <a href=\"/player/{}\">{}</a></td><td>{}</td><td>{}/{}/{}</td></tr>",
            r.rank,
            r.players[0].0,
            esc(&r.players[0].1),
            r.players[1].0,
            esc(&r.players[1].1),
            r.points,
            r.won,
            r.drawn,
            r.lost
        ));
    }
    out.push_str("</table>");
    out
}

/// The share of matches won, counting disconnects as played:
/// W / (W + D + L + DC), as a percentage with one decimal.
pub fn win_share(s: &PlayerStats) -> String {
    let played = s.won + s.drawn + s.lost + s.disconnects;
    if played == 0 {
        return "0.0%".into();
    }
    format!("{:.1}%", f64::from(s.won) * 100.0 / f64::from(played))
}

/// The newest news item, as a banner: a title starting `[warning]` or
/// `[urgent]` sets the level, anything else is `info` (chosen).
fn banner(announcements: Option<&crate::web_content::AnnouncementsAdmin>) -> String {
    let Some(news) = announcements.and_then(|a| a.newest_news()) else {
        return String::new();
    };
    let (level, title) = if let Some(t) = news.title.strip_prefix("[urgent]") {
        ("urgent", t)
    } else if let Some(t) = news.title.strip_prefix("[warning]") {
        ("warning", t)
    } else {
        ("info", news.title.as_str())
    };
    format!(
        "<div class=\"banner {level}\"><strong>{}</strong> {}</div>",
        crate::web::esc(title.trim()),
        crate::web::esc(&news.body)
    )
}

/// Links to the same page for every title with anything to show, and for all
/// of them, the current one in bold.
fn title_bar(path: &str, pools: &[&'static str], current: Option<&str>) -> String {
    if pools.is_empty() {
        return String::new();
    }
    let mut options = vec![(String::new(), "All titles".to_string())];
    options.extend(pools.iter().map(|p| (p.to_string(), pool_label(p))));
    if options.len() <= 5 {
        crate::web::ui::segmented(path, "title", &options, current)
    } else {
        crate::web::ui::filter_select(path, "title", "Game", &options, current)
    }
}

pub(crate) fn html_page(title: &str, banner: &str, titles: &str, body: &str) -> HttpResponse {
    html_page_with(title, banner, titles, body, "")
}

/// The page chrome. Light by default and dark under
/// `prefers-color-scheme`; `extra_nav` is appended to the menu (the
/// operator's community link).
pub(crate) fn html_page_with(
    title: &str,
    banner: &str,
    titles: &str,
    body: &str,
    extra_nav: &str,
) -> HttpResponse {
    let (bar, strip) = crate::web::nav::public_chrome(extra_nav);
    HttpResponse::html(
        200,
        format!(
            "<!doctype html><html><head><meta charset=\"utf-8\">\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
             <title>{t} - {site}</title>{brand_head}<style>{css}{PUBLIC_CSS}</style></head><body>\
             <header><div class=\"header-inner\">{brand}{bar}</div></header>{strip}\
             <main class=\"wide\">{banner}<h1>{t}</h1>{titles}{body}</main></body></html>",
            t = crate::web::esc(title),
            site = crate::web::nav::brand_name(),
            brand_head = crate::web::nav::brand_head(),
            brand = crate::web::nav::brand_link(),
            css = crate::web::shared_css(),
        ),
    )
}

/// `/credits`: the third-party material the pages show, with its licenses.
/// Public whether or not the stats service is on.
pub fn credits_page() -> HttpResponse {
    let font = crate::web::nav::brand_font_credit();
    let font_item = if font.is_empty() {
        String::new()
    } else {
        format!("<li>{}.</li>", crate::web::esc(&font))
    };
    let body = format!(
        "<ul>{font_item}\
         <li>Icons: <a href=\"https://fontawesome.com\" rel=\"noopener\">Font Awesome Free</a> by Fonticons, Inc., \
         licensed <a href=\"https://fontawesome.com/license/free\" rel=\"noopener\">CC BY 4.0</a>.</li>\
         <li>Country flags: <a href=\"https://github.com/lipis/flag-icons\" rel=\"noopener\">flag-icons</a> by Panayiotis Lipiridis, MIT License.</li></ul>"
    );
    html_page_with("Credits", "", "", &body, "")
}

/// Rules only the public pages use, on top of the shared sheet: the stat
/// cards, banners and the old class names their markup carries.
const PUBLIC_CSS: &str = "\
header .header-inner { max-width: 62rem; }\
main.wide { max-width: 62rem; }\
.banner { padding: 0.6rem 0.8rem; margin-bottom: 1rem; border-radius: var(--radius); color: #1a1a1a; }\
.info { background: #e7f1ff; } .warning { background: #fff3cd; } .urgent { background: #f8d7da; }\
.cards { display: grid; grid-template-columns: repeat(auto-fit, minmax(10rem, 1fr)); gap: 0.75rem; margin: 0.6rem 0 1.25rem; }\
.cards .card { margin: 0; padding: 0.6rem 0.8rem; display: flex; flex-direction: column; }\
.card .k { color: var(--muted); font-size: 0.85rem; } .card .v { font-size: 1.4rem; font-weight: 600; }\
.card .n { color: var(--muted); font-size: 0.8rem; min-height: 1em; }\
.card.ok .v { color: var(--ok); } .card.degraded .v { color: var(--warn); } .card.starting .v { color: var(--muted); }\
.all { font-size: 0.6em; font-weight: 400; margin-left: 0.6em; }\
.scroll { overflow-x: auto; } .flag { font-size: 1.1em; margin-right: 0.3em; }\
.tag { font-size: 0.8em; color: var(--muted); }\
textarea { width: 100%; max-width: 50rem; background: var(--input-bg); color: var(--text); border: 1px solid var(--input-border); border-radius: var(--radius); }\
pre { background: var(--code-bg); padding: 0.6rem; overflow-x: auto; border-radius: var(--radius); }\
img.av { width: 24px; height: 24px; vertical-align: middle; margin-right: 6px; border-radius: 3px; }\
h1 { margin-top: 0; }\
";

/// The `/live` page: per title the players searching, the matches in play,
/// then the rooms with everyone in them; below, relay health and the feed.
fn live_body(
    shown: &[&'static str],
    lobbies: &[PublicLobby],
    want: Option<&str>,
    now: i64,
    ctx: &PublicCtx,
) -> String {
    use crate::web::esc;
    let queue = ctx.feed.queue_sizes();
    let mut body: String = shown
        .iter()
        .map(|pool| {
            let here: Vec<&PublicLobby> = lobbies.iter().filter(|l| lobby_pool(l) == *pool).collect();
            let searching = queue.get(pool).copied().unwrap_or(0);
            if here.is_empty() && searching == 0 {
                return String::new();
            }
            let side = |players: &[String], team: Option<u16>| {
                let t = ctx.teams.label(pool, team);
                let who = if players.is_empty() { "-".to_string() } else { players.join(" + ") };
                if t.is_empty() { esc(&who) } else { format!("{} ({})", esc(&who), esc(&t)) }
            };
            let in_play: String = here
                .iter()
                .filter(|l| l.flags.show_matches)
                .flat_map(|l| l.rooms.iter().map(move |r| (*l, r)))
                .filter_map(|(l, r)| {
                    let g = r.game.as_ref()?;
                    let since = if g.started_at > 0 {
                        h_mm_ss(now.saturating_sub(g.started_at).max(0) as u32)
                    } else {
                        String::new()
                    };
                    Some(format!(
                        "<tr><td>{}</td><td>{}-{}</td><td>{}</td><td>{since}</td><td>{} / {}</td></tr>",
                        side(&g.home, g.home_team),
                        g.score.0,
                        g.score.1,
                        side(&g.away, g.away_team),
                        esc(&l.name),
                        esc(&r.name),
                    ))
                })
                .collect();
            let lobbies_html: String = here
                .iter()
                .map(|l| {
                    let rooms: String = l
                        .rooms
                        .iter()
                        .map(|r| {
                            let score = match &r.game {
                                Some(g) if l.flags.show_matches => format!("{}-{}", g.score.0, g.score.1),
                                _ => String::new(),
                            };
                            format!(
                                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{score}</td></tr>",
                                esc(&r.name),
                                phase_name(r.phase),
                                esc(&r.owner),
                                esc(&r.players.join(", ")),
                            )
                        })
                        .collect();
                    let chat: String = l
                        .chat
                        .iter()
                        .map(|(at, user, text)| {
                            format!("<tr><td>{}</td><td>{}</td><td>{}</td></tr>", hh_mm(*at), esc(user), esc(text))
                        })
                        .collect();
                    // WE9 and WE9 LE lobbies sit under PES5's heading, and
                    // each names its own game.
                    let game = if l.title.as_str() == *pool {
                        String::new()
                    } else {
                        format!(", {}", crate::web::ui::short_title(l.title))
                    };
                    format!(
                        "<h4>{} ({} players{})</h4>\
                         <table><tr><th>Room</th><th>State</th><th>Owner</th><th>Players</th><th>Score</th></tr>{rooms}</table>\
                         <h5>Chat</h5><table>{chat}</table>",
                        esc(&l.name),
                        l.users.len(),
                        esc(&game),
                    )
                })
                .collect();
            let in_play = if in_play.is_empty() {
                "<p>No matches in play</p>".to_string()
            } else {
                format!(
                    "<table><tr><th>Home</th><th>Score</th><th>Away</th><th>Since kick-off</th><th>Room</th></tr>{in_play}</table>"
                )
            };
            format!(
                "<h2>{}</h2><p>Searching for a match: {searching}</p><h3>In play</h3>{in_play}<h3>Rooms</h3>{lobbies_html}",
                esc(&pool_label(pool)),
            )
        })
        .collect();
    // Relay health: a line per relay the server runs.
    let relays = ctx.feed.relay_health();
    body.push_str("<h2>Relays</h2>");
    if relays.is_empty() {
        body.push_str("<p>No relay is running</p>");
    } else {
        body.push_str("<table><tr><th>Relay</th><th>State</th></tr>");
        for (name, state) in relays {
            body.push_str(&format!(
                "<tr><td>{}</td><td>{}</td></tr>",
                esc(&name),
                esc(&state)
            ));
        }
        body.push_str("</table>");
    }
    // The feed: the newest lines rendered now, then polled.
    let (items, last) = ctx.feed.since(0, want);
    let list: String = items
        .iter()
        .rev()
        .take(30)
        .map(|i| format!("<li>{} {}</li>", hh_mm(i.at), esc(&i.text)))
        .collect();
    let query = want.map_or(String::new(), |w| format!("&title={w}"));
    body.push_str(&format!(
        "<h2>Feed</h2><ul id=\"feed\">{list}</ul>\
         <script>(function(){{var last={last},q=\"{query}\",ul=document.getElementById(\"feed\");\
         function poll(){{fetch(\"/live/events?since=\"+last+q).then(function(r){{return r.json()}}).then(function(d){{\
         last=d.last;d.events.forEach(function(e){{var li=document.createElement(\"li\");\
         li.textContent=e.time+\" \"+e.text;ul.insertBefore(li,ul.firstChild)}});\
         while(ul.children.length>30)ul.removeChild(ul.lastChild)}}).catch(function(){{}})}}\
         setInterval(poll,3000)}})()</script>"
    ));
    body
}

/// The `/matches` table from the `/matches/history` JSON.
fn matches_body(v: &Value, countries: &std::collections::HashMap<i32, String>) -> String {
    use crate::web::esc;
    let who = |m: &Value, members: &str, ids: &str, team: &str| {
        let names: Vec<&str> = m[members]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let pool = m["title"].as_str().unwrap_or("");
        let faces: String = m[ids]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_i64)
                    .filter(|id| *id != 0)
                    .map(|id| {
                        format!(
                            "{}{}",
                            avatar_img(pool, id as i32),
                            countries
                                .get(&(id as i32))
                                .map(|c| crate::web::flags::flag_img(c))
                                .unwrap_or_default()
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let team = m[team].as_str().unwrap_or("");
        if team.is_empty() {
            format!("{faces}{}", esc(&names.join(" + ")))
        } else {
            format!("{faces}{} ({})", esc(&names.join(" + ")), esc(team))
        }
    };
    let rows: String = v["matches"]
        .as_array()
        .map(|m| {
            m.iter()
                .map(|m| {
                    let goals: Vec<String> = m["scorers"]
                        .as_array()
                        .map(|g| {
                            g.iter()
                                .map(|g| {
                                    format!(
                                        "{} {}'{}",
                                        g["player"].as_str().unwrap_or(g["side"].as_str().unwrap_or("")),
                                        g["clock"],
                                        if g["ownGoal"].as_bool() == Some(true) { " (og)" } else { "" },
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    format!(
                        "<tr><td>{} ({} ago)</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}-{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                        esc(m["playedOn"].as_str().unwrap_or("")),
                        crate::web_site::span(m["endedAgoSeconds"].as_i64().unwrap_or(0)),
                        esc(m["kickoff"].as_str().unwrap_or("")),
                        esc(&m["title"].as_str().map(pool_label).unwrap_or_default()),
                        if m["mode"] == "ranked" { "Ranked" } else { "Friendly" },
                        who(m, "homeMembers", "homeProfiles", "homeTeam"),
                        m["scoreHome"],
                        m["scoreAway"],
                        who(m, "awayMembers", "awayProfiles", "awayTeam"),
                        esc(&goals.join(", ")),
                        esc(m["platform"].as_str().unwrap_or("")),
                        m["id"],
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    format!(
        "<div class=\"scroll\"><table><tr><th>Ended</th><th>Kick-off</th><th>Title</th><th>Mode</th><th>Home</th><th>Score</th><th>Away</th><th>Scorers</th><th>Platform</th><th>Match</th></tr>{rows}</table></div>"
    )
}

/// The `/standings` tables. A PES5/PES6 title is grouped by division, top
/// first; the other titles are one table.
fn standings_body(shown: &[&'static str], all: &[Standing]) -> String {
    use crate::web::esc;
    let table = |rows: Vec<&Standing>| -> String {
        let rows: String = rows
            .iter()
            .map(|s| {
                format!(
                    "<tr><td>{}</td><td>{}<a href=\"/player/{}\">{}</a></td><td>{}</td><td>{}/{}/{}</td><td>{}</td><td>{}</td></tr>",
                    s.rank,
                    avatar_img(s.pool, s.profile),
                    s.profile,
                    esc(&s.name),
                    s.points,
                    s.stats.won,
                    s.stats.drawn,
                    s.stats.lost,
                    s.stats.disconnects,
                    win_share(&s.stats),
                )
            })
            .collect();
        format!(
            "<table><tr><th>Pos</th><th>Player</th><th>Points</th><th>W/D/L</th><th>DC</th><th>%</th></tr>{rows}</table>"
        )
    };
    shown
        .iter()
        .filter_map(|pool| {
            let rows: Vec<&Standing> = all.iter().filter(|s| s.pool == *pool).collect();
            if rows.is_empty() {
                return None;
            }
            let inner = if rows.iter().any(|s| s.division.is_some()) {
                (0..DIVISION_NAMES.len() as u8)
                    .rev()
                    .filter_map(|d| {
                        let group: Vec<&Standing> = rows
                            .iter()
                            .copied()
                            .filter(|s| s.division == Some(d))
                            .collect();
                        (!group.is_empty()).then(|| {
                            format!(
                                "<h3>Division {}</h3>{}",
                                DIVISION_NAMES[usize::from(d)],
                                table(group)
                            )
                        })
                    })
                    .collect()
            } else {
                table(rows)
            };
            Some(format!("<h2>{}</h2>{inner}", esc(&pool_label(pool))))
        })
        .collect()
}

/// `/rules`: the operator's news items whose title starts with `[rules]` or
/// `[faq]`, edited on the Announcements page (**chosen**: the tag keeps one
/// editing mechanism for news and for these pages).
fn rules_body(announcements: Option<&crate::web_content::AnnouncementsAdmin>) -> String {
    use crate::web::esc;
    let items = announcements.map(|a| a.tagged_news()).unwrap_or_default();
    if items.is_empty() {
        return "<p>Nothing here yet</p>".into();
    }
    items
        .iter()
        .map(|n| {
            format!(
                "<h2>{}</h2><p>{}</p>",
                esc(&n.title),
                esc(&n.body).replace('\n', "<br>")
            )
        })
        .collect()
}

/// Answer a public page, or `None` when the path is not one.
pub fn page(
    request: &HttpRequest,
    path: &str,
    board: &PublicBoard,
    storage: Option<&Arc<Mutex<pes_storage_sqlite::SqliteStorage>>>,
    announcements: Option<&crate::web_content::AnnouncementsAdmin>,
    ctx: &PublicCtx,
) -> Option<HttpResponse> {
    use crate::web::esc;
    if request.method != "GET" || !is_public_page(path) {
        return None;
    }
    let banner = banner(announcements);
    let query = crate::web::form_fields(&request.query);
    let want = wanted_pool(&query);
    let lobbies = board.lock().expect("no panic holds this lock").clone();
    let site = crate::web_site::Site::load(storage);
    let extra_nav = site.menu(ctx.config);
    let html_page = |title: &str, banner: &str, titles: &str, body: &str| {
        html_page_with(title, banner, titles, body, &extra_nav)
    };
    let dir = storage
        .map(|s| directory(&s.lock().expect("no panic holds this lock")))
        .unwrap_or_default();
    // Every title with a lobby or a placed profile, in name order.
    let mut pools: Vec<&'static str> = lobbies
        .iter()
        .map(lobby_pool)
        .chain(dir.values().filter_map(|k| k.pool))
        .filter(|p| !p.is_empty())
        .collect();
    pools.sort_by_key(|p| pool_label(p));
    pools.dedup();
    // A player page is one profile of one title already.
    let titles = if path.starts_with("/player/") {
        String::new()
    } else {
        title_bar(path, &pools, want)
    };
    let shown: Vec<&'static str> = pools
        .iter()
        .copied()
        .filter(|p| want.is_none_or(|w| w == *p))
        .collect();
    match path {
        "/live" => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let body = live_body(&shown, &lobbies, want, now, ctx);
            let status = crate::web_site::status_block(&crate::web_site::status_json(
                &lobbies, ctx.feed, now,
            ));
            Some(html_page(
                "Live",
                &banner,
                &titles,
                &format!("{status}{body}"),
            ))
        }
        "/matches" => {
            let storage = storage?;
            let mut filter = MatchFilter::from_query(&query);
            if !query.contains_key("limit") {
                filter.limit = crate::web_site::PAGE_ROWS;
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let countries: std::collections::HashMap<i32, String> = storage
                .lock()
                .expect("no panic holds this lock")
                .profile_countries()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let v = history_filtered(
                &storage.lock().expect("no panic holds this lock"),
                want,
                ctx.teams,
                &filter,
                now,
            );
            let more = v["hasMore"].as_bool().unwrap_or(false);
            Some(html_page(
                "Matches",
                &banner,
                &titles,
                &format!(
                    "<p><a href=\"/live/matches\">Matches in play</a></p>{}{}",
                    filter.controls(more, want),
                    matches_body(&v, &countries)
                ),
            ))
        }
        "/transfers" => {
            let ml_titles = crate::web_transfers::served(ctx.config, want);
            if ml_titles.is_empty() {
                return Some(HttpResponse::text(404, "Not found\n"));
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let (page, limit) = crate::web_site::page_of(&query);
            let kind = crate::web_transfers::kind_of(&query);
            let v = crate::web_transfers::feed_json(ctx.clubs, &ml_titles, kind, now, page, limit);
            let bar = title_bar(
                "/transfers",
                &crate::web_transfers::served_pools(ctx.config),
                want,
            );
            Some(html_page(
                "Transfer centre",
                &banner,
                &format!(
                    "{}{bar}",
                    crate::web::ui::games_line("PES 2011 to PES 2014 (Master League Online)")
                ),
                &crate::web_transfers::body(&v, want, kind),
            ))
        }
        "/leaderboard" => {
            let storage = storage?;
            let (page, limit) = crate::web_site::page_of(&query);
            let db = storage.lock().expect("no panic holds this lock");
            let filter = StandingsFilter::from_query(&query);
            let all = filter.apply(&db, standings_with(&db, &dir));
            let countries = db
                .profile_countries()
                .unwrap_or_default()
                .into_iter()
                .collect();
            drop(db);
            Some(html_page(
                "Leaderboard",
                &banner,
                &titles,
                &crate::web_site::leaderboard_body(
                    &all,
                    &countries,
                    &ctx.config.divisions,
                    &shown,
                    want,
                    &crate::web_site::BoardFilter::from_query(&query),
                    filter.country.as_deref(),
                    page,
                    limit,
                ),
            ))
        }
        "/live/matches" => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let (page, limit) = crate::web_site::page_of(&query);
            let v = crate::web_site::live_matches_json(&lobbies, ctx.teams, want, now, page, limit);
            Some(html_page(
                "Matches in play",
                &banner,
                &titles,
                &format!(
                    "<p><a href=\"/matches\">Finished matches</a></p>{}",
                    crate::web_site::live_matches_body(&v, "/live/matches", want)
                ),
            ))
        }
        "/champions" => {
            let storage = storage?;
            let db = storage.lock().expect("no panic holds this lock");
            let body = champions_body(
                &db.season_history().unwrap_or_default(),
                &db.season_dates().unwrap_or_default(),
                &shown,
            );
            drop(db);
            Some(html_page("Champions", &banner, &titles, &body))
        }
        "/standings" => {
            let storage = storage?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let db = storage.lock().expect("no panic holds this lock");
            let filter = StandingsFilter::from_query(&query);
            let all = filter.apply(&db, standings_with(&db, &dir));
            let unranked: std::collections::HashSet<i32> = db
                .unranked_profiles()
                .unwrap_or_default()
                .into_iter()
                .collect();
            let teams: Vec<TeamStanding> = team_standings(
                &db.recent_matches(TEAM_HISTORY).unwrap_or_default(),
                &dir,
                &unranked,
                now,
            )
            .into_iter()
            .filter(|t| shown.contains(&t.pool))
            .collect();
            let dcs: Vec<DisconnectLine> = disconnect_table(
                &all,
                &db.profile_disconnects_since(now - 7 * 86_400)
                    .unwrap_or_default(),
                &db.profile_disconnects_since(now - 30 * 86_400)
                    .unwrap_or_default(),
            )
            .into_iter()
            .filter(|d| shown.contains(&d.pool))
            .collect();
            drop(db);
            Some(html_page(
                "Standings",
                &banner,
                &titles,
                &format!(
                    "{}{}{}{}",
                    filter.form(),
                    standings_body(&shown, &all),
                    team_standings_body(&teams),
                    disconnect_body(&dcs)
                ),
            ))
        }
        "/competitions" => {
            let storage = storage?;
            let all =
                crate::web_competitions::load(&storage.lock().expect("no panic holds this lock"));
            Some(html_page(
                "Competitions",
                &banner,
                &format!(
                    "{}{titles}",
                    crate::web::ui::games_line(
                        "PES 5, WE9, PES 6, WE 2007 and PES 2011 to PES 2019. PES 2020 and PES 2021 run events instead."
                    )
                ),
                &crate::web_competitions::list_body(&all, want),
            ))
        }
        p if p.starts_with("/competition/") => {
            let storage = storage?;
            let all =
                crate::web_competitions::load(&storage.lock().expect("no panic holds this lock"));
            let Some(body) =
                crate::web_competitions::detail_body(&all, p.trim_start_matches("/competition/"))
            else {
                return Some(HttpResponse::text(404, "Not found\n"));
            };
            Some(html_page("Competition", &banner, &titles, &body))
        }
        p if p == "/connect" || p.starts_with("/connect/") => {
            Some(HttpResponse::redirect("/login"))
        }
        "/rules" => Some(html_page(
            "Rules",
            &banner,
            "",
            &if site.rules.trim().is_empty() {
                rules_body(announcements)
            } else {
                crate::web_site::text_page_body(&site.rules)
            },
        )),
        "/faq" => Some(html_page(
            "FAQ",
            &banner,
            "",
            &crate::web_site::text_page_body(&site.faq),
        )),
        "/support" => Some(html_page(
            "Support",
            &banner,
            "",
            &crate::web_site::text_page_body(&site.support),
        )),
        "/" => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            let section = |title: &str, href: &str, inner: &str| {
                format!(
                    "<section><h2>{title} <a class=\"all\" href=\"{href}\">View all</a></h2>{inner}</section>"
                )
            };
            let status = crate::web_site::status_block(&crate::web_site::status_json(
                &lobbies, ctx.feed, now,
            ));
            let live =
                crate::web_site::live_matches_json(&lobbies, ctx.teams, None, now, 0, HOME_ROWS);
            let mut body = format!(
                "{status}{}",
                section(
                    "Matches in play",
                    "/live/matches",
                    &crate::web_site::live_matches_table(&live)
                )
            );
            if let Some(storage) = storage {
                let db = storage.lock().expect("no panic holds this lock");
                let recent = history_filtered(
                    &db,
                    None,
                    ctx.teams,
                    &MatchFilter {
                        player: None,
                        page: 0,
                        limit: HOME_ROWS,
                    },
                    now,
                );
                body.push_str(&section(
                    "Finished matches",
                    "/matches",
                    &matches_body(
                        &recent,
                        &db.profile_countries()
                            .unwrap_or_default()
                            .into_iter()
                            .collect(),
                    ),
                ));
                let all = standings_with(&db, &dir);
                let countries = db
                    .profile_countries()
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                drop(db);
                let boards: String = shown
                    .iter()
                    .take(HOME_BOARDS)
                    .map(|pool| {
                        let v = crate::web_site::leaderboard_json(
                            &all,
                            &countries,
                            &ctx.config.divisions,
                            Some(pool),
                            &Default::default(),
                            0,
                            HOME_ROWS,
                        );
                        format!(
                            "<h3>{}</h3>{}",
                            crate::web::esc(&pool_label(pool)),
                            crate::web_site::leaderboard_table(&v)
                        )
                    })
                    .collect();
                if !boards.is_empty() {
                    body.push_str(&section("Leaderboard", "/leaderboard", &boards));
                }
            }
            let ml = crate::web_transfers::served(ctx.config, None);
            if !ml.is_empty() {
                let v = crate::web_transfers::feed_json(ctx.clubs, &ml, None, now, 0, HOME_ROWS);
                body.push_str(&section(
                    "Transfer centre",
                    "/transfers",
                    &crate::web_transfers::feed_table(&v),
                ));
            }
            body.push_str(
                "<section><h2>Join</h2><p><a href=\"/account\">Log in to download the game files</a> \
                 <a href=\"/rules\">Rules</a> <a href=\"/faq\">FAQ</a> <a href=\"/support\">Support</a></p></section>",
            );
            Some(html_page("Home", &banner, "", &body))
        }
        p => {
            let storage = storage?;
            let key = p.trim_start_matches("/player/");
            let v = profile(&storage.lock().expect("no panic holds this lock"), key);
            let Some(v) = v else {
                return Some(HttpResponse::text(404, "Not found\n"));
            };
            let title_row = format!(
                "<tr><th>Title</th><td>{}</td></tr>",
                esc(&v["title"]
                    .as_str()
                    .map(pool_label)
                    .unwrap_or_else(|| "-".into()))
            );
            let rows: String = [
                ("Rank", "rank"),
                ("Points", "points"),
                ("Division", "division"),
                ("Games", "games"),
                ("Wins", "wins"),
                ("Draws", "draws"),
                ("Losses", "losses"),
                ("Disconnects", "disconnects"),
                ("Goals scored", "goalsScored"),
                ("Goals allowed", "goalsAllowed"),
                ("Current streak", "winningStreakCurrent"),
                ("Best streak", "winningStreakBest"),
                ("Win %", "winningPct"),
                ("Play time", "playTime"),
            ]
            .iter()
            .filter(|(_, k)| !(*k == "division" && v[*k].is_null()))
            .map(|(label, k)| {
                let value = match &v[*k] {
                    Value::String(s) => s.clone(),
                    Value::Null => "-".into(),
                    other => other.to_string(),
                };
                format!("<tr><th>{label}</th><td>{}</td></tr>", esc(&value))
            })
            .collect();
            Some(html_page(
                v["name"].as_str().unwrap_or("Player"),
                &banner,
                &titles,
                &format!(
                    "{}<table>{title_row}{rows}</table>{}",
                    v["title"]
                        .as_str()
                        .zip(v["id"].as_i64())
                        .map(|(pool, id)| avatar_img(pool, id as i32).replace(
                            "width=\"24\" height=\"24\"",
                            "width=\"96\" height=\"96\" style=\"width:96px;height:96px;margin:0 0 .5em\""
                        ))
                        .unwrap_or_default(),
                    v["id"]
                        .as_i64()
                        .zip(Some(storage))
                        .map(|(id, s)| crate::web_competitions::profile_body(
                            &crate::web_competitions::load(&s.lock().expect("no panic holds this lock")),
                            ProfileId(id as i32)
                        ))
                        .unwrap_or_default()
                ),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_storage::Storage;
    use pes_world::command::Event;
    use pes_world::ids::{ProfileId, UserId};

    #[test]
    fn a_player_with_no_matches_is_not_on_the_public_standings() {
        let mut db = pes_storage_sqlite::SqliteStorage::in_memory().unwrap();
        db.apply(
            1,
            &[
                Event::ProfileCreated {
                    profile: ProfileId(5),
                    user: UserId(5),
                    name: "idle".into(),
                    slot: 0,
                },
                Event::ProfileTitled {
                    profile: ProfileId(5),
                    title: "pes2013".into(),
                },
            ],
        )
        .unwrap();
        assert!(standings(&db).is_empty());
    }
}

#[cfg(test)]
mod team_standings_tests {
    use super::*;
    use pes_world::ids::{MatchId, ProfileId};
    use pes_world::model::{Period, Side};
    use pes_world::records::{MatchRecord, MatchSide};

    fn side(profile: i32) -> MatchSide {
        MatchSide {
            profile: ProfileId(profile),
            name: String::new(),
            team: None,
            goals: [0; 5],
            progress: None,
        }
    }

    fn pair_match(id: u64, date: i64, winner: Option<Side>) -> MatchRecord {
        MatchRecord {
            match_id: MatchId(id),
            date,
            home: side(1),
            away: side(3),
            winner,
            reason: pes_world::command::MatchEndReason::Normal,
            abandoned_by: None,
            last_period: Period::SecondHalf,
            duration: 0,
            started_at: 0,
            extras: vec![(ProfileId(2), Side::Home), (ProfileId(4), Side::Away)],
            ranked: true,
            coop: None,
            season: 0,
            extra: None,
        }
    }

    #[test]
    fn the_stats_render_as_xml_without_addresses() {
        let v = json!({
            "playerCount": 1,
            "lobbies": [{
                "type": "open", "showMatches": true, "checkRosterHash": false,
                "name": "Lobby <1>", "playerCount": 1, "roomCount": 0,
                "matchesInProgress": 0, "users": ["A&B"]
            }]
        });
        let xml = stats_xml(&v);
        assert!(xml.starts_with("<?xml"), "{xml}");
        assert!(xml.contains("<stats playerCount=\"1\""), "{xml}");
        assert!(xml.contains("name=\"Lobby &lt;1&gt;\""), "{xml}");
        assert!(xml.contains("showMatches=\"True\""), "{xml}");
        assert!(xml.contains("<user profile=\"A&amp;B\"/>"), "{xml}");
        assert!(!xml.contains("ip="), "{xml}");
        let online = online_xml(&json!({"users": [{"name": "A", "lobby": "L"}]}));
        assert!(online.contains("<users count=\"1\""), "{online}");
    }

    #[test]
    fn the_query_commands_answer_in_pipe_delimited_lines() {
        let lobby = |name: &str, users: &[(i32, &str)]| PublicLobby {
            id: pes_world::ids::LobbyId(0),
            title: pes_proto::Title::Pes6,
            name: name.into(),
            type_code: 31,
            flags: pes_world::world::LobbyFlags::default(),
            users: users
                .iter()
                .map(|(i, n)| (ProfileId(*i), n.to_string()))
                .collect(),
            rooms: Vec::new(),
            chat: Vec::new(),
        };
        let lobbies = [
            lobby("East", &[(7, "Ana")]),
            lobby("West", &[(8, "Ben"), (9, "Cid")]),
        ];
        let q = |pairs: &[(&str, &str)]| -> std::collections::HashMap<String, String> {
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        assert_eq!(
            query_text(&q(&[("cmd", "getNumPlayers")]), &lobbies, None),
            "3"
        );
        assert_eq!(
            query_text(&q(&[("cmd", "getLobbyList")]), &lobbies, None),
            "0|31|East|1\n1|31|West|2\n"
        );
        assert_eq!(
            query_text(
                &q(&[("cmd", "getPlayerList"), ("lobby", "1")]),
                &lobbies,
                None
            ),
            "0|8|Ben|0||0|0\n1|9|Cid|0||0|0\n"
        );
        assert_eq!(
            query_text(
                &q(&[("cmd", "getPlayerList"), ("lobby", "5")]),
                &lobbies,
                None
            ),
            "That lobby doesn't exist!"
        );
        assert_eq!(query_text(&q(&[("cmd", "nothing")]), &lobbies, None), "");
    }

    #[test]
    fn the_champions_page_names_each_seasons_winner_and_its_dates() {
        use pes_world::records::SeasonRow;
        let row = |season: u32, position: u32, name: &str| SeasonRow {
            season,
            pool: "pes6".into(),
            profile: ProfileId(position as i32),
            name: name.into(),
            position,
            points: 10,
            games: 3,
            won: 3,
            lost: 0,
            drawn: 0,
            disconnects: 0,
        };
        let rows = [row(2, 1, "Ana"), row(2, 2, "Ben"), row(1, 1, "Ben")];
        let body = champions_body(&rows, &[(1, 1_790_000_000), (2, 1_791_000_000)], &["pes6"]);
        assert!(body.contains(">Ana<"), "{body}");
        assert!(body.contains("Hall of fame"), "{body}");
        assert!(!champions_body(&[], &[], &["pes6"]).contains("<table>"));
    }

    #[test]
    fn the_match_filter_reads_its_query() {
        let q: std::collections::HashMap<String, String> = [("player", " Zoki "), ("page", "2")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let f = MatchFilter::from_query(&q);
        assert_eq!(
            f,
            MatchFilter {
                player: Some("zoki".into()),
                page: 2,
                limit: HISTORY_LEN
            }
        );
        let controls = f.controls(true, None);
        assert!(controls.contains("player=zoki&page=1"), "{controls}");
        assert!(controls.contains("player=zoki&page=3"), "{controls}");
        assert!(!f.controls(false, None).contains("page=3"));
    }

    #[test]
    fn the_standings_filter_reads_its_query() {
        let q: std::collections::HashMap<String, String> =
            [("country", "rs"), ("group", "7"), ("view", "alltime")]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
        let f = StandingsFilter::from_query(&q);
        assert_eq!(
            f,
            StandingsFilter {
                country: Some("RS".into()),
                group: Some(7),
                all_time: true
            }
        );
        let bad: std::collections::HashMap<String, String> =
            [("country".to_string(), "<b>".to_string())].into();
        assert_eq!(StandingsFilter::from_query(&bad).country, None);
    }

    #[test]
    fn the_disconnect_table_lists_players_who_left_most_first() {
        let line = |profile: i32, disconnects: u32, won: u32| Standing {
            pool: "pes6",
            rank: 1,
            profile,
            name: format!("p{profile}"),
            points: 0,
            stats: PlayerStats {
                won,
                disconnects,
                ..Default::default()
            },
            division: None,
        };
        let all = [line(1, 0, 5), line(2, 1, 3), line(3, 3, 1)];
        let rows = disconnect_table(&all, &[(3, 1)], &[(3, 2), (2, 1)]);
        assert_eq!(rows.iter().map(|r| r.profile).collect::<Vec<_>>(), [3, 2]);
        assert_eq!((rows[0].week, rows[0].month, rows[0].total), (1, 2, 3));
        assert_eq!(rows[0].share_permille, 750);
        assert_eq!(rows[1].share_permille, 250);
    }

    #[test]
    fn a_pair_is_listed_after_five_recent_matches() {
        let now = 100 * 86_400;
        let dir: BTreeMap<i32, Known> = (1..=4)
            .map(|id| {
                (
                    id,
                    Known {
                        id,
                        name: format!("p{id}"),
                        pool: Some("pes6"),
                    },
                )
            })
            .collect();
        let mut matches: Vec<MatchRecord> = (0..5)
            .map(|i| pair_match(i, now - 86_400, Some(Side::Home)))
            .collect();
        // Older than the window: not counted.
        matches.push(pair_match(9, now - 95 * 86_400, Some(Side::Away)));
        let rows = team_standings(&matches, &dir, &Default::default(), now);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].players[0].0, 1);
        assert_eq!((rows[0].won, rows[0].lost), (5, 0));
        assert_eq!((rows[1].rank, rows[1].lost), (2, 5));
        let four = matches[..4].to_vec();
        assert!(team_standings(&four, &dir, &Default::default(), now).is_empty());
        let banned: std::collections::HashSet<i32> = [2].into();
        assert_eq!(team_standings(&matches, &dir, &banned, now).len(), 1);
    }
}
