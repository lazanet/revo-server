//! PES4's lobby on the panel: who is waiting, hosting or joining a match, and
//! the code and role each player's hook pairs with.
//!
//! PES4 has no server of its own (`docs/pes4-network.md`). Two players meet
//! at the pairing service (`pes_relay::rendezvous`) by naming one code and
//! their role. This page is where that code comes from, so nobody types one
//! into a config file: a signed-in player hosts a match and gets a fresh
//! code, another player sees it waiting and joins it, and each is shown the
//! code and the role. The pairing service is not called from
//! here; a code is only a string both hooks send it, and the service pairs
//! whatever code two requests share (hand-typed codes keep working).
//!
//! # The launcher's view (CHOSEN)
//!
//! `GET /pes4/seat/<ticket>` answers, without a session, what a launcher
//! needs to start the game for one account, as `key=value` lines:
//!
//! ```text
//! role=host
//! code=3f9c0a1b2d4e5f60
//! server=203.0.113.7:15739
//! opponent=bob
//! ```
//!
//! `opponent` is empty while a hosted match waits. The ticket is per account,
//! made the first time the account opens the page, and kept until the server
//! restarts, so the seat address in a player's downloaded `pes-dnshook.toml` keeps
//! working for every match they play. 404 when the ticket is unknown or the
//! account holds no seat; the hook waits and asks again.
//!
//! # Lifetimes (CHOSEN, none measured)
//!
//! A hosted match nobody joined is dropped after [`OPEN_TTL`], a full one
//! [`FULL_TTL`] after the join. Everything is in memory, like the panel's
//! sessions: a restart costs a waiting player one click.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pes_service_gate::http::HttpResponse;
use pes_world::ids::UserId;

use crate::web::{csrf_field, esc, page, random_hex, Session, WebApp};

/// How long a hosted match waits for a joiner. CHOSEN: the pairing service
/// holds a waiting code for 10 minutes from its first request; this is longer
/// so a host who has not started the game yet still has time.
pub const OPEN_TTL: Duration = Duration::from_secs(30 * 60);
/// How long a full match is listed after the join. CHOSEN: a PES4 match with
/// its menus is well under an hour; the relay pair has its own lifetime.
pub const FULL_TTL: Duration = Duration::from_secs(3 * 60 * 60);
/// Matches held at once. CHOSEN, a bound on what one panel keeps.
pub const MAX_MATCHES: usize = 512;

/// Which side a player plays, in the pairing service's spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Host,
    Join,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Host => "host",
            Role::Join => "join",
        }
    }
}

#[derive(Debug, Clone)]
struct Seat {
    account: UserId,
    name: String,
}

#[derive(Debug, Clone)]
struct Pes4Match {
    id: u32,
    code: String,
    host: Seat,
    joiner: Option<Seat>,
    /// When it was hosted, or when it was joined once full.
    since: Instant,
}

/// One account's place in a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatView {
    pub match_id: u32,
    pub role: Role,
    pub code: String,
    /// The other player's name, `None` while a hosted match waits.
    pub opponent: Option<String>,
}

/// A hosted match with a free seat, for the waiting list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenMatch {
    pub id: u32,
    pub host: String,
    pub waiting: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LobbyError {
    AlreadySeated,
    NoSuchMatch,
    Full,
    OwnMatch,
    Busy,
}

impl LobbyError {
    fn message(&self) -> &'static str {
        match self {
            LobbyError::AlreadySeated => "You are already in a match; leave it first",
            LobbyError::NoSuchMatch => "That match is gone",
            LobbyError::Full => "That match already has two players",
            LobbyError::OwnMatch => "That is your own match",
            LobbyError::Busy => "Too many matches are open; try again later",
        }
    }
}

#[derive(Default)]
struct State {
    matches: Vec<Pes4Match>,
    next_id: u32,
    ticket_account: HashMap<String, UserId>,
    account_ticket: HashMap<UserId, String>,
}

impl State {
    fn sweep(&mut self, now: Instant) {
        self.matches.retain(|m| {
            let ttl = if m.joiner.is_some() {
                FULL_TTL
            } else {
                OPEN_TTL
            };
            now.saturating_duration_since(m.since) < ttl
        });
    }

    fn seated(&self, account: UserId) -> Option<&Pes4Match> {
        self.matches.iter().find(|m| {
            m.host.account == account || m.joiner.as_ref().is_some_and(|j| j.account == account)
        })
    }
}

