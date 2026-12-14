//! Clubs on the panel: Master League Online (PES 2011 to PES 2014) and myClub
//! (PES 2015 to PES 2021), and the friends and follows lists.
//!
//! The pages read the same records the game handlers keep
//! (`pes_era_keyvalue::player_settings::PlayerSettings`), so nothing here has
//! a copy of its own. A title shows only what its handler stores:
//!
//! | Titles | Records read | Balance |
//! |-|-|-|
//! | PES 2011 to 2013 | `pes2013.ml.club` | Funds |
//! | PES 2014 | `pes2021.pes2014.ml.club`, `.state` | Funds |
//! | PES 2015 to 2020 | `pesNNNN.myclub.cards`, `.record`, `pes2021.myclub.team` | GP |
//! | PES 2021 | `pes2021.myclub.wallet`, `.cards.N`, `.coaches`, `.team` | GP, myClub Coins, eFootball points |
//!
//! An admin change writes the record the handler would have written, into the
//! shared store and as `Event::ProfileDataSaved` so storage keeps it, and is
//! written to the audit log. Player names are shown where a card catalogue is
//! loaded (`[myclub]` game directories); otherwise the id is. A Master League
//! squad of PES 2011 to PES 2014 is named from the player table of the
//! install `[pes2011]`, `[pes2012]`, `[pes2013]` or `[pes2014]` `game_dir` names
//! (`pes_era_keyvalue::ml_names`).

use std::collections::HashMap;
use std::sync::Arc;

use pes_era_keyvalue::pes2013_ml::{self as ml, Club};
use pes_era_keyvalue::pes2017_myclub::{CardSource, Club17, Gen};
use pes_era_keyvalue::pes2021_myclub::{reset_records, TEAM_KEY};
use pes_era_keyvalue::pes2021_myclub_book::{Book, LastResult, SharedEconomy, WALLET_KEY};
use pes_era_keyvalue::pes2021_myclub_catalogue::Outcome;
use pes_era_keyvalue::player_settings::{stored_pid, Fields, PlayerSettings};
use pes_proto::Title;
use pes_service_gate::http::HttpResponse;
use pes_world::command::Event;
use pes_world::ids::{ProfileId, UserId};

use crate::web::{csrf_field, esc, form_fields, page, Session, WebApp};

/// Squad and card rows one card shows before it says how many more there are.
const SQUAD_ROWS: usize = 40;
/// Accounts compared when a Konami ID's hash is checked for a second owner.
/// **Chosen**: well above a deployment's accounts; past it an unseen account
/// is not compared.
const ACCOUNT_SCAN: i64 = 100_000;
/// Rows of recent results, history and trades.
const RECENT_ROWS: usize = 10;
/// Clubs on the admin list.
const LIST_ROWS: usize = 200;
/// The largest balance a form may set. **Chosen**: well inside `i64`, and far
/// above any price the economy charges.
const MAX_BALANCE: i64 = 2_000_000_000;

/// What the club pages say they apply to. Master League Online is PES 2011
/// to PES 2014 and myClub PES 2015 to PES 2021 (`docs/titles.md`, online modes).
const CLUB_GAMES: &str =
    "PES 2011 to PES 2021 (Master League Online in PES 2011 to PES 2014, myClub in PES 2015 to PES 2021)";

/// The titles with a club, in menu order.
const CLUB_TITLES: [Title; 10] = [
    Title::Pes2011,
    Title::Pes2012,
    Title::Pes2013,
    Title::Pes2014,
    Title::Pes2015,
    Title::Pes2016,
    Title::Pes2017,
    Title::Pes2018,
    Title::Pes2019,
    Title::Pes2020,
];

/// Names for cards and managers, from the catalogues the server has loaded.
/// A catalogue that is not loaded yet is not loaded by a page view.
#[derive(Clone, Default)]
pub struct ClubNames {
    cards: Vec<(Title, Arc<CardSource>)>,
    economy: Option<SharedEconomy>,
}

impl ClubNames {
    pub fn new(cards: &HashMap<Title, Arc<CardSource>>, economy: Option<SharedEconomy>) -> Self {
        Self {
            cards: cards.iter().map(|(t, s)| (*t, s.clone())).collect(),
            economy,
        }
    }

    /// The PES 2021 economy, when `[myclub]` builds one.
    pub(crate) fn economy(&self) -> Option<&SharedEconomy> {
        self.economy.as_ref()
    }

    /// Each title's card agent tunings, in menu order. A catalogue need not be
    /// loaded: the handle is the source's own.
    pub(crate) fn card_tunings(
        &self,
    ) -> Vec<(Title, pes_era_keyvalue::pes2017_myclub_tuning::CardTuning)> {
        let mut out: Vec<_> = self
            .cards
            .iter()
            .map(|(t, s)| (*t, s.tuning().clone()))
            .collect();
        out.sort_by_key(|(t, _)| CLUB_TITLES.iter().position(|c| c == t));
        out
    }

