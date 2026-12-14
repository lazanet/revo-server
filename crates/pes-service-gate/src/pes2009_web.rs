//! PES 2009's web service, `pes2009web.winning-eleven.net`.
//!
//! The gate's web list (`0x2202`) names eleven URLs on this host: rankings, a
//! PC spec page, a download list, a video page, two EULA texts, and
//! `konamiid/auth.php`, the one POST, where the client sends the Game ID and
//! password a player types. A recorded session answers every GET with one
//! fixed short text and every POST with `1\n<word>\n1\n` (observed), and
//! clients work against that. This serves the same two shapes.
//!
//! The client fetches `auth.php` over HTTPS. This service is plain HTTP, so a
//! client reaches it through `tools/dnshook` with `tls = "strip"`, the way PES
//! 2013's asset service is reached.

use pes_identity::{LoginGate, Resolution};
use pes_world::ids::wire_pid;

use crate::http::{HttpRequest, HttpResponse};

/// The path suffix of the one POST the web list names. Observed.
pub const AUTH_PATH_SUFFIX: &str = "/konamiid/auth.php";

/// What every GET is answered with. **Chosen**: the replay answers every GET,
/// EULA texts included, with a short text naming itself, and a client
/// proceeds on that.
pub const DEFAULT_TEXT: &str = "An open-source PES server.\n";

/// The form field carrying the GAME ID. READ: the literal `game_id=` at
/// `pes2009.exe` 0xfd91cc.
pub const GAME_ID_FIELD: &str = "game_id";

/// The form field carrying the hex MD5 of the password. READ: the literal
/// `&game_id_password=` at `pes2009.exe` 0xfd91b8.
pub const PASSWORD_FIELD: &str = "game_id_password";

/// The second line of a successful `auth.php` reply when the request did not
/// carry a Game ID this service could read. **Chosen**; the replay sends a
/// fixed seven-letter word here and nothing reads it back.
pub const ANONYMOUS_NAME: &str = "player";

/// The overall and division rankings' path suffix (web list entry 0,
/// observed in the replay and OBSERVED posted to by a retail client).
pub const RANKING_PATH_SUFFIX: &str = "/ranking/pesgetrank.html";
/// The past weeks' ranking's (web list entry 1).
pub const WEEKLY_PATH_SUFFIX: &str = "/ranking/pesRankingWeek.html";

/// `type` on `pesgetrank.html` for the weekly board (OBSERVED 2026-10-07;
/// the overall and division boards send 6).
pub const WEEKLY_TYPE: i64 = 14;

/// The title whose players the rankings list (`Event::ProfileTitled`).
pub const TITLE: &str = "pes2009";

/// The most rows one ranking page carries: the client keeps at most 100
/// (READ: `pes2009.exe` 0xcfa410 stops at 100 parsed rows).
pub const MAX_RANKING_ROWS: usize = 100;

/// PES 2008's ranking board's path suffix: the path of
/// `pes_era_fixedbinary::pes2008::RANKING_URL`, which this project's gate
/// names (CHOSEN). PES 2008's web host is served by this same service, on
/// a port of its own, since no path of one title's collides with the
/// other's.
pub const PES2008_RANKING_PATH_SUFFIX: &str = "/pes7pc_e/ranking/getrank.html";

/// The title whose players PES 2008's board lists.
pub const PES2008_TITLE: &str = "pes2008";

/// PES 2008's board types (OBSERVED; see `Pes2009Web::ranking_pes2008`).
pub const PES2008_OVERALL: i64 = 5;
pub const PES2008_TODAY: i64 = 6;
pub const PES2008_YESTERDAY: i64 = 7;

/// The most rows PES 2008 keeps from one page (READ: 0x8240c0 parses at most
/// 20, into a table of 20 entries of 0x58 bytes).
pub const PES2008_MAX_ROWS: usize = 20;

/// The whole of PES 2009's web service.
#[derive(Clone, Default)]
pub struct Pes2009Web {
    /// Checks the Game ID and password where the request's fields can be read.
    /// `None` accepts every login, which is what the replay does.
    pub login: Option<LoginGate>,
    /// Served for every GET. Empty means [`DEFAULT_TEXT`].
    pub text: String,
    /// What the rankings list. `None` answers every board with no rows.
    pub standings: Option<std::sync::Arc<dyn crate::rankings::Standings>>,
    /// The clock, Unix seconds; `None` is the system clock. For tests.
    pub now: Option<i64>,
}

