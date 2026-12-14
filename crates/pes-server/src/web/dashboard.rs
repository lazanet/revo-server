//! The signed-in player's dashboard and settings: rank, rating and recent
//! results per player; profile card, email, password and the browsers signed
//! in. Child module of `web`, so it reaches the panel's private state the way
//! the rest of `WebApp` does.

use std::collections::HashMap;

use pes_service_gate::http::HttpResponse;
use pes_storage_sqlite::AccountProfile;
use pes_world::model::{MatchPhase, Side};

use super::{csrf_field, esc, page, ui, Session, WebApp};

/// Countries the settings page offers, by ISO 3166 alpha-2 code. A site-side
/// label for now: no game reads this code, because each title keeps its own
/// numeric country table. **Chosen** list.
pub(super) const COUNTRIES: &[(&str, &str)] = &[
    ("AL", "Albania"),
    ("DZ", "Algeria"),
    ("AO", "Angola"),
    ("AR", "Argentina"),
    ("AM", "Armenia"),
    ("AU", "Australia"),
    ("AT", "Austria"),
    ("AZ", "Azerbaijan"),
    ("BH", "Bahrain"),
    ("BD", "Bangladesh"),
    ("BY", "Belarus"),
    ("BE", "Belgium"),
    ("BO", "Bolivia"),
    ("BA", "Bosnia and Herzegovina"),
    ("BR", "Brazil"),
    ("BG", "Bulgaria"),
    ("KH", "Cambodia"),
    ("CM", "Cameroon"),
    ("CA", "Canada"),
    ("CL", "Chile"),
    ("CN", "China"),
    ("CO", "Colombia"),
    ("CR", "Costa Rica"),
    ("HR", "Croatia"),
    ("CU", "Cuba"),
    ("CY", "Cyprus"),
    ("CZ", "Czechia"),
    ("DK", "Denmark"),
    ("DO", "Dominican Republic"),
    ("EC", "Ecuador"),
    ("EG", "Egypt"),
    ("SV", "El Salvador"),
    ("EE", "Estonia"),
    ("ET", "Ethiopia"),
    ("FI", "Finland"),
    ("FR", "France"),
    ("GE", "Georgia"),
    ("DE", "Germany"),
    ("GH", "Ghana"),
    ("GR", "Greece"),
    ("GT", "Guatemala"),
    ("HT", "Haiti"),
    ("HN", "Honduras"),
    ("HK", "Hong Kong"),
    ("HU", "Hungary"),
    ("IS", "Iceland"),
    ("IN", "India"),
    ("ID", "Indonesia"),
    ("IR", "Iran"),
    ("IQ", "Iraq"),
    ("IE", "Ireland"),
    ("IL", "Israel"),
    ("IT", "Italy"),
    ("CI", "Ivory Coast"),
    ("JM", "Jamaica"),
    ("JP", "Japan"),
    ("JO", "Jordan"),
    ("KZ", "Kazakhstan"),
    ("KE", "Kenya"),
    ("KW", "Kuwait"),
    ("LV", "Latvia"),
    ("LB", "Lebanon"),
    ("LY", "Libya"),
    ("LT", "Lithuania"),
    ("LU", "Luxembourg"),
    ("MY", "Malaysia"),
    ("MT", "Malta"),
    ("MX", "Mexico"),
    ("MD", "Moldova"),
    ("MN", "Mongolia"),
    ("ME", "Montenegro"),
    ("MA", "Morocco"),
    ("MM", "Myanmar"),
    ("NP", "Nepal"),
    ("NL", "Netherlands"),
    ("NZ", "New Zealand"),
    ("NI", "Nicaragua"),
    ("NG", "Nigeria"),
    ("MK", "North Macedonia"),
    ("NO", "Norway"),
    ("OM", "Oman"),
    ("PK", "Pakistan"),
    ("PS", "Palestine"),
    ("PA", "Panama"),
    ("PY", "Paraguay"),
    ("PE", "Peru"),
    ("PH", "Philippines"),
    ("PL", "Poland"),
    ("PT", "Portugal"),
    ("PR", "Puerto Rico"),
    ("QA", "Qatar"),
    ("RO", "Romania"),
    ("RU", "Russia"),
    ("SA", "Saudi Arabia"),
    ("SN", "Senegal"),
    ("RS", "Serbia"),
    ("SG", "Singapore"),
    ("SK", "Slovakia"),
    ("SI", "Slovenia"),
    ("ZA", "South Africa"),
    ("KR", "South Korea"),
    ("ES", "Spain"),
    ("LK", "Sri Lanka"),
    ("SD", "Sudan"),
    ("SE", "Sweden"),
    ("CH", "Switzerland"),
    ("SY", "Syria"),
    ("TW", "Taiwan"),
    ("TZ", "Tanzania"),
    ("TH", "Thailand"),
    ("TT", "Trinidad and Tobago"),
    ("TN", "Tunisia"),
    ("TR", "Turkey"),
    ("UG", "Uganda"),
    ("UA", "Ukraine"),
    ("AE", "United Arab Emirates"),
    ("GB", "United Kingdom"),
    ("US", "United States"),
    ("UY", "Uruguay"),
    ("UZ", "Uzbekistan"),
    ("VE", "Venezuela"),
    ("VN", "Vietnam"),
];

