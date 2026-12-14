//! The public `/events` page: the operator's online tournaments (`[[events]]`
//! in `EVENT` mode), their matchmaking windows, and each event's rating
//! leaderboard.
//!
//! The leaderboard is the web page only. The client has no command that reads
//! an event ranking (its event commands are list, info, main menu and entry;
//! see `docs/pes-online-events-and-myclub.md`), so there is nothing to serve
//! it through in game.

use pes_era_keyvalue::competitions::{self as comp, Matchmaking};
use pes_era_keyvalue::player_settings::PlayerSettings;
use pes_service_gate::http::HttpResponse;

use crate::web::esc;

/// Rows shown per leaderboard.
const BOARD_ROWS: usize = 50;

/// What the page reads: the schedule and the records the events keep.
#[derive(Clone)]
pub struct EventsView {
    pub schedule: comp::SharedSchedule,
    pub settings: PlayerSettings,
}

/// `YYYY-MM-DD HH:MM` UTC.
fn utc(at: i64) -> String {
    let days = at.div_euclid(86_400);
    let secs = at.rem_euclid(86_400);
    // Civil date from days since the epoch (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}",
        secs / 3_600,
        secs % 3_600 / 60
    )
}

fn days_label(days: u8) -> String {
    if days == comp::DAYS_ALL {
        return "every day".into();
    }
    if days == comp::DAYS_WEEKEND {
        return "weekends".into();
    }
    ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        .iter()
        .enumerate()
        .filter(|(i, _)| days & (1 << i) != 0)
        .map(|(_, d)| *d)
        .collect::<Vec<_>>()
        .join(", ")
}

fn window_label(w: &comp::Window) -> String {
    format!(
        "{} from {:02}:{:02} UTC for {} min",
        days_label(w.days),
        w.start_minute / 60,
        w.start_minute % 60,
        w.minutes
    )
}

fn state(e: &comp::Event, now: i64) -> String {
    if now < e.start {
        return format!("Starts {}", utc(e.start));
    }
    if e.end <= now {
        return "Ended".into();
    }
    match e.matchmaking(now) {
        Some(Matchmaking::Open) => "Matchmaking open".into(),
        Some(Matchmaking::Opens(at)) => format!("Matchmaking opens {}", utc(at)),
        None => "No matchmaking window left".into(),
    }
}

pub fn body(view: &EventsView, now: i64) -> String {
    let schedule = view.schedule.current();
    let events: Vec<&comp::Event> = schedule
        .events
        .iter()
        .filter(|e| e.mode == "EVENT")
        .collect();
    if events.is_empty() {
        return "<p>No online tournaments are scheduled.</p>".into();
    }
    events
        .into_iter()
        .map(|e| event_section(view, e, now))
        .collect()
}

fn event_section(view: &EventsView, e: &comp::Event, now: i64) -> String {
    let windows = if e.windows.is_empty() {
        "<li>Any time while the event runs</li>".to_string()
    } else {
        e.windows
            .iter()
            .map(|w| format!("<li>{}</li>", esc(&window_label(w))))
            .collect()
    };
    let entry = if e.invite.is_empty() {
        "Open to everyone"
    } else {
        "Invitation only"
    };
    let boards: String = by_title(&view.settings, comp::event_board_all(&view.settings, e.id))
        .into_iter()
        .map(|(title, board)| board_section(title.as_deref(), &board))
        .collect();
    let boards = if boards.is_empty() {
        "<h3>Leaderboard</h3><p>No results yet.</p>".to_string()
    } else {
        boards
    };
    format!(
        "<h2>{name}</h2><p>{state}. {entry}. {start} to {end} UTC.</p>\
         <h3>Matchmaking windows</h3><ul>{windows}</ul>\
         {boards}",
        name = esc(&e.name),
        state = esc(&state(e, now)),
        start = utc(e.start),
        end = utc(e.end),
    )
}

/// An event leaderboard: player id and rating, best first.
type Board = Vec<(i64, comp::EventRating)>;