impl std::fmt::Debug for Pes2009Web {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pes2009Web")
            .field("login", &self.login.is_some())
            .field("standings", &self.standings.is_some())
            .finish_non_exhaustive()
    }
}

impl Pes2009Web {
    /// Answer one request, or `None` for a method this service has nothing
    /// for.
    pub fn route(&self, request: &HttpRequest) -> Option<HttpResponse> {
        match request.method.as_str() {
            "GET" => {
                tracing::info!(path = %request.path, "pes2009 web GET");
                let text = if self.text.is_empty() {
                    DEFAULT_TEXT
                } else {
                    self.text.as_str()
                };
                Some(HttpResponse::text(200, text))
            }
            "POST" if request.path.ends_with(AUTH_PATH_SUFFIX) => Some(self.auth(request)),
            "POST" if request.path.ends_with(RANKING_PATH_SUFFIX) => {
                Some(self.ranking(request, false))
            }
            "POST" if request.path.ends_with(WEEKLY_PATH_SUFFIX) => {
                Some(self.ranking(request, true))
            }
            "POST" if request.path.ends_with(PES2008_RANKING_PATH_SUFFIX) => {
                Some(self.ranking_pes2008(request))
            }
            _ => None,
        }
    }

    /// `auth.php`.
    ///
    /// The reply is three lines: a success flag, a name, and a second `1`
    /// (observed in the replay; the reading of the lines is **inferred**).
    ///
    /// The request is a form with `game_id` (the GAME ID as typed) and
    /// `game_id_password`, the lower-case hex MD5 of the password (READ:
    /// `pes2009.exe` 0xea48e0 builds `game_id=...&game_id_password=...` and
    /// hashes the password with MD5 first; OBSERVED on a retail client,
    /// 2026-10-07: a seven-letter ID and a 32-character password field).
    /// The GAME ID is this project's account username and the password its
    /// game password, as for PES 2013; [`LoginGate::check_konami_id_md5`]
    /// checks the pair. A refusal is answered `0` in place of each `1`
    /// (**chosen**: nothing shows what the client does with a refusal). A
    /// request without both fields is logged by field name only (never a
    /// value) and succeeds, the replay's behaviour; the game server's own
    /// `0x3003` check still applies to the connection that follows.
    fn auth(&self, request: &HttpRequest) -> HttpResponse {
        let fields = crate::assets::form_fields(&request.body);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
                .filter(|v| !v.is_empty())
        };
        tracing::info!(
            fields = %crate::assets::describe_fields(&request.body),
            path = %request.path,
            "pes2009 auth.php",
        );
        let (Some(game_id), Some(digest)) = (get(GAME_ID_FIELD), get(PASSWORD_FIELD)) else {
            // Registered mode has no anonymous player to admit.
            if self
                .login
                .as_ref()
                .is_some_and(|gate| gate.mode() == pes_identity::AuthMode::Registered)
            {
                return Self::reply(false, "");
            }
            return Self::reply(true, ANONYMOUS_NAME);
        };
        let name = match &self.login {
            None => game_id.to_string(),
            Some(gate) => match gate.check_konami_id_md5(game_id, digest) {
                Resolution::Ok(account) => {
                    let name = account.display_name.as_str().to_string();
                    if let Some(peer) = request.peer {
                        gate.note_web_login_as(peer, game_id, account);
                    }
                    name
                }
                Resolution::Refused(_) | Resolution::Unknown => return Self::reply(false, ""),
            },
        };
        Self::reply(true, &name)
    }

    /// A ranking board.
    ///
    /// The request is a form, `type`, `division`, `from`, `records`, `pid`
    /// and `flag` on `pesgetrank.html` and `type`, `division`, `weekid` and
    /// `pid` on `pesRankingWeek.html` (READ: the formats at `pes2009.exe`
    /// 0xfd9c38 and 0xfd9c60). OBSERVED from a retail client (2026-10-07):
    /// the overall board posts `type=6&division=6`, the weekly board
    /// `type=14&division=6`, and a division board `type=6` with the
    /// division, `0` for Division 3C; the past weeks go to
    /// `pesRankingWeek.html`.
    ///
    /// The reply is text, one item per line, which the client splits on
    /// newlines with empty lines skipped (READ: 0xcfa410 for `pesgetrank`,
    /// 0xcfa040 for the past weeks; the delimiter is the string at 0xfd9b8c):
    ///
    /// - `pesgetrank`: a first line it skips, `<rows>/<total>` (zero rows
    ///   shows "No ranking data exists."), the update time as `Y-M-D h:m:s`,
    ///   seven lines it skips, the asking player's own row, then the rows;
    /// - past weeks: the week's first and last moment as `Y-M-D h:m:s`, the
    ///   own row, `<rows>/<total>`, then the rows.
    ///
    /// A row is `rank,pid,name,rating,games,wins,draws,losses,best streak,
    /// division,rating,0` (READ: 0xcf9ed0 scans twelve comma-separated
    /// fields, the third a name, computes a win rate from the fifth and
    /// sixth, keeps the eleventh at entry offset 0x3c and drops the twelfth).
    /// OBSERVED 2026-10-07: the client shows the eleventh under Rating, the
    /// sixth to eighth under W, D and L, the fifth under Games and the ninth
    /// under StrkRec; the fourth (kept at 0x38) is on neither page, so what
    /// it means is not known and it carries the rating as well (**chosen**).
    /// A run with the rating in the fourth alone showed Rating 0 for both
    /// players. The division is PES6's division value, 0 for 3C to 4 for
    /// Division 1, as the player records carry it (OBSERVED: 0 shows "D3C").
    /// Lines the client skips are sent as `-`, so none is empty (**chosen**).
    ///
    /// A division board lists that division's players; any other division
    /// value is the whole board. The weekly board counts matches since
    /// Monday 00:00 UTC (`crate::rankings::week_start`, **chosen**); a past
    /// week is answered with no rows (**chosen**: no per-week history is
    /// kept).
    fn ranking(&self, request: &HttpRequest, past_week: bool) -> HttpResponse {
        let fields = crate::assets::form_fields(&request.body);
        let get = |name: &str| -> i64 {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .and_then(|(_, v)| v.trim().parse().ok())
                .unwrap_or(0)
        };
        tracing::info!(body = ?request.body, path = %request.path, "pes2009 ranking");
        let now = self.now.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        });
        let pid = get("pid");
        let division = get("division");
        let start = crate::rankings::week_start(now);
        let mut entries = match &self.standings {
            None => Vec::new(),
            Some(_) if past_week => Vec::new(),
            Some(s) if get("type") == WEEKLY_TYPE => {
                let titled: std::collections::HashSet<i32> =
                    s.of_title(TITLE).iter().map(|e| e.profile.get()).collect();
                let mut rows: Vec<_> = s
                    .since(start)
                    .into_iter()
                    .filter(|e| titled.contains(&e.profile.get()))
                    .collect();
                for (i, e) in rows.iter_mut().enumerate() {
                    e.rank = i as u32 + 1;
                }
                rows
            }
            Some(s) => s.of_title(TITLE),
        };
        if (0..=4).contains(&division) {
            entries.retain(|e| i64::from(e.stats.fixed_division()) == division);
            for (i, e) in entries.iter_mut().enumerate() {
                e.rank = i as u32 + 1;
            }
        }
        let total = entries.len();
        let from = (get("from").max(0) as usize).min(total);
        let records = match get("records") {
            n if n > 0 => (n as usize).min(MAX_RANKING_ROWS),
            _ => MAX_RANKING_ROWS,
        };
        let page: Vec<_> = entries.iter().skip(from).take(records).collect();
        let own = entries
            .iter()
            .find(|e| wire_pid(e.profile.get()) == pid)
            .map(ranking_row);
        let own = own.unwrap_or_else(|| "-".to_string());
        let mut lines: Vec<String> = Vec::new();
        if past_week {
            lines.push(timestamp(start - 7 * 86_400));
            lines.push(timestamp(start - 1));
            lines.push(own);
            lines.push(format!("{}/{}", page.len(), total));
        } else {
            lines.push("1".to_string());
            lines.push(format!("{}/{}", page.len(), total));
            lines.push(timestamp(now));
            lines.extend(std::iter::repeat_n("-".to_string(), 7));
            lines.push(own);
        }
        lines.extend(page.into_iter().map(ranking_row));
        let mut body = lines.join("\n");
        body.push('\n');
        HttpResponse::html(200, body)
    }

    /// PES 2008's ranking board.
    ///
    /// The request is a form, `type`, `from`, `records`, `pid` and `flag`
    /// (READ: the format at `pes2008.exe` 0xcf9a5c, used by both of its
    /// ranking requests). OBSERVED from a retail client (2026-10-08): the
    /// boards post `type` 5 (Overall), 6 (Today's), 7 (Yesterday's) and 4
    /// down to 0 (Division 1, 2, 3A, 3B, 3C), so a division board's type is
    /// PES6's division value; the first page posts `from=1`, so `from` counts
    /// from 1, and `records=20`.
    ///
    /// Today's board counts matches since 00:00 UTC (CHOSEN). Yesterday's is
    /// answered with no rows (CHOSEN: no per-day history is kept).
    ///
    /// The reply is text, split on newlines with empty lines skipped (READ:
    /// 0x8240c0, `strtok` on `\n`): a first line it skips, `<rows>/<total>`
    /// (zero rows shows "No existing ranking data."), the update time as
    /// `Y-M-D h:m:s`, six lines it skips, the asking player's own row, then
    /// at most [`PES2008_MAX_ROWS`] rows.
    ///
    /// A row is ten comma-separated fields, `%d,%d,%[^,],%d,%d,%d,%d,%d,%d,%d`
    /// (READ): the first kept at entry offset 0x38, the second at 0x30 and
    /// compared with the player's own id, the name, the fourth and fifth
    /// (0x3c, 0x40) as the divisor and dividend of a percentage, so games and
    /// wins, the sixth to ninth at 0x44, 0x48, 0x4c and 0x34, and the tenth
    /// kept as 4 minus its value. This sends rank, profile id, name, games,
    /// wins, draws, losses, best streak, rating and PES6's division value
    /// (0 for 3C to 4 for Division 1); which column shows the sixth to ninth
    /// is INFERRED from PES 2009's row, which carries the same statistics.
    fn ranking_pes2008(&self, request: &HttpRequest) -> HttpResponse {
        let fields = crate::assets::form_fields(&request.body);
        let get = |name: &str| -> i64 {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .and_then(|(_, v)| v.trim().parse().ok())
                .unwrap_or(0)
        };
        tracing::info!(body = ?request.body, path = %request.path, "pes2008 ranking");
        let now = self.now.unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0)
        });
        let kind = get("type");
        let today = now.div_euclid(86_400) * 86_400;
        let mut entries = match &self.standings {
            None => Vec::new(),
            Some(_) if kind == PES2008_YESTERDAY => Vec::new(),
            Some(s) if kind == PES2008_TODAY => {
                let titled: std::collections::HashSet<i32> = s
                    .of_title(PES2008_TITLE)
                    .iter()
                    .map(|e| e.profile.get())
                    .collect();
                s.since(today)
                    .into_iter()
                    .filter(|e| titled.contains(&e.profile.get()))
                    .collect()
            }
            Some(s) => s.of_title(PES2008_TITLE),
        };
        if (0..=4).contains(&kind) {
            entries.retain(|e| i64::from(e.stats.fixed_division()) == kind);
        }
        if kind != PES2008_OVERALL {
            for (i, e) in entries.iter_mut().enumerate() {
                e.rank = i as u32 + 1;
            }
        }
        let total = entries.len();
        let from = ((get("from") - 1).max(0) as usize).min(total);
        let records = match get("records") {
            n if n > 0 => (n as usize).min(PES2008_MAX_ROWS),
            _ => PES2008_MAX_ROWS,
        };
        let page: Vec<_> = entries.iter().skip(from).take(records).collect();
        let pid = get("pid");
        let own = entries
            .iter()
            .find(|e| wire_pid(e.profile.get()) == pid)
            .map(pes2008_row);
        let mut lines = vec![
            "1".to_string(),
            format!("{}/{}", page.len(), total),
            timestamp(now),
        ];
        lines.extend(std::iter::repeat_n("-".to_string(), 6));
        lines.push(own.unwrap_or_else(|| "-".to_string()));
        lines.extend(page.into_iter().map(pes2008_row));
        let mut body = lines.join("\n");
        body.push('\n');
        HttpResponse::html(200, body)
    }

    fn reply(ok: bool, name: &str) -> HttpResponse {
        let flag = if ok { '1' } else { '0' };
        // Lines are newline-separated and the name cannot contain one.
        let name: String = name.chars().filter(|c| *c != '\n' && *c != '\r').collect();
        HttpResponse::html(200, format!("{flag}\n{name}\n{flag}\n"))
    }
}