    fn source(&self, title: Title) -> Option<&Arc<CardSource>> {
        self.cards
            .iter()
            .find(|(t, _)| *t == title)
            .map(|(_, s)| s)
            .filter(|s| s.is_loaded())
    }

    pub(crate) fn player(&self, title: Title, gid: i64) -> String {
        let found = if title == Title::Pes2021 {
            self.economy
                .as_ref()
                .and_then(|e| e.0.catalogue.players.get(&gid).map(|p| p.name.clone()))
        } else if matches!(
            title,
            Title::Pes2011 | Title::Pes2012 | Title::Pes2013 | Title::Pes2014
        ) {
            // Master League squads: the install's player table, when read.
            pes_era_keyvalue::ml_names::name_of(title, gid).map(str::to_string)
        } else {
            self.source(title)
                .and_then(|s| s.get())
                .and_then(|c| c.players.get(&gid).cloned())
        };
        found.unwrap_or_else(|| format!("Player {gid}"))
    }

    fn manager(&self, title: Title, id: i64) -> String {
        let found = if title == Title::Pes2021 {
            self.economy
                .as_ref()
                .and_then(|e| e.0.catalogue.coaches.get(&id).map(|c| c.name.clone()))
        } else {
            None
        };
        found.unwrap_or_else(|| format!("Manager {id}"))
    }

    fn start_gp(&self, title: Title) -> Option<i64> {
        Some(self.source(title)?.get()?.terms.start_gp)
    }
}

/// What the club pages read.
#[derive(Clone)]
pub struct ClubsView {
    pub settings: PlayerSettings,
    pub names: ClubNames,
}

/// One balance a form may set.
struct Balance {
    field: &'static str,
    label: &'static str,
    value: i64,
}

/// A club, ready to draw.
struct Summary {
    title: Title,
    kind: &'static str,
    name: String,
    balances: Vec<Balance>,
    balance_note: Option<&'static str>,
    managers: Vec<String>,
    squad: Vec<(String, String)>,
    squad_total: usize,
    record: Vec<(&'static str, String)>,
    recent: Vec<String>,
}

fn is_ml(title: Title) -> bool {
    matches!(
        title,
        Title::Pes2011 | Title::Pes2012 | Title::Pes2013 | Title::Pes2014
    )
}

fn has_club(title: Title) -> bool {
    is_ml(title) || title == Title::Pes2021 || Gen::from_title(title).is_some()
}

/// The record that says a title's club exists.
fn club_key(title: Title) -> &'static str {
    match title {
        Title::Pes2014 => ml::PES2014_CLUB_KEY,
        t if is_ml(t) => ml::CLUB_KEY,
        Title::Pes2021 => WALLET_KEY,
        t => Gen::from_title(t).map_or("", Gen::cards_key),
    }
}

/// The profile a record of `pid` is stored under.
fn profile_of(key: &str, pid: i64) -> i32 {
    if stored_pid(key, -1) == i64::from(u32::MAX) {
        pid as u32 as i32
    } else {
        pid as i32
    }
}

fn outcome_word(o: Outcome) -> &'static str {
    match o {
        Outcome::Win => "Win",
        Outcome::Draw => "Draw",
        Outcome::Loss => "Loss",
    }
}

fn result_line(r: &LastResult) -> String {
    let versus = if r.opponent != 0 {
        format!("player {}", r.opponent)
    } else if r.com_level.is_empty() {
        "COM".to_string()
    } else {
        format!("COM {}", r.com_level)
    };
    let pk = if r.pk[0] + r.pk[1] > 0 {
        format!(" ({}-{} on penalties)", r.pk[0], r.pk[1])
    } else {
        String::new()
    };
    format!(
        "{} {}-{}{pk} {} vs {versus}, {}",
        outcome_word(r.outcome),
        r.goals[0],
        r.goals[1],
        if r.home { "at home" } else { "away" },
        crate::web::utc_time(r.at),
    )
}

impl ClubsView {
    /// The club of `profile` in `title`, if it has one.
    fn summary(&self, title: Title, profile: i32) -> Option<Summary> {
        if !has_club(title) {
            return None;
        }
        let key = club_key(title);
        let pid = stored_pid(key, profile);
        if is_ml(title) {
            return self.ml_summary(title, pid);
        }
        if title == Title::Pes2021 {
            return self.wallet_summary(pid);
        }
        self.card_summary(title, pid)
    }

    fn team_name(&self, pid: i64) -> String {
        self.settings
            .field(pid, TEAM_KEY, "team_name")
            .unwrap_or_default()
    }