/// The lobby, shared by every panel request. Cheap to clone.
#[derive(Clone, Default)]
pub struct Pes4Lobby {
    state: Arc<Mutex<State>>,
}

impl Pes4Lobby {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("no panic holds this lock")
    }

    /// Whether `code` belongs to a match this lobby holds. What the pairing
    /// service asks in registered mode, where only a code a signed-in player
    /// was issued pairs anyone.
    pub fn has_code(&self, code: &str, now: Instant) -> bool {
        let mut s = self.lock();
        s.sweep(now);
        s.matches.iter().any(|m| m.code == code)
    }

    /// Host a new match with a fresh code.
    pub fn host(&self, account: UserId, name: &str, now: Instant) -> Result<SeatView, LobbyError> {
        let mut s = self.lock();
        s.sweep(now);
        if s.seated(account).is_some() {
            return Err(LobbyError::AlreadySeated);
        }
        if s.matches.len() >= MAX_MATCHES {
            return Err(LobbyError::Busy);
        }
        s.next_id = s.next_id.wrapping_add(1).max(1);
        // 16 hex digits: within the pairing service's 32-character codes, and
        // too many to guess, since a code is all a stranger would need to take
        // a waiting side.
        let code = random_hex(8);
        let id = s.next_id;
        s.matches.push(Pes4Match {
            id,
            code: code.clone(),
            host: Seat {
                account,
                name: name.to_string(),
            },
            joiner: None,
            since: now,
        });
        Ok(SeatView {
            match_id: id,
            role: Role::Host,
            code,
            opponent: None,
        })
    }

    /// Take the free seat in match `id`.
    pub fn join(
        &self,
        account: UserId,
        name: &str,
        id: u32,
        now: Instant,
    ) -> Result<SeatView, LobbyError> {
        let mut s = self.lock();
        s.sweep(now);
        if let Some(m) = s.seated(account) {
            return Err(if m.id == id && m.host.account == account {
                LobbyError::OwnMatch
            } else {
                LobbyError::AlreadySeated
            });
        }
        let m = s
            .matches
            .iter_mut()
            .find(|m| m.id == id)
            .ok_or(LobbyError::NoSuchMatch)?;
        if m.joiner.is_some() {
            return Err(LobbyError::Full);
        }
        m.joiner = Some(Seat {
            account,
            name: name.to_string(),
        });
        m.since = now;
        Ok(SeatView {
            match_id: id,
            role: Role::Join,
            code: m.code.clone(),
            opponent: Some(m.host.name.clone()),
        })
    }

    /// Give up this account's seat. A host leaving ends the match; a joiner
    /// leaving frees the seat for someone else. `false` when it held none.
    pub fn leave(&self, account: UserId, now: Instant) -> bool {
        let mut s = self.lock();
        s.sweep(now);
        let Some(i) = s.matches.iter().position(|m| {
            m.host.account == account || m.joiner.as_ref().is_some_and(|j| j.account == account)
        }) else {
            return false;
        };
        if s.matches[i].host.account == account {
            s.matches.remove(i);
        } else {
            // A fresh code, so the player who left cannot pair into the
            // seat's next occupant's match with the code they still know.
            let m = &mut s.matches[i];
            m.joiner = None;
            m.code = random_hex(8);
            m.since = now;
        }
        true
    }

    pub fn seat(&self, account: UserId, now: Instant) -> Option<SeatView> {
        let mut s = self.lock();
        s.sweep(now);
        let m = s.seated(account)?;
        let (role, opponent) = if m.host.account == account {
            (Role::Host, m.joiner.as_ref().map(|j| j.name.clone()))
        } else {
            (Role::Join, Some(m.host.name.clone()))
        };
        Some(SeatView {
            match_id: m.id,
            role,
            code: m.code.clone(),
            opponent,
        })
    }

    /// Hosted matches with a free seat, oldest first.
    pub fn open(&self, now: Instant) -> Vec<OpenMatch> {
        let mut s = self.lock();
        s.sweep(now);
        s.matches
            .iter()
            .filter(|m| m.joiner.is_none())
            .map(|m| OpenMatch {
                id: m.id,
                host: m.host.name.clone(),
                waiting: now.saturating_duration_since(m.since),
            })
            .collect()
    }

    /// Matches with both seats taken.
    pub fn playing(&self, now: Instant) -> usize {
        let mut s = self.lock();
        s.sweep(now);
        s.matches.iter().filter(|m| m.joiner.is_some()).count()
    }

    /// This account's launcher ticket, made on first use.
    pub fn ticket(&self, account: UserId) -> String {
        let mut s = self.lock();
        if let Some(t) = s.account_ticket.get(&account) {
            return t.clone();
        }
        let ticket = random_hex(16);
        s.ticket_account.insert(ticket.clone(), account);
        s.account_ticket.insert(account, ticket.clone());
        ticket
    }

    pub fn account_for_ticket(&self, ticket: &str) -> Option<UserId> {
        self.lock().ticket_account.get(ticket).copied()
    }

    /// Take a ticket an earlier process issued, so it answers again.
    pub fn remember(&self, account: UserId, ticket: &str) {
        let mut s = self.lock();
        s.ticket_account.insert(ticket.to_string(), account);
        s.account_ticket.insert(account, ticket.to_string());
    }
}