/// One event's board split by the title each player plays, so players of two
/// titles entered in the same event never rank against each other. Untagged
/// players (a store that never learned a title) come first, as one group.
fn by_title(settings: &PlayerSettings, board: Board) -> Vec<(Option<String>, Board)> {
    let mut groups: std::collections::BTreeMap<Option<String>, Board> =
        std::collections::BTreeMap::new();
    for (pid, rating) in board {
        groups
            .entry(settings.title_of(pid))
            .or_default()
            .push((pid, rating));
    }
    groups.into_iter().collect()
}

/// `pes2021` as `PES 2021`; anything else as given.
fn title_label(title: &str) -> String {
    match title.strip_prefix("pes") {
        Some(year) if !year.is_empty() && year.bytes().all(|b| b.is_ascii_digit()) => {
            format!("PES {year}")
        }
        _ => title.to_string(),
    }
}

fn board_section(title: Option<&str>, board: &[(i64, comp::EventRating)]) -> String {
    let rows: String = board
        .iter()
        .take(BOARD_ROWS)
        .enumerate()
        .map(|(i, (pid, r))| {
            let name = if r.name.is_empty() {
                pid.to_string()
            } else {
                r.name.clone()
            };
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                i + 1,
                esc(&name),
                r.rating,
                r.played(),
                r.won,
                r.drawn,
                r.lost
            )
        })
        .collect();
    let heading = match title {
        Some(t) => format!("Leaderboard, {}", esc(&title_label(t))),
        None => "Leaderboard".to_string(),
    };
    format!(
        "<h3>{heading}</h3><table><tr><th>#</th><th>Player</th><th>Rating</th><th>Played</th><th>Won</th><th>Drawn</th><th>Lost</th></tr>{rows}</table>"
    )
}

pub fn page(view: &EventsView, now: i64) -> HttpResponse {
    crate::web_public::html_page(
        "Events",
        "",
        &format!(
            "{}<p class=\"muted\">Played on PES 2018 to PES 2021. PES 2016 and PES 2017 have the \
             event screens but have not been played on a client.</p>",
            crate::web::ui::games_line("PES 2016 to PES 2021")
        ),
        &body(view, now),
    )
}

/// Every configured event and league with its window and how many players
/// have a rating in it, for the admin page. Read only: the schedule is
/// read from the configuration at start-up.
pub fn admin_body(view: &EventsView, now: i64) -> String {
    let rows: String = view
        .schedule
        .current()
        .events
        .iter()
        .map(|e| {
            let entrants = comp::event_board_all(&view.settings, e.id).len();
            let windows = if e.windows.is_empty() {
                "Any time".to_string()
            } else {
                e.windows
                    .iter()
                    .map(window_label)
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            format!(
                "<tr><td>{}</td><td>{}</td><td>{} {}</td><td>{} to {}</td><td>{}</td>\
                 <td>{}</td><td>{}</td><td>{}</td></tr>",
                e.id,
                esc(&e.name),
                esc(&e.mode),
                esc(&e.kind),
                utc(e.start),
                utc(e.end),
                esc(&state(e, now)),
                esc(&windows),
                if e.invite.is_empty() {
                    "Open".to_string()
                } else {
                    format!("{} invited", e.invite.len())
                },
                entrants,
            )
        })
        .collect();
    let events = if rows.is_empty() {
        "<p>No events are configured.</p>".to_string()
    } else {
        format!(
            "<div class=\"card\"><h2>Events</h2><table><tr><th>Id</th><th>Name</th><th>Mode</th>\
             <th>Runs</th><th>State</th><th>Matchmaking</th><th>Entry</th><th>Rated players</th></tr>\
             {rows}</table></div>"
        )
    };
    let leagues: String = view
        .schedule
        .current()
        .leagues
        .iter()
        .map(|l| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{} to {}</td><td>{}</td></tr>",
                l.id,
                esc(&l.name),
                esc(&l.match_type),
                utc(l.start_date),
                utc(l.end_date),
                if l.myclub {
                    "myClub squads"
                } else {
                    "Game clubs"
                },
            )
        })
        .collect();
    let leagues = if leagues.is_empty() {
        String::new()
    } else {
        format!(
            "<div class=\"card\"><h2>eFootball League</h2><table><tr><th>Id</th><th>Name</th>\
             <th>Match type</th><th>Runs</th><th>Squads</th></tr>{leagues}</table></div>"
        )
    };
    format!("{events}{leagues}")
}