pub(super) fn country_name(code: &str) -> Option<&'static str> {
    COUNTRIES.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

const MAX_TEAM_LEN: usize = 40;
const MAX_BIO_LEN: usize = 200;

/// How many recent results the dashboard lists. **Chosen.**
const RECENT_RESULTS: usize = 10;

fn country_select(selected: &str) -> String {
    ui::country_picker(COUNTRIES, selected)
}

/// A short, readable id for a session, so a page can name one without ever
/// showing its cookie.
pub(super) fn session_id(token: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(token.as_bytes());
    pes_identity::bearer_hex(&digest[..6])
}

fn ago(secs: u64) -> String {
    match secs {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

impl WebApp {
    pub(super) fn dashboard_page(&self, session: &Session) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let creds = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .credentials_of(account)
            .unwrap_or_default();
        let players = self.players_of(account, &creds);
        let standings = self
            .storage
            .as_ref()
            .map(|s| crate::web_public::standings(&s.lock().expect("no panic holds this lock")))
            .unwrap_or_default();
        let ids: Vec<i32> = players.iter().map(|p| p.profile).collect();

        let country = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .account_profile(account)
            .unwrap_or_default()
            .country;
        let flag = super::flags::flag_img(&country);
        let mut cards = String::new();
        for p in &players {
            let s = &p.stats;
            let standing = standings.iter().find(|r| r.profile == p.profile);
            let title = standing.map_or_else(
                || "-".to_string(),
                |r| crate::web_public::pool_label(r.pool),
            );
            let rank = standing.map_or_else(|| "-".to_string(), |r| r.rank.to_string());
            let points = standing.map_or_else(|| s.fixed_points(), |r| r.points);
            let past = self.past_seasons(p.profile);
            let face = standing.map_or_else(String::new, |r| {
                crate::web_public::avatar_img(r.pool, p.profile)
            });
            let stat = |label: &str, value: String| {
                format!("<div class=\"stat\"><b>{value}</b><span>{label}</span></div>")
            };
            cards += &format!(
                "<div class=\"card\"><div class=\"card-head\"><h2>{face}{flag}{name}</h2>{badge}</div>\
                 <div class=\"stat-row\">{rank}{rating}{points}{record}{goals}{streak}</div>{past}</div>",
                name = esc(&p.name),
                badge = ui::badge(&title, ui::Tone::Neutral),
                rank = stat("Rank", rank),
                rating = stat("Rating", s.current_rating().to_string()),
                points = stat("Points", points.to_string()),
                record = stat("Won-drawn-lost", format!("{}-{}-{}", s.won, s.drawn, s.lost)),
                goals = stat("Goals", format!("{}-{}", s.goals_for, s.goals_against)),
                streak = stat("Win streak", s.win_streak.to_string()),
            );
        }
        let setup = if creds.is_empty() && players.is_empty() {
            format!(
                "<div class=\"card setup-card\"><h2>{}Get set up</h2>\
                 <p>Link your game to this account, download its files and log in from the game. It takes a few minutes.</p>\
                 <div class=\"actions\">{}</div></div>",
                ui::icon("list-check"),
                ui::button_link("Set up your account", "/account", ui::Kind::Primary),
            )
        } else {
            String::new()
        };
        if cards.is_empty() && setup.is_empty() {
            cards = format!(
                "<div class=\"card\"><h2>{}Your players</h2>{}</div>",
                ui::icon("user"),
                ui::empty_state(
                    "Your players appear here after you first log in from a game.",
                    None
                ),
            );
        }

        let body = format!(
            "{setup}{cards}\
             <div class=\"card\"><h2>{i1}Recent results</h2>{recent}</div>\
             <div class=\"card\"><h2>{i2}Live matches</h2>{live}</div>",
            i1 = ui::icon("clock"),
            i2 = ui::icon("futbol"),
            recent = self.recent_results(&players, &ids),
            live = self.live_matches(&players),
        );
        HttpResponse::html(200, page("Dashboard", session, None, &body))
    }

    /// Closed seasons of one profile, newest first, as a small table.
    fn past_seasons(&self, profile: i32) -> String {
        let Some(storage) = &self.storage else {
            return String::new();
        };
        let rows: String = storage
            .lock()
            .expect("no panic holds this lock")
            .season_history()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.profile.get() == profile)
            .map(|r| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}-{}-{}</td></tr>",
                    r.season, r.position, r.points, r.won, r.drawn, r.lost
                )
            })
            .collect();
        if rows.is_empty() {
            return String::new();
        }
        format!(
            "<h3>Past seasons</h3><table><tr><th>Season</th><th>Place</th><th>Points</th><th>Record</th></tr>{rows}</table>"
        )
    }

    fn recent_results(&self, players: &[super::PlayerRow], ids: &[i32]) -> String {
        let Some(storage) = &self.storage else {
            return ui::empty_state("No results yet.", None);
        };
        let mut matches = storage
            .lock()
            .expect("no panic holds this lock")
            .recent_matches(RECENT_RESULTS)
            .unwrap_or_default();
        matches.retain(|m| m.participants().iter().any(|p| ids.contains(&p.get())));
        matches.sort_by_key(|m| std::cmp::Reverse(m.match_id.get()));
        matches.dedup_by_key(|m| m.match_id.get());
        matches.truncate(RECENT_RESULTS);
        if matches.is_empty() {
            return ui::empty_state(
                "No results yet. Play a ranked match and it shows here.",
                None,
            );
        }
        let rows: Vec<Vec<String>> = matches
            .iter()
            .map(|m| {
                let mine = |side: &pes_world::records::MatchSide| ids.contains(&side.profile.get());
                let side = if mine(&m.home) {
                    Side::Home
                } else {
                    Side::Away
                };
                let result = match m.winner {
                    None => "Draw or no contest",
                    Some(w) if w == side => "Won",
                    Some(_) => "Lost",
                };
                let goals = |s: &pes_world::records::MatchSide| {
                    s.goals.iter().map(|g| u32::from(*g)).sum::<u32>()
                };
                let name = |s: &pes_world::records::MatchSide| match s.profile.get() {
                    0 => "COM".to_string(),
                    _ if s.name.is_empty() => players
                        .iter()
                        .find(|p| p.profile == s.profile.get())
                        .map_or_else(
                            || format!("Profile {}", s.profile.get()),
                            |p| p.name.clone(),
                        ),
                    _ => s.name.clone(),
                };
                let tone = match result {
                    "Won" => ui::Tone::Good,
                    "Lost" => ui::Tone::Bad,
                    _ => ui::Tone::Neutral,
                };
                vec![
                    super::utc_time(m.date),
                    format!(
                        "{} {}-{} {}",
                        esc(&name(&m.home)),
                        goals(&m.home),
                        goals(&m.away),
                        esc(&name(&m.away))
                    ),
                    ui::badge(result, tone),
                ]
            })
            .collect();
        ui::table(&["Played", "Match", "Result"], rows)
    }

    /// Matches being played now, from the World's last published snapshot,
    /// the account's own players marked.
    fn live_matches(&self, players: &[super::PlayerRow]) -> String {
        let rooms = self.rooms.lock().expect("no panic holds this lock").clone();
        let mine: Vec<&str> = players.iter().map(|p| p.name.as_str()).collect();
        let rows: Vec<Vec<String>> = rooms
            .iter()
            .filter(|r| r.phase == MatchPhase::Playing)
            .map(|r| {
                let you = r.occupants.iter().any(|o| mine.contains(&o.as_str()));
                vec![
                    esc(&r.occupants.join(" vs ")),
                    format!("{}-{}", r.score.home, r.score.away),
                    esc(&r.lobby_name),
                    if you {
                        ui::badge("You", ui::Tone::Good)
                    } else {
                        String::new()
                    },
                ]
            })
            .collect();
        if rows.is_empty() {
            return ui::empty_state("No match is being played right now.", None);
        }
        ui::table(&["Players", "Score", "Lobby", ""], rows)
    }

    pub(super) fn settings_page(
        &self,
        session: &Session,
        token: &str,
        flash: Option<&str>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let profile = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .account_profile(account)
            .unwrap_or_default();
        let creds = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .credentials_of(account)
            .unwrap_or_default();
        let standings = self
            .storage
            .as_ref()
            .map(|s| crate::web_public::standings(&s.lock().expect("no panic holds this lock")))
            .unwrap_or_default();
        let players: String = self
            .players_of(account, &creds)
            .iter()
            .map(|p| {
                let face = standings
                    .iter()
                    .find(|r| r.profile == p.profile)
                    .map_or_else(String::new, |r| {
                        crate::web_public::avatar_img(r.pool, p.profile)
                    });
                format!("<p>{face}{}</p>", esc(&p.name))
            })
            .collect();
        let players = if players.is_empty() {
            String::new()
        } else {
            format!(
                "<div class=\"card\"><h2>{}In-game players</h2>{players}</div>",
                ui::icon("gamepad")
            )
        };
        let body = format!(
            "<div class=\"card\"><h2>{i_profile}Profile</h2>\
             <form method=\"post\" action=\"/account/settings/profile\">{csrf}\
             <label>Country {select}</label>\
             <label>Favourite team <input type=\"text\" name=\"favourite_team\" maxlength=\"{MAX_TEAM_LEN}\" value=\"{team}\"></label>\
             <label>Bio <textarea name=\"bio\" rows=\"3\" maxlength=\"{MAX_BIO_LEN}\">{bio}</textarea></label>\
             {save}</form></div>\
             {players}{email}\
             <details class=\"card\"><summary>{i_lock}&nbsp;Change password</summary>\
             <form method=\"post\" action=\"/account/password\">{csrf}\
             <label>New password <input type=\"password\" name=\"password\" minlength=\"8\" required></label>\
             {save}</form></details>\
             {sessions}",
            i_profile = ui::icon("address-card"),
            i_lock = ui::icon("lock"),
            save = ui::button("Save", ui::Kind::Primary),
            csrf = csrf_field(session),
            select = country_select(&profile.country),
            team = esc(&profile.favourite_team),
            bio = esc(&profile.bio),
            email = if self.config.email.enabled {
                self.email_card(session, account)
            } else {
                String::new()
            },
            sessions = self.sessions_card(session, account, token),
        );
        HttpResponse::html(200, page("Settings", session, flash, &body))
    }

    fn sessions_card(
        &self,
        session: &Session,
        account: pes_world::ids::UserId,
        current: &str,
    ) -> String {
        let now = std::time::Instant::now();
        let mut mine: Vec<(String, i64, u64, String, bool)> = self
            .sessions
            .lock()
            .expect("no panic holds this lock")
            .iter()
            .filter(|(_, s)| s.account == Some(account))
            .map(|(t, s)| {
                (
                    session_id(t),
                    s.started,
                    now.duration_since(s.seen).as_secs(),
                    s.from.clone(),
                    t == current,
                )
            })
            .collect();
        mine.sort_by_key(|(_, started, ..)| std::cmp::Reverse(*started));
        let rows: Vec<Vec<String>> = mine
            .iter()
            .map(|(id, started, idle, from, is_current)| {
                let action = if *is_current {
                    ui::badge("This browser", ui::Tone::Good)
                } else {
                    format!(
                        "<form method=\"post\" action=\"/account/sessions/end\">{csrf}\
                         <input type=\"hidden\" name=\"sid\" value=\"{id}\">\
                         <button type=\"submit\" class=\"small\">Sign out</button></form>",
                        csrf = csrf_field(session),
                    )
                };
                vec![esc(from), super::utc_time(*started), ago(*idle), action]
            })
            .collect();
        let others = mine.iter().filter(|s| !s.4).count();
        let all = if others > 0 {
            format!(
                "<form method=\"post\" action=\"/account/sessions/end\">{csrf}\
                 <input type=\"hidden\" name=\"sid\" value=\"others\">\
                 <button type=\"submit\">Sign out all other browsers</button></form>",
                csrf = csrf_field(session),
            )
        } else {
            String::new()
        };
        format!(
            "<div class=\"card\"><h2>{}Signed in on</h2>{}{all}</div>",
            ui::icon("lock"),
            ui::table(&["From", "Signed in", "Last active", ""], rows),
        )
    }

    /// `POST /account/settings/profile`.
    pub(super) fn save_profile(
        &self,
        session: &Session,
        token: &str,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let text = |name: &str, max: usize| -> Option<String> {
            let value = fields.get(name).map(|v| v.trim()).unwrap_or("");
            (value.chars().count() <= max && !value.chars().any(char::is_control))
                .then(|| value.to_string())
        };
        let country = fields.get("country").map(|c| c.trim()).unwrap_or("");
        if !country.is_empty() && country_name(country).is_none() {
            return self.settings_page(session, token, Some("choose a country from the list"));
        }
        let (Some(favourite_team), Some(bio)) = (
            text("favourite_team", MAX_TEAM_LEN),
            text("bio", MAX_BIO_LEN),
        ) else {
            return self.settings_page(session, token, Some("a field is too long"));
        };
        let saved = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .set_account_profile(
                account,
                &AccountProfile {
                    country: country.to_string(),
                    favourite_team,
                    bio,
                },
            );
        match saved {
            Ok(()) => self.settings_page(session, token, Some("saved")),
            Err(_) => self.settings_page(session, token, Some("could not save")),
        }
    }

    /// `POST /account/settings/country`: the one-field prompt.
    pub(super) fn save_country(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let country = fields.get("country").map(|c| c.trim()).unwrap_or("");
        if country_name(country).is_none() {
            return HttpResponse::redirect("/account");
        }
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let mut profile = identity.account_profile(account).unwrap_or_default();
        profile.country = country.to_string();
        let _ = identity.set_account_profile(account, &profile);
        HttpResponse::redirect("/account")
    }

    /// `POST /account/sessions/end`: one other browser by its id, or every
    /// other browser. The session making the request is never ended here.
    pub(super) fn end_sessions(
        &self,
        session: &Session,
        token: &str,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let which = fields.get("sid").map(String::as_str).unwrap_or("");
        let ended = {
            let mut sessions = self.sessions.lock().expect("no panic holds this lock");
            let before = sessions.len();
            sessions.retain(|t, s| {
                let target = s.account == Some(account)
                    && t != token
                    && (which == "others" || session_id(t) == which);
                !target
            });
            before - sessions.len()
        };
        let flash = if ended == 0 {
            "nothing to sign out"
        } else {
            "signed out"
        };
        self.settings_page(session, token, Some(flash))
    }
}