/// The launcher's answer for one seat. See the module doc.
pub fn seat_text(seat: &SeatView, server: Option<SocketAddr>) -> String {
    format!(
        "role={}\ncode={}\nserver={}\nopponent={}\n",
        seat.role.as_str(),
        seat.code,
        server.map(|s| s.to_string()).unwrap_or_default(),
        seat.opponent.as_deref().unwrap_or(""),
    )
}

fn minutes(d: Duration) -> String {
    match d.as_secs() / 60 {
        0 => "under a minute".to_string(),
        1 => "1 minute".to_string(),
        n => format!("{n} minutes"),
    }
}

impl WebApp {
    /// The account's launcher ticket: the one kept with the account
    /// (`pes4_ticket` in the account table) so it outlives a restart, or a
    /// new one, kept there.
    fn pes4_ticket(&self, account: UserId) -> String {
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        if let Ok(Some(kept)) = identity.pes4_ticket(account) {
            self.pes4_lobby.remember(account, &kept);
            return kept;
        }
        let ticket = self.pes4_lobby.ticket(account);
        if let Err(e) = identity.set_pes4_ticket(account, &ticket) {
            tracing::warn!(account = account.get(), error = %e, "the PES4 launcher ticket was not kept; it lasts until a restart");
        }
        ticket
    }

    /// What the game-files zip needs for this account's PES4 folder: its seat
    /// address and the pairing service. `None` when the deployment does not
    /// serve PES4.
    pub(crate) fn pes4_files(&self, account: UserId) -> Option<crate::game_files::Pes4Files> {
        if !self.pes4_enabled() {
            return None;
        }
        Some(crate::game_files::Pes4Files {
            seat_url: format!(
                "{}/pes4/seat/{}",
                self.config.web_public_url(),
                self.pes4_ticket(account)
            ),
            server: self.pes4_server()?,
        })
    }

    fn pes4_account_for_ticket(&self, ticket: &str) -> Option<UserId> {
        if let Some(account) = self.pes4_lobby.account_for_ticket(ticket) {
            return Some(account);
        }
        let account = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .account_for_pes4_ticket(ticket)
            .ok()
            .flatten()?;
        self.pes4_lobby.remember(account, ticket);
        Some(account)
    }

    /// Whether this deployment serves PES4's pairing service, and so this page.
    pub(crate) fn pes4_enabled(&self) -> bool {
        self.config.pes4.enabled
    }

    /// The pairing service's address as players reach it: the relay's
    /// advertised address and the service's port.
    fn pes4_server(&self) -> Option<SocketAddr> {
        let (pairing, _, advertise) = self.config.pes4.resolve(&self.config.advertise_ip).ok()?;
        Some(SocketAddr::new(advertise, pairing.port()))
    }

    /// The name other players see: the panel username, else the display name.
    fn pes4_name(&self, account: UserId) -> Option<String> {
        let row = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .account_row(account)
            .ok()
            .flatten()?;
        Some(row.username.unwrap_or(row.display_name))
    }

    pub(crate) fn pes4_page(&self, session: &Session, flash: Option<&str>) -> HttpResponse {
        let Some(account) = session.account else {
            return HttpResponse::redirect("/login");
        };
        let body = self.pes4_body(session, account, "/pes4");
        let body = format!("{}{body}", crate::web::ui::games_line("PES 4 and WE 8"));
        HttpResponse::html(200, page("PES4", session, flash, &body))
    }