    fn ml_summary(&self, title: Title, pid: i64) -> Option<Summary> {
        let key = club_key(title);
        let fields = self.settings.get(pid, key).filter(|f| !f.is_empty())?;
        let club = Club::from_fields(&fields);
        let r = &club.record;
        let mut recent: Vec<String> = club
            .history
            .iter()
            .rev()
            .take(RECENT_ROWS)
            .map(|h| format!("{} {}", crate::web::utc_time(h.date), h.kind))
            .collect();
        recent.extend(club.trades.iter().rev().take(RECENT_ROWS).map(|t| {
            format!(
                "{} {} {} for {}",
                crate::web::utc_time(t.date),
                if t.sold { "Sold" } else { "Signed" },
                self.names.player(title, t.gameplayer_id),
                t.price
            )
        }));
        let mut record = vec![
            ("Played", (r.win + r.draw + r.lose).to_string()),
            ("Won-drawn-lost", format!("{}-{}-{}", r.win, r.draw, r.lose)),
            ("Goals", format!("{}-{}", r.goals_for, r.goals_against)),
            ("Points", r.point.to_string()),
            ("Streak", format!("{} (best {})", r.streak, r.best_streak)),
        ];
        if title == Title::Pes2014 {
            if let Some(league) =
                self.settings
                    .field(pid, pes_era_keyvalue::pes2014_ml::STATE_KEY, "league")
            {
                record.push(("League", league));
            }
        }
        Some(Summary {
            title,
            kind: "Master League Online",
            name: club.name.clone(),
            balances: vec![Balance {
                field: "funds",
                label: "Funds",
                value: club.funds,
            }],
            balance_note: None,
            managers: Vec::new(),
            squad_total: club.squad.len(),
            squad: club
                .squad
                .iter()
                .take(SQUAD_ROWS)
                .map(|p| {
                    (
                        self.names.player(title, p.gameplayer_id),
                        format!(
                            "number {}, rating {}, {} games",
                            p.uniform_number, p.rating, p.games
                        ),
                    )
                })
                .collect(),
            record,
            recent,
        })
    }

    fn card_summary(&self, title: Title, pid: i64) -> Option<Summary> {
        let gen = Gen::from_title(title)?;
        self.settings
            .get(pid, gen.cards_key())
            .filter(|f| !f.is_empty())?;
        let club = Club17::load_for(gen, &self.settings, pid);
        let names = &self.names;
        let (value, note) = match club.gp {
            Some(gp) => (gp, None),
            None => (
                names.start_gp(title).unwrap_or(0),
                Some("Starting balance: no GP earned or spent yet"),
            ),
        };
        let name = self.team_name(pid);
        let played = club.com_matches;
        Some(Summary {
            title,
            kind: "myClub",
            name,
            balances: vec![Balance {
                field: "gp",
                label: "GP",
                value,
            }],
            balance_note: note,
            managers: club
                .coach_ids()
                .into_iter()
                .map(|id| names.manager(title, id))
                .collect(),
            squad_total: club.cards.len(),
            squad: club
                .cards
                .iter()
                .take(SQUAD_ROWS)
                .map(|c| {
                    (
                        names.player(title, c.gid),
                        format!(
                            "{} games, {} goals, {} assists",
                            c.games, c.goals, c.assists
                        ),
                    )
                })
                .collect(),
            record: vec![
                ("VS COM played", played.to_string()),
                (
                    "Won-drawn-lost",
                    format!("{}-{}-{}", club.com_wins, club.com_draws, club.com_losses),
                ),
                (
                    "Goals",
                    format!("{}-{}", club.goals_for, club.goals_against),
                ),
                ("Best winning run", club.cont_win_max.to_string()),
            ],
            recent: club
                .results
                .iter()
                .take(RECENT_ROWS)
                .map(result_line)
                .collect(),
        })
    }

    fn wallet_summary(&self, pid: i64) -> Option<Summary> {
        let book = Book::load(&self.settings, pid);
        if !book.exists() {
            return None;
        }
        let w = &book.wallet;
        let names = &self.names;
        let title = Title::Pes2021;
        Some(Summary {
            title,
            kind: "myClub",
            name: self.team_name(pid),
            balances: vec![
                Balance {
                    field: "gp",
                    label: "GP",
                    value: w.gp,
                },
                Balance {
                    field: "coins",
                    label: "myClub Coins",
                    value: w.coins,
                },
                Balance {
                    field: "efp",
                    label: "eFootball points",
                    value: w.efp,
                },
            ],
            balance_note: None,
            managers: book
                .coaches
                .iter()
                .map(|c| format!("{} ({} matches left)", names.manager(title, c.cid), c.term))
                .collect(),
            squad_total: book.cards.len(),
            squad: book
                .cards
                .iter()
                .take(SQUAD_ROWS)
                .map(|c| {
                    (
                        names.player(title, c.gid),
                        format!(
                            "{} games, {} goals, {} assists, {} matches left",
                            c.games, c.goals, c.assists, c.term
                        ),
                    )
                })
                .collect(),
            record: vec![
                ("VS COM played", w.com_matches.to_string()),
                (
                    "Won-drawn-lost",
                    format!("{}-{}-{}", w.com_wins, w.com_draws, w.com_losses),
                ),
                ("Goals", format!("{}-{}", w.com_goals, w.com_conceded)),
                ("Online matches", w.online_matches.to_string()),
                ("Best winning run", w.com_cont_win_max.to_string()),
            ],
            recent: w
                .last_results
                .iter()
                .take(RECENT_ROWS)
                .map(result_line)
                .collect(),
        })
    }
}