/// One ranking row; see `Pes2009Web::ranking`. Commas cannot appear in the
/// name, which the client scans up to the next comma.
fn ranking_row(e: &pes_world::records::RankEntry) -> String {
    let s = &e.stats;
    let name: String = e
        .name
        .chars()
        .filter(|c| *c != ',' && *c != '\n' && *c != '\r')
        .collect();
    format!(
        "{},{},{},{},{},{},{},{},{},{},{},0",
        e.rank,
        e.profile.get(),
        name,
        s.current_rating(),
        s.played,
        s.won,
        s.drawn,
        s.lost,
        s.best_win_streak,
        s.fixed_division(),
        s.current_rating(),
    )
}

/// One PES 2008 ranking row; see `Pes2009Web::ranking_pes2008`.
fn pes2008_row(e: &pes_world::records::RankEntry) -> String {
    let s = &e.stats;
    let name: String = e
        .name
        .chars()
        .filter(|c| *c != ',' && *c != '\n' && *c != '\r')
        .collect();
    format!(
        "{},{},{},{},{},{},{},{},{},{}",
        e.rank,
        e.profile.get(),
        name,
        s.played,
        s.won,
        s.drawn,
        s.lost,
        s.best_win_streak,
        s.current_rating(),
        s.fixed_division(),
    )
}