    /// The seat, the waiting list and the game-files note, as the body of
    /// `/pes4` and of the PES 4 section on `/play`. `reload` is the page a
    /// waiting host's ten-second reload returns to.
    pub(crate) fn pes4_body(&self, session: &Session, account: UserId, reload: &str) -> String {
        let now = Instant::now();
        let lobby = &self.pes4_lobby;
        let ticket = self.pes4_ticket(account);
        let csrf = csrf_field(session);
        let server = self
            .pes4_server()
            .map(|s| s.to_string())
            .unwrap_or_default();

        let seat = lobby.seat(account, now);
        // A host waiting for a joiner sees the join without pressing Refresh:
        // the page loads itself again every ten seconds while it waits.
        // CHOSEN interval. A GET of `/pes4`, never a reload, so a page
        // rendered after a POST is not posted again.
        let poll = if seat
            .as_ref()
            .is_some_and(|s| s.role == Role::Host && s.opponent.is_none())
        {
            format!("<script>setTimeout(function(){{location.href='{reload}'}},10000)</script>")
        } else {
            String::new()
        };
        // One seat per account, so a seated player is offered no Join: a host
        // saw one on its own waiting match.
        let seated = seat.is_some();
        let seat_card = match seat {
            Some(seat) => {
                let who = match (&seat.role, &seat.opponent) {
                    (Role::Host, None) => {
                        "You are hosting. Waiting for someone to join.".to_string()
                    }
                    (Role::Host, Some(o)) => format!("You are hosting; {} joined.", esc(o)),
                    (Role::Join, o) => format!(
                        "You are joining {}'s match.",
                        esc(o.as_deref().unwrap_or(""))
                    ),
                };
                let direct_ip = self
                    .pes4_server()
                    .map(|s| s.ip().to_string())
                    .unwrap_or_default();
                let menu = match seat.role {
                    Role::Host => "In PES4, open the network mode and host.".to_string(),
                    Role::Join => format!(
                        "In PES4, open the network mode, choose Direct IP, confirm the address it shows \
                         (<code>{}</code>), and join.",
                        esc(&direct_ip)
                    ),
                };
                format!(
                    "<div class=\"card setup-card\"><h2>{ic}Your match</h2><p>{who}</p>\
                     {stats}\
                     <p class=\"muted\">Start PES4 as usual. {menu}</p>\
                     <form method=\"post\" action=\"/pes4/leave\">{csrf}\
                     <button type=\"submit\" class=\"btn btn-danger\">Leave</button></form></div>",
                    ic = crate::web::ui::icon("gamepad"),
                    stats = stat_tiles(seat.role.as_str(), &seat.code),
                )
            }
            None => format!(
                "<div class=\"card\"><h2>{ic}Host a match</h2>\
                 <p class=\"muted\">Open a match and wait for someone to join.</p>\
                 <form method=\"post\" action=\"/pes4/host\">{csrf}\
                 <button type=\"submit\" class=\"btn btn-primary\">{plus}Host a match</button></form></div>",
                ic = crate::web::ui::icon("futbol"),
                plus = crate::web::ui::icon("plus")
            ),
        };

        let open = lobby.open(now);
        let rows: Vec<Vec<String>> = open
            .iter()
            .map(|m| {
                let join = if seated {
                    String::new()
                } else {
                    format!(
                        "<form method=\"post\" action=\"/pes4/join\" style=\"display:inline\">{csrf}\
                         <input type=\"hidden\" name=\"match\" value=\"{id}\">\
                         <button type=\"submit\" class=\"btn btn-primary small\">Join</button></form>",
                        id = m.id,
                    )
                };
                vec![esc(&m.host), minutes(m.waiting), join]
            })
            .collect();
        let waiting = if open.is_empty() {
            crate::web::ui::empty_state(
                "Nobody is waiting. Host a match and others can join.",
                None,
            )
        } else {
            crate::web::ui::table(&["Host", "Waiting", ""], rows)
        };
        let seat_url = format!("{}/pes4/seat/{ticket}", self.config.web_public_url());
        let playing = match lobby.playing(now) {
            1 => "1 match in play.".to_string(),
            n => format!("{n} matches in play."),
        };

        let body = format!(
            "{seat_card}\
             <div class=\"card\"><h2>{i1}Waiting to play</h2>{waiting}\
             <p class=\"muted\">{playing} <a href=\"{reload}\">Refresh</a></p></div>\
             <div class=\"card\"><h2>{i2}Game files</h2>\
             <p class=\"muted\">The PES4 files carry your own seat, so PES4 finds your match by \
             itself. Download them again if you reset your seat.</p>\
             <div class=\"dl-item\"><a class=\"button\" href=\"/account/download/pes4\">{dl}Download PES4 files</a></div>\
             <details><summary>Advanced</summary>\
             <p class=\"muted\">For a manual setup, your seat address. In \
             <code>pes-dnshook.toml</code>, under <code>[pes4]</code>, as <code>seat</code>. \
             The pairing service is <code>{server}</code>.</p>\
             {seat}</details></div>{poll}",
            seat = crate::web::copy_field("pes4-seat", &seat_url),
            i1 = crate::web::ui::icon("clock"),
            i2 = crate::web::ui::icon("download"),
            dl = crate::web::ui::icon("download"),
            server = esc(&server),
        );
        body
    }