/// Label and value pairs as a row of stat tiles.
fn tiles(rows: &[(String, String)]) -> String {
    let t: String = rows
        .iter()
        .map(|(a, b)| {
            format!(
                "<div class=\"stat\"><b>{}</b><span>{}</span></div>",
                esc(b),
                esc(a)
            )
        })
        .collect();
    format!("<div class=\"stat-row\">{t}</div>")
}

/// The club as a player or admin sees it, less the admin forms.
fn club_card(s: &Summary, heading: &str) -> String {
    let balances: Vec<(String, String)> = s
        .balances
        .iter()
        .map(|b| (b.label.to_string(), b.value.to_string()))
        .collect();
    let note = s
        .balance_note
        .map(|n| format!("<p class=\"muted\">{n}</p>"))
        .unwrap_or_default();
    let managers = if s.managers.is_empty() {
        String::new()
    } else {
        format!(
            "<h3>Managers</h3><ul>{}</ul>",
            s.managers
                .iter()
                .map(|m| format!("<li>{}</li>", esc(m)))
                .collect::<String>()
        )
    };
    let more = if s.squad_total > s.squad.len() {
        format!(
            "<p class=\"muted\">And {} more.</p>",
            s.squad_total - s.squad.len()
        )
    } else {
        String::new()
    };
    let squad = if s.squad.is_empty() {
        "<p class=\"muted\">No players.</p>".to_string()
    } else {
        format!(
            "{}{more}",
            crate::web::ui::table(
                &["Player", ""],
                s.squad.iter().map(|(a, b)| vec![esc(a), esc(b)]).collect()
            )
        )
    };
    let record: Vec<(String, String)> = s
        .record
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    let recent = if s.recent.is_empty() {
        String::new()
    } else {
        format!(
            "<h3>Recent</h3><ul>{}</ul>",
            s.recent
                .iter()
                .map(|r| format!("<li>{}</li>", esc(r)))
                .collect::<String>()
        )
    };
    let name = if s.name.is_empty() {
        "Unnamed club".to_string()
    } else {
        s.name.clone()
    };
    format!(
        "<div class=\"card\"><div class=\"card-head\"><h2>{}{}</h2><span>{} {}</span></div>\
         <p class=\"muted\">{}</p>\
         <h3>Balance</h3>{}{note}{managers}<h3>Squad ({})</h3>{squad}\
         <h3>Record</h3>{}{recent}</div>",
        crate::web::ui::icon("shield-halved"),
        esc(&name),
        crate::web::ui::badge(s.kind, crate::web::ui::Tone::Neutral),
        crate::web::ui::badge(
            crate::web::ui::short_title(s.title),
            crate::web::ui::Tone::Neutral
        ),
        esc(heading),
        tiles(&balances),
        s.squad_total,
        tiles(&record),
    )
}

fn title_filter(query: &str) -> Option<Title> {
    form_fields(query)
        .get("title")
        .and_then(|t| Title::from_str(t))
}

fn title_links(base: &str, active: Option<Title>) -> String {
    let mut options = vec![(String::new(), "All games".to_string())];
    options.extend(CLUB_TITLES.iter().chain([&Title::Pes2021]).map(|t| {
        (
            t.as_str().to_string(),
            crate::web::ui::short_title(*t).to_string(),
        )
    }));
    crate::web::ui::filter_select(base, "title", "Game", &options, active.map(|t| t.as_str()))
}