/// `Y-M-D h:m:s` in UTC.
fn timestamp(unix: i64) -> String {
    let days = unix.div_euclid(86_400);
    let secs = unix.rem_euclid(86_400);
    // Days to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(method: &str, path: &str, body: &str) -> HttpRequest {
        let raw = format!(
            "{method} {path} HTTP/1.1\r\nHost: pes2009web.winning-eleven.net\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        HttpRequest::parse(raw.as_bytes()).expect("a valid request")
    }

    #[test]
    fn auth_answers_three_lines() {
        let web = Pes2009Web::default();
        let r = web
            .route(&request(
                "POST",
                "/pes09pc/web/konamiid/auth.php",
                "game_id=alice&game_id_password=0123456789abcdef0123456789abcdef",
            ))
            .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"1\nalice\n1\n");
    }

    #[test]
    fn an_unreadable_login_still_succeeds() {
        let web = Pes2009Web::default();
        let r = web
            .route(&request("POST", "/pes09pc/web/konamiid/auth.php", "opaque"))
            .unwrap();
        assert_eq!(r.body, format!("1\n{ANONYMOUS_NAME}\n1\n").as_bytes());
    }

    /// A gate over a store holding no account at all.
    fn empty_gate(mode: pes_identity::AuthMode) -> LoginGate {
        let store = pes_storage_sqlite::SqliteIdentity::in_memory().expect("store");
        LoginGate::new(std::sync::Arc::new(std::sync::Mutex::new(store)), mode)
    }

    #[test]
    fn a_passed_login_is_recorded_against_the_source_and_a_wrong_password_is_not() {
        let mut store = pes_storage_sqlite::SqliteIdentity::in_memory().expect("store");
        let alice = store.register("alice", "site password").expect("register");
        let password = store.ensure_game_password(alice).expect("password");
        let gate = LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(store)),
            pes_identity::AuthMode::Registered,
        );
        let web = Pes2009Web {
            login: Some(gate.clone()),
            ..Default::default()
        };
        let ip: std::net::IpAddr = "203.0.113.7".parse().unwrap();
        let post = |pw: &str| {
            let mut r = request(
                "POST",
                "/pes09pc/web/konamiid/auth.php",
                &format!(
                    "game_id=alice&game_id_password={}",
                    pes_identity::md5_hex(pw)
                ),
            );
            r.peer = Some(ip);
            web.route(&r).unwrap()
        };
        assert_eq!(post("wrong").body, b"0\n\n0\n");
        assert!(gate.web_logins(ip).is_empty());
        assert_eq!(post(&password).body, b"1\nalice\n1\n");
        assert_eq!(gate.web_logins(ip).len(), 1);
    }

    #[test]
    fn registered_mode_refuses_an_unlinked_login_and_an_unreadable_one() {
        let web = Pes2009Web {
            login: Some(empty_gate(pes_identity::AuthMode::Registered)),
            ..Default::default()
        };
        for body in [
            "game_id=ghost&game_id_password=0123456789abcdef0123456789abcdef",
            "opaque",
        ] {
            let r = web
                .route(&request("POST", "/pes09pc/web/konamiid/auth.php", body))
                .unwrap();
            assert_eq!(r.body, b"0\n\n0\n", "{body}");
        }
    }

    #[test]
    fn open_mode_with_a_gate_still_lets_an_unreadable_login_through() {
        let web = Pes2009Web {
            login: Some(empty_gate(pes_identity::AuthMode::Open)),
            ..Default::default()
        };
        let r = web
            .route(&request("POST", "/pes09pc/web/konamiid/auth.php", "opaque"))
            .unwrap();
        assert_eq!(r.body, format!("1\n{ANONYMOUS_NAME}\n1\n").as_bytes());
    }

    #[test]
    fn every_get_is_answered() {
        let web = Pes2009Web::default();
        let r = web
            .route(&request(
                "GET",
                "/pes09pc/web/agreement/pc/eula_pes_en.txt",
                "",
            ))
            .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, DEFAULT_TEXT.as_bytes());
    }

    #[test]
    fn another_post_is_not_this_services() {
        let web = Pes2009Web::default();
        assert!(web
            .route(&request("POST", "/ntl/api/GateInfo.php", ""))
            .is_none());
    }

    struct Board(Vec<pes_world::records::RankEntry>);

    impl crate::rankings::Standings for Board {
        fn players(&self, _division: Option<&str>) -> Vec<pes_world::records::RankEntry> {
            self.0.clone()
        }
        fn clans(&self) -> Vec<(u32, crate::rankings::ClanStanding)> {
            Vec::new()
        }
        fn of_title(&self, title: &str) -> Vec<pes_world::records::RankEntry> {
            assert_eq!(title, TITLE);
            self.0.clone()
        }
        fn since(&self, _since: i64) -> Vec<pes_world::records::RankEntry> {
            self.0.iter().take(1).cloned().collect()
        }
    }

    fn entry(rank: u32, id: i32, name: &str, won: u32, lost: u32) -> pes_world::records::RankEntry {
        let stats = pes_world::records::PlayerStats {
            played: won + lost,
            won,
            lost,
            rating: 500 + 16 * won - 16 * lost,
            best_win_streak: won,
            ..Default::default()
        };
        pes_world::records::RankEntry {
            rank,
            profile: pes_world::ids::ProfileId(id),
            name: name.into(),
            stats,
        }
    }

    fn ranking_web() -> Pes2009Web {
        Pes2009Web {
            standings: Some(std::sync::Arc::new(Board(vec![
                entry(1, 9, "Zoran", 1, 0),
                entry(2, 10, "Milan", 0, 1),
            ]))),
            now: Some(1_791_348_665),
            ..Default::default()
        }
    }

    #[test]
    fn pes2008s_board_has_its_own_row_on_the_tenth_line() {
        struct Titled(Vec<pes_world::records::RankEntry>);
        impl crate::rankings::Standings for Titled {
            fn players(&self, _division: Option<&str>) -> Vec<pes_world::records::RankEntry> {
                Vec::new()
            }
            fn clans(&self) -> Vec<(u32, crate::rankings::ClanStanding)> {
                Vec::new()
            }
            fn of_title(&self, title: &str) -> Vec<pes_world::records::RankEntry> {
                assert_eq!(title, PES2008_TITLE);
                self.0.clone()
            }
        }
        let web = Pes2009Web {
            standings: Some(std::sync::Arc::new(Titled(vec![
                entry(1, 9, "Zoran", 1, 0),
                entry(2, 10, "Milan", 0, 1),
            ]))),
            now: Some(1_791_348_665),
            ..Default::default()
        };
        let r = web
            .route(&request(
                "POST",
                "/pes7pc_e/ranking/getrank.html",
                "type=5&from=1&records=20&pid=10&flag=1",
            ))
            .unwrap();
        let body = String::from_utf8(r.body).unwrap();
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!((lines[1], lines[2]), ("2/2", "2026-10-07 04:51:05"));
        let division = |e: &pes_world::records::RankEntry| {
            pes_world::model::division_of(e.stats.fixed_points())
        };
        let milan = entry(2, 10, "Milan", 0, 1);
        assert_eq!(
            lines[9],
            format!("2,10,Milan,1,0,0,1,0,484,{}", division(&milan)),
            "the asking player's own row"
        );
        assert!(lines[10].starts_with("1,9,Zoran,1,1,0,0,1,516,"));
        assert_eq!(lines.len(), 12);
        assert_eq!(lines[10].split(',').count(), 10);
        let r = web
            .route(&request(
                "POST",
                "/pes7pc_e/ranking/getrank.html",
                &format!("type={}&from=1&records=20&pid=10&flag=1", division(&milan)),
            ))
            .unwrap();
        let body = String::from_utf8(r.body).unwrap();
        assert!(
            body.lines().any(|l| l.starts_with("1,10,Milan,")),
            "a division board ranks from 1: {body}"
        );
        let r = web
            .route(&request(
                "POST",
                "/pes7pc_e/ranking/getrank.html",
                "type=7&from=1&records=20&pid=10&flag=1",
            ))
            .unwrap();
        assert_eq!(
            String::from_utf8(r.body).unwrap().lines().nth(1),
            Some("0/0"),
            "no per-day history"
        );
    }

    #[test]
    fn the_overall_board_is_the_lines_the_client_reads() {
        let web = ranking_web();
        let r = web
            .route(&request(
                "POST",
                "/pes09pc/web/ranking/pesgetrank.html",
                "type=6&division=6&from=0&records=100&pid=10&flag=0",
            ))
            .unwrap();
        let body = String::from_utf8(r.body).unwrap();
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines[1], "2/2");
        assert_eq!(lines[2], "2026-10-07 04:51:05");
        let division = |e: &pes_world::records::RankEntry| {
            pes_world::model::division_of(e.stats.fixed_points())
        };
        let (zoran, milan) = (entry(1, 9, "Zoran", 1, 0), entry(2, 10, "Milan", 0, 1));
        assert_eq!(
            lines[10],
            format!("2,10,Milan,484,1,0,0,1,0,{},484,0", division(&milan)),
            "the asking player's own row"
        );
        assert_eq!(
            lines[11],
            format!("1,9,Zoran,516,1,1,0,0,1,{},516,0", division(&zoran))
        );
        assert_eq!(lines.len(), 13);
    }

    #[test]
    fn a_division_board_lists_that_division_and_the_weekly_board_this_week() {
        let web = ranking_web();
        let r = web
            .route(&request(
                "POST",
                "/pes09pc/web/ranking/pesgetrank.html",
                "type=6&division=4&from=0&records=100&pid=9&flag=0",
            ))
            .unwrap();
        let body = String::from_utf8(r.body).unwrap();
        assert_eq!(body.lines().nth(1), Some("0/0"), "nobody is in Division 1");
        let milan = pes_world::model::division_of(entry(2, 10, "Milan", 0, 1).stats.fixed_points());
        let r = web
            .route(&request(
                "POST",
                "/pes09pc/web/ranking/pesgetrank.html",
                &format!("type=6&division={milan}&from=0&records=100&pid=9&flag=0"),
            ))
            .unwrap();
        let body = String::from_utf8(r.body).unwrap();
        assert!(
            body.lines().any(|l| l.starts_with("1,10,Milan,")),
            "ranked from 1 within the division: {body}"
        );
        let r = web
            .route(&request(
                "POST",
                "/pes09pc/web/ranking/pesgetrank.html",
                "type=14&division=6&from=0&records=100&pid=9&flag=0",
            ))
            .unwrap();
        let body = String::from_utf8(r.body).unwrap();
        assert_eq!(body.lines().nth(1), Some("1/1"));
        let r = web
            .route(&request(
                "POST",
                "/pes09pc/web/ranking/pesRankingWeek.html",
                "type=14&division=6&weekid=1&pid=9",
            ))
            .unwrap();
        let body = String::from_utf8(r.body).unwrap();
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(
            (lines[0], lines[1], lines[3]),
            ("2026-09-28 00:00:00", "2026-10-04 23:59:59", "0/0")
        );
    }
}