    pub(crate) fn pes4_action(
        &self,
        session: &mut Session,
        fields: &HashMap<String, String>,
        action: &str,
    ) -> HttpResponse {
        let Some(account) = session.account else {
            return HttpResponse::redirect("/login");
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let now = Instant::now();
        let lobby = &self.pes4_lobby;
        let Some(name) = self.pes4_name(account) else {
            return HttpResponse::redirect("/login");
        };
        let outcome = match action {
            "host" => lobby
                .host(account, &name, now)
                .map(|_| "Match hosted".to_string()),
            "join" => match fields.get("match").and_then(|m| m.parse::<u32>().ok()) {
                Some(id) => lobby
                    .join(account, &name, id, now)
                    .map(|s| format!("Joined {}'s match", s.opponent.unwrap_or_default())),
                None => Err(LobbyError::NoSuchMatch),
            },
            _ => Ok(if lobby.leave(account, now) {
                "Left the match"
            } else {
                "You were not in a match"
            }
            .to_string()),
        };
        match &outcome {
            Ok(done) => tracing::info!(account = account.get(), action, %done, "pes4 lobby"),
            Err(e) => tracing::debug!(account = account.get(), action, ?e, "pes4 lobby refused"),
        }
        session.flash = Some(match outcome {
            Ok(m) => m,
            Err(e) => e.message().to_string(),
        });
        HttpResponse::redirect("/pes4")
    }

    /// `GET /pes4/seat/<ticket>`, for the launcher. No session.
    pub(crate) fn pes4_seat(&self, ticket: &str) -> HttpResponse {
        let Some(account) = self.pes4_account_for_ticket(ticket) else {
            return HttpResponse::text(404, "Unknown ticket\n");
        };
        match self.pes4_lobby.seat(account, Instant::now()) {
            Some(seat) => HttpResponse::text(200, seat_text(&seat, self.pes4_server())),
            None => {
                HttpResponse::text(404, "No match; host or join one on the panel's PES4 page\n")
            }
        }
    }
}

/// Role and code tiles of the "Your match" card. The code is a long
/// unbroken token, so it wraps anywhere and sits in a small monospace size
/// inside a tile that may shrink (`.stat` has `min-width: 0`).
fn stat_tiles(role: &str, code: &str) -> String {
    format!(
        "<div class=\"stat-row\"><div class=\"stat\"><b>{role}</b><span>Role</span></div>\
         <div class=\"stat\"><b class=\"mono code\" id=\"pes4-code\">{code}</b><span>Code</span>\
         <button type=\"button\" class=\"btn-copy\" data-copy=\"pes4-code\">Copy</button></div></div>",
        role = esc(role),
        code = esc(code),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_card_tiles_wrap_the_code_and_offer_copy() {
        let html = stat_tiles("host", "12b825059a488560aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert!(html.contains("class=\"stat-row\""));
        assert!(html.contains("class=\"mono code\" id=\"pes4-code\""));
        assert!(html.contains("data-copy=\"pes4-code\""));
        let css = crate::web::ui::CSS;
        assert!(css.contains(".stat { background: var(--bg); border-radius: var(--radius); padding: var(--s3); min-width: 0; }"));
        assert!(css.contains("overflow-wrap: anywhere"));
        assert!(css.contains(".stat b.code"));
    }

    const A: UserId = UserId(1);
    const B: UserId = UserId(2);
    const C: UserId = UserId(3);

    #[test]
    fn only_an_issued_code_is_known_to_the_pairing_filter() {
        let lobby = Pes4Lobby::default();
        let t0 = Instant::now();
        let host = lobby.host(A, "alice", t0).unwrap();
        assert!(lobby.has_code(&host.code, t0));
        assert!(!lobby.has_code("typed-by-hand", t0));
        lobby.leave(A, t0);
        assert!(
            !lobby.has_code(&host.code, t0),
            "a closed match's code is gone"
        );
    }

    #[test]
    fn a_host_waits_a_joiner_takes_the_seat_and_both_see_one_code() {
        let lobby = Pes4Lobby::default();
        let t0 = Instant::now();
        let host = lobby.host(A, "alice", t0).unwrap();
        assert_eq!(host.role, Role::Host);
        assert!(
            pes_relay::rendezvous::valid_code(&host.code),
            "{}",
            host.code
        );
        assert_eq!(
            lobby.open(t0),
            vec![OpenMatch {
                id: host.match_id,
                host: "alice".into(),
                waiting: Duration::ZERO
            }]
        );

        let join = lobby.join(B, "bob", host.match_id, t0).unwrap();
        assert_eq!(
            (join.role, join.code.as_str(), join.opponent.as_deref()),
            (Role::Join, host.code.as_str(), Some("alice"))
        );
        assert_eq!(lobby.seat(A, t0).unwrap().opponent.as_deref(), Some("bob"));
        assert!(lobby.open(t0).is_empty());
        assert_eq!(lobby.playing(t0), 1);
        assert_eq!(
            lobby.join(C, "carol", host.match_id, t0),
            Err(LobbyError::Full)
        );
    }

    #[test]
    fn one_seat_per_account_and_not_your_own_match() {
        let lobby = Pes4Lobby::default();
        let t0 = Instant::now();
        let m = lobby.host(A, "alice", t0).unwrap();
        assert_eq!(lobby.host(A, "alice", t0), Err(LobbyError::AlreadySeated));
        assert_eq!(
            lobby.join(A, "alice", m.match_id, t0),
            Err(LobbyError::OwnMatch)
        );
        assert_eq!(lobby.join(B, "bob", 999, t0), Err(LobbyError::NoSuchMatch));
        lobby.join(B, "bob", m.match_id, t0).unwrap();
        assert_eq!(lobby.host(B, "bob", t0), Err(LobbyError::AlreadySeated));
    }

    #[test]
    fn leaving_frees_the_seat_with_a_new_code_or_ends_the_match() {
        let lobby = Pes4Lobby::default();
        let t0 = Instant::now();
        let m = lobby.host(A, "alice", t0).unwrap();
        lobby.join(B, "bob", m.match_id, t0).unwrap();
        assert!(lobby.leave(B, t0));
        assert!(lobby.seat(B, t0).is_none());
        let after = lobby.seat(A, t0).unwrap();
        assert_eq!(after.opponent, None);
        assert_ne!(
            after.code, m.code,
            "the leaver's code no longer reaches this match"
        );
        assert!(lobby.leave(A, t0));
        assert!(lobby.open(t0).is_empty());
        assert!(!lobby.leave(A, t0));
    }

    #[test]
    fn matches_expire() {
        let lobby = Pes4Lobby::default();
        let t0 = Instant::now();
        lobby.host(A, "alice", t0).unwrap();
        assert!(
            lobby.seat(A, t0 + OPEN_TTL).is_none(),
            "nobody joined in time"
        );
        let m = lobby.host(A, "alice", t0 + OPEN_TTL).unwrap();
        let joined = t0 + OPEN_TTL + Duration::from_secs(60);
        lobby.join(B, "bob", m.match_id, joined).unwrap();
        assert!(
            lobby.seat(B, joined + OPEN_TTL).is_some(),
            "a full match outlives the open limit"
        );
        assert!(lobby.seat(B, joined + FULL_TTL).is_none());
    }

    #[test]
    fn tickets_are_per_account_and_stable() {
        let lobby = Pes4Lobby::default();
        let a = lobby.ticket(A);
        assert_eq!(lobby.ticket(A), a);
        assert_ne!(lobby.ticket(B), a);
        assert_eq!(lobby.account_for_ticket(&a), Some(A));
        assert_eq!(lobby.account_for_ticket("nope"), None);
    }

    #[test]
    fn the_launcher_text_is_key_value_lines() {
        let seat = SeatView {
            match_id: 1,
            role: Role::Join,
            code: "abc".into(),
            opponent: Some("alice".into()),
        };
        assert_eq!(
            seat_text(&seat, Some("203.0.113.7:15739".parse().unwrap())),
            "role=join\ncode=abc\nserver=203.0.113.7:15739\nopponent=alice\n"
        );
        let waiting = SeatView {
            opponent: None,
            role: Role::Host,
            ..seat
        };
        assert_eq!(
            seat_text(&waiting, None),
            "role=host\ncode=abc\nserver=\nopponent=\n"
        );
    }
}