impl WebApp {
    /// The user ids PES 2010 to PES 2013 know `account` by, recomputed from
    /// the username for data older than the recorded links
    /// ([`Self::account_users`]). Those titles key a player by
    /// `bridge::stable_id` of the Konami ID typed at login (READ in
    /// `bridge.rs`, `CMD_LOGIN`), and the Konami ID check finds the account by
    /// its username ignoring case, so the typed text is the username in some
    /// capitalization. The username as stored and in lower case are linked;
    /// another capitalization typed in game is only reached through a link
    /// recorded at that login.
    ///
    /// An id another account's username also hashes to, or that is recorded
    /// for another account, is skipped. The hash is 31 bits, so two usernames
    /// can share it, and linking either would show one player the other's
    /// club and friends.
    fn konami_users(&self, account: UserId) -> Vec<i64> {
        use pes_era_keyvalue::bridge::stable_id_for;
        let identity = self.identity.lock().expect("no panic holds this lock");
        let Some(username) = identity
            .account_row(account)
            .ok()
            .flatten()
            .and_then(|r| r.username)
            .filter(|u| !u.is_empty())
        else {
            return Vec::new();
        };
        let mut mine = vec![
            stable_id_for(&username),
            stable_id_for(&username.to_lowercase()),
        ];
        mine.dedup();
        let others: std::collections::HashSet<u32> = identity
            .list_accounts(None, ACCOUNT_SCAN, 0)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.id != account)
            .filter_map(|r| r.username)
            .flat_map(|u| [stable_id_for(&u), stable_id_for(&u.to_lowercase())])
            .collect();
        mine.into_iter()
            .filter(|id| !others.contains(id))
            .filter(|id| {
                !identity
                    .user_linked_elsewhere(i64::from(*id), account)
                    .unwrap_or(false)
            })
            .map(i64::from)
            .collect()
    }

    /// The users whose lists and clubs belong to `account`: the account's own
    /// id (PES5 to PES 2009 and the panel), the (scheme, user id) pairs each
    /// game login recorded for it (every title, at the login that resolved
    /// the account), and for data older than those links the id PES 2010 to
    /// PES 2013 derive from its Konami ID ([`Self::konami_users`]) and the
    /// `pid` each Steam title derives from a linked Steam id.
    pub(crate) fn account_users(&self, account: UserId) -> Vec<(i64, Option<Title>)> {
        let (creds, links) = {
            let identity = self.identity.lock().expect("no panic holds this lock");
            (
                identity.credentials_of(account).unwrap_or_default(),
                identity.linked_users(account).unwrap_or_default(),
            )
        };
        let mut out = vec![(i64::from(account.get()), None)];
        let push = |out: &mut Vec<(i64, Option<Title>)>, id: i64, title: Option<Title>| {
            if !out.iter().any(|(u, _)| *u == id) {
                out.push((id, title));
            }
        };
        for (scheme, user) in links {
            let title = if scheme == pes_era_keyvalue::account::KONAMI_LINK_SCHEME {
                Some(Title::Pes2013)
            } else {
                Title::from_str(&scheme)
            };
            push(&mut out, user, title);
        }
        for id in self.konami_users(account) {
            push(&mut out, id, Some(Title::Pes2013));
        }
        for (scheme, value) in &creds {
            if scheme == "serial" {
                for title in pes_era_keyvalue::account::KEY_VALUE_2017_TITLES {
                    if let Some(pid) = pes_era_keyvalue::account::title_pid(title, value) {
                        push(&mut out, i64::from(pid as u32), Some(title));
                    }
                }
            }
        }
        out
    }

    /// The (profile, name, title) rows of an account's players.
    fn account_players(&self, account: UserId) -> Vec<(i32, String, Option<Title>)> {
        let Some(storage) = &self.storage else {
            return Vec::new();
        };
        let storage = storage.lock().expect("no panic holds this lock");
        let titles: HashMap<i32, String> = storage
            .profile_titles()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        let display = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .account_row(account)
            .ok()
            .flatten()
            .and_then(|r| r.username)
            .unwrap_or_default();
        for (user, linked) in self.account_users(account) {
            for (profile, name, _) in storage.profiles_of(user).unwrap_or_default() {
                if seen.insert(profile) {
                    let title = titles.get(&profile).and_then(|t| Title::from_str(t));
                    out.push((profile, name, title));
                }
            }
            // PES 2014 and later keep no roster row: the player is the `pid`
            // the login linked, and the profile its low 32 bits. OBSERVED:
            // a PES 2014 Master League Online club of a linked account was
            // missing from `/club` without this.
            if let (Some(title), Ok(pid)) = (linked, u32::try_from(user)) {
                let profile = pid as i32;
                if titles.get(&profile).and_then(|t| Title::from_str(t)) == Some(title)
                    && seen.insert(profile)
                {
                    out.push((profile, display.clone(), Some(title)));
                }
            }
        }
        out
    }

    /// `GET /club`: the signed-in account's own clubs.
    pub(crate) fn club_page(&self, session: &Session, query: &str) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let Some(view) = &self.clubs else {
            return HttpResponse::html(
                200,
                page(
                    "Club",
                    session,
                    None,
                    &crate::web::ui::empty_state("Clubs are not available on this server.", None),
                ),
            );
        };
        let filter = title_filter(query);
        let mut cards = String::new();
        for (profile, name, title) in self.account_players(account) {
            let Some(title) = title.filter(|t| filter.is_none_or(|f| f == *t)) else {
                continue;
            };
            if let Some(s) = view.summary(title, profile) {
                cards += &club_card(&s, &name);
            }
        }
        if cards.is_empty() {
            cards = crate::web::ui::empty_state(
                "No club yet. Create one in Master League Online or myClub in the game, or link a game first.",
                Some(("Set up your account", "/account")),
            );
        }
        let body = format!(
            "{}{}{cards}",
            crate::web::ui::games_line(CLUB_GAMES),
            title_links("/club", filter)
        );
        HttpResponse::html(200, page("Club", session, None, &body))
    }

    /// `GET /friends`: the account's friends, follows and blocks, read only.
    pub(crate) fn friends_page(&self, session: &Session) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let Some(mut cards) = self.friends_cards(account) else {
            return HttpResponse::html(
                200,
                page(
                    "Friends",
                    session,
                    None,
                    &crate::web::ui::empty_state("Friends are not available on this server.", None),
                ),
            );
        };
        if cards.is_empty() {
            cards = crate::web::ui::empty_state(
                "No friends or follows yet. Add friends from the game's friend list and they show here.",
                None,
            );
        }
        HttpResponse::html(200, page("Friends", session, None, &cards))
    }

    /// One card per user id `account` plays under (see [`Self::account_users`])
    /// that has a friend, follow, follower or block. Empty when there are none,
    /// `None` when no database is configured. The player's own page and the
    /// admin's account page draw the same cards.
    pub(crate) fn friends_cards(&self, account: UserId) -> Option<String> {
        let storage = self.storage.as_ref()?;
        let users = self.account_users(account);
        let storage = storage.lock().expect("no panic holds this lock");
        let follows = storage.all_follows().unwrap_or_default();
        let name_of = |uid: u32| -> String {
            if let Some((_, n, _)) = storage
                .profiles_of(i64::from(uid))
                .unwrap_or_default()
                .into_iter()
                .next()
            {
                return n;
            }
            self.identity
                .lock()
                .expect("no panic holds this lock")
                .account_row(UserId(uid))
                .ok()
                .flatten()
                .map(|r| r.display_name)
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("Player {uid}"))
        };
        // One country lookup per distinct account on the page.
        let countries = std::cell::RefCell::new(std::collections::HashMap::<u32, String>::new());
        let flag_of = |uid: u32| -> String {
            let mut map = countries.borrow_mut();
            let code = map.entry(uid).or_insert_with(|| {
                self.identity
                    .lock()
                    .expect("no panic holds this lock")
                    .account_profile(UserId(uid))
                    .unwrap_or_default()
                    .country
            });
            crate::web::flags::flag_img(code)
        };
        let list = |ids: Vec<u32>| -> String {
            if ids.is_empty() {
                return "<p class=\"muted\">None.</p>".into();
            }
            let mut names: Vec<(String, String)> =
                ids.into_iter().map(|u| (name_of(u), flag_of(u))).collect();
            names.sort();
            names.dedup();
            format!(
                "<ul class=\"plain-list\">{}</ul>",
                names
                    .iter()
                    .map(|(n, f)| format!("<li>{f}{}</li>", esc(n)))
                    .collect::<String>()
            )
        };
        let mut cards = String::new();
        for (user, title) in users {
            let uid = user as u32;
            let friends = storage.friends(uid).unwrap_or_default();
            let blocked = storage.blocked(uid).unwrap_or_default();
            let following: Vec<u32> = follows
                .iter()
                .filter(|(f, _, _)| *f == uid)
                .map(|(_, t, _)| *t)
                .collect();
            let followers: Vec<u32> = follows
                .iter()
                .filter(|(_, t, _)| *t == uid)
                .map(|(f, _, _)| *f)
                .collect();
            if friends.is_empty()
                && blocked.is_empty()
                && following.is_empty()
                && followers.is_empty()
            {
                continue;
            }
            let heading = match title {
                None => "Friends".to_string(),
                Some(Title::Pes2013) => "PES 2010 to PES 2013 (Konami ID)".to_string(),
                Some(t) => crate::web::ui::short_title(t).to_string(),
            };
            cards += &format!(
                "<div class=\"card\"><h2>{}{}</h2><div class=\"cols\"><div><h3>Friends</h3>{}</div>\
                 <div><h3>Following</h3>{}</div><div><h3>Followers</h3>{}</div>\
                 <div><h3>Blocked</h3>{}</div></div></div>",
                crate::web::ui::icon("users"),
                esc(&heading),
                list(friends),
                list(following),
                list(followers),
                list(blocked),
            );
        }
        Some(cards)
    }

    /// `GET /admin/clubs`: every club, searchable and filterable by title.
    pub(crate) fn admin_clubs_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(view) = &self.clubs else {
            return HttpResponse::html(
                200,
                page(
                    "Clubs",
                    session,
                    None,
                    &format!(
                        "{}<p>Clubs are not available.</p>",
                        crate::web::ui::games_line(CLUB_GAMES)
                    ),
                ),
            );
        };
        let fields = form_fields(query);
        let filter = title_filter(query);
        let needle = fields
            .get("q")
            .map(|q| q.trim().to_lowercase())
            .unwrap_or_default();
        let (names, titles): (HashMap<i32, String>, HashMap<i32, String>) = match &self.storage {
            Some(s) => {
                let s = s.lock().expect("no panic holds this lock");
                (
                    s.all_profiles().unwrap_or_default().into_iter().collect(),
                    s.profile_titles().unwrap_or_default().into_iter().collect(),
                )
            }
            None => Default::default(),
        };
        let mut rows = String::new();
        let mut shown = 0;
        let mut keys: Vec<(&str, Title)> = CLUB_TITLES
            .iter()
            .filter(|t| t.spec().id != "pes2012" && t.spec().id != "pes2013")
            .map(|t| (club_key(*t), *t))
            .collect();
        keys.push((club_key(Title::Pes2021), Title::Pes2021));
        'outer: for (key, default) in keys {
            for (pid, fields) in view.settings.every(key) {
                if fields.is_empty() {
                    continue;
                }
                let profile = profile_of(key, pid);
                let title = titles
                    .get(&profile)
                    .and_then(|t| Title::from_str(t))
                    .filter(|t| has_club(*t) && club_key(*t) == key)
                    .unwrap_or(default);
                if filter.is_some_and(|f| f != title) {
                    continue;
                }
                let Some(s) = view.summary(title, profile) else {
                    continue;
                };
                let player = names.get(&profile).cloned().unwrap_or_default();
                if !needle.is_empty()
                    && !player.to_lowercase().contains(&needle)
                    && !s.name.to_lowercase().contains(&needle)
                {
                    continue;
                }
                let balance = s
                    .balances
                    .iter()
                    .map(|b| format!("{} {}", b.label, b.value))
                    .collect::<Vec<_>>()
                    .join(", ");
                rows += &format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td>\
                     <td><a class=\"btn\" href=\"/admin/clubs/{}\">Open</a></td></tr>",
                    esc(crate::web::ui::short_title(title)),
                    esc(&player),
                    esc(&s.name),
                    esc(&balance),
                    esc(&s.record.get(1).map(|r| r.1.clone()).unwrap_or_default()),
                    profile,
                );
                shown += 1;
                if shown >= LIST_ROWS {
                    break 'outer;
                }
            }
        }
        if rows.is_empty() {
            rows = "<tr><td colspan=\"6\">No clubs.</td></tr>".into();
        }
        let body = format!(
            "{games}{links}<div class=\"card\"><form method=\"get\" action=\"/admin/clubs\">\
             <label>Search <input type=\"text\" name=\"q\" value=\"{q}\"></label>{keep}\
             <button type=\"submit\">Search</button></form>\
             <table><tr><th>Game</th><th>Player</th><th>Club</th><th>Balance</th>\
             <th>Won-drawn-lost</th><th></th></tr>{rows}</table></div>",
            games = crate::web::ui::games_line(CLUB_GAMES),
            links = title_links("/admin/clubs", filter),
            keep = filter
                .map(|t| format!(
                    "<input type=\"hidden\" name=\"title\" value=\"{}\">",
                    t.as_str()
                ))
                .unwrap_or_default(),
            q = esc(&needle),
        );
        HttpResponse::html(200, page("Clubs", session, None, &body))
    }

    /// The title a profile's club is kept under.
    fn club_title(&self, profile: i32) -> Option<Title> {
        let storage = self
            .storage
            .as_ref()?
            .lock()
            .expect("no panic holds this lock");
        let tag = storage
            .profile_titles()
            .unwrap_or_default()
            .into_iter()
            .find(|(p, _)| *p == profile)
            .and_then(|(_, t)| Title::from_str(&t));
        drop(storage);
        let view = self.clubs.as_ref()?;
        tag.filter(|t| has_club(*t)).or_else(|| {
            // A profile with no title tag: the club record it has says which.
            CLUB_TITLES
                .iter()
                .chain([&Title::Pes2021])
                .find(|t| {
                    let key = club_key(**t);
                    view.settings
                        .get(stored_pid(key, profile), key)
                        .is_some_and(|f| !f.is_empty())
                })
                .copied()
        })
    }

    /// `GET /admin/clubs/<profile>`: one club, with its correction forms.
    pub(crate) fn admin_club_page(
        &self,
        session: &Session,
        path: &str,
        query: &str,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(view) = &self.clubs else {
            return HttpResponse::text(404, "Not found\n");
        };
        let Some(profile) = path
            .strip_prefix("/admin/clubs/")
            .and_then(|p| p.parse::<i32>().ok())
        else {
            return HttpResponse::text(404, "Not found\n");
        };
        let Some(summary) = self
            .club_title(profile)
            .and_then(|t| view.summary(t, profile))
        else {
            return HttpResponse::text(404, "No such club\n");
        };
        let player = self
            .storage
            .as_ref()
            .and_then(|s| {
                s.lock()
                    .expect("no panic holds this lock")
                    .all_profiles()
                    .unwrap_or_default()
                    .into_iter()
                    .find(|(p, _)| *p == profile)
                    .map(|(_, n)| n)
            })
            .unwrap_or_else(|| format!("Profile {profile}"));
        let notice = match form_fields(query).get("done").map(String::as_str) {
            Some("balance") => "<p class=\"flash\">Balance saved.</p>",
            Some("reset") => "<p class=\"flash\">Club reset.</p>",
            _ => "",
        };
        let csrf = csrf_field(session);
        let forms: String = summary
            .balances
            .iter()
            .map(|b| {
                format!(
                    "<form method=\"post\" action=\"/admin/clubs/{profile}/balance\">{csrf}\
                     <input type=\"hidden\" name=\"field\" value=\"{}\">\
                     <label>{} <input type=\"number\" name=\"value\" min=\"0\" max=\"{MAX_BALANCE}\" \
                     value=\"{}\" required></label>\
                     <button type=\"submit\">Set</button></form>",
                    b.field, b.label, b.value
                )
            })
            .collect();
        let admin = format!(
            "<div class=\"card\"><h2>Correct</h2>{forms}\
             <form method=\"post\" action=\"/admin/clubs/{profile}/reset\" \
             onsubmit=\"return confirm('Reset this club?')\">{csrf}\
             <button type=\"submit\">Reset club</button></form>\
             <p class=\"muted\">A reset empties the club as the game's own reset does. \
             Every change is written to the audit log.</p></div>"
        );
        let body = format!(
            "{notice}{}{admin}<p><a href=\"/admin/clubs\">All clubs</a></p>",
            club_card(&summary, &player)
        );
        HttpResponse::html(200, page("Club", session, None, &body))
    }

    /// Keep records in the shared store and in storage.
    fn keep_club_records(
        &self,
        view: &ClubsView,
        profile: i32,
        pid: i64,
        saves: Vec<(String, Fields)>,
    ) -> Result<(), &'static str> {
        let Some(events) = &self.events else {
            return Err("No database configured\n");
        };
        if !view.settings.save_all(pid, &saves) {
            return Err("The club could not be kept\n");
        }
        let batch: Vec<Event> = saves
            .into_iter()
            .map(|(key, fields)| Event::ProfileDataSaved {
                profile: ProfileId(profile),
                key,
                fields,
            })
            .collect();
        let _ = events.try_send(batch);
        Ok(())
    }

    /// `POST /admin/clubs/<profile>/balance` and `/reset`.
    pub(crate) fn admin_club_action(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
        path: &str,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(view) = &self.clubs else {
            return HttpResponse::text(404, "Not found\n");
        };
        let rest = path.strip_prefix("/admin/clubs/").unwrap_or_default();
        let Some((profile, action)) = rest
            .split_once('/')
            .and_then(|(p, a)| Some((p.parse::<i32>().ok()?, a)))
        else {
            return HttpResponse::text(404, "Not found\n");
        };
        let Some(title) = self.club_title(profile) else {
            return HttpResponse::text(404, "No such club\n");
        };
        let key = club_key(title);
        let pid = stored_pid(key, profile);
        if view.summary(title, profile).is_none() {
            return HttpResponse::text(404, "No such club\n");
        }
        let done;
        let detail;
        let saves = match action {
            "balance" => {
                let field = fields.get("field").map(String::as_str).unwrap_or_default();
                let Some(value) = fields
                    .get("value")
                    .and_then(|v| v.trim().parse::<i64>().ok())
                    .filter(|v| (0..=MAX_BALANCE).contains(v))
                else {
                    return HttpResponse::text(400, "A balance of 0 to 2000000000\n");
                };
                done = "balance";
                detail = format!("{} {field} = {value}", title.as_str());
                match self.balance_records(view, title, pid, field, value) {
                    Some(saves) => saves,
                    None => return HttpResponse::text(400, "No such balance\n"),
                }
            }
            "reset" => {
                done = "reset";
                detail = title.as_str().to_string();
                self.reset_records_of(view, title, pid)
            }
            _ => return HttpResponse::text(404, "Not found\n"),
        };
        if let Err(e) = self.keep_club_records(view, profile, pid, saves) {
            return HttpResponse::text(400, e);
        }
        self.audit(
            session,
            if action == "balance" {
                "club-balance"
            } else {
                "club-reset"
            },
            &format!("profile {profile}"),
            &detail,
        );
        HttpResponse::redirect(&format!("/admin/clubs/{profile}?done={done}"))
    }

    fn balance_records(
        &self,
        view: &ClubsView,
        title: Title,
        pid: i64,
        field: &str,
        value: i64,
    ) -> Option<Vec<(String, Fields)>> {
        if is_ml(title) {
            if field != "funds" {
                return None;
            }
            let key = club_key(title);
            let mut club = Club::from_fields(&view.settings.get(pid, key)?);
            club.funds = value;
            return Some(vec![(key.to_string(), club.to_fields())]);
        }
        if title == Title::Pes2021 {
            let _guard = self.economy_lock();
            let mut book = Book::load(&view.settings, pid);
            match field {
                "gp" => book.wallet.gp = value,
                "coins" => book.wallet.coins = value,
                "efp" => book.wallet.efp = value,
                _ => return None,
            }
            return Some(book.changes());
        }
        let gen = Gen::from_title(title)?;
        if field != "gp" {
            return None;
        }
        let mut club = Club17::load_for(gen, &view.settings, pid);
        club.gp = Some(value);
        Some(vec![(gen.cards_key().to_string(), club.cards_fields())])
    }

    fn reset_records_of(&self, view: &ClubsView, title: Title, pid: i64) -> Vec<(String, Fields)> {
        if is_ml(title) {
            let key = club_key(title);
            let mut club = view
                .settings
                .get(pid, key)
                .map(|f| Club::from_fields(&f))
                .unwrap_or_default();
            club.reset(title);
            return vec![(key.to_string(), club.to_fields())];
        }
        if title == Title::Pes2021 {
            let _guard = self.economy_lock();
            let mut book = Book::load(&view.settings, pid);
            book.reset();
            let mut saves = reset_records(title, None);
            saves.extend(book.changes());
            return saves;
        }
        reset_records(title, Gen::from_title(title))
    }

    fn economy_lock(&self) -> Option<std::sync::MutexGuard<'_, ()>> {
        self.clubs
            .as_ref()?
            .names
            .economy
            .as_ref()
            .map(|e| e.0.lock())
    }
}
