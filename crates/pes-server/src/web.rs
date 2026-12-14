//! The account panel: register, log in, manage a player's own game
//! credentials, and (for an account with the admin flag) manage everyone
//! else's.
//!
//! Server-rendered HTML, no JavaScript, no template engine: every page is a
//! `format!` string. That is a deliberate match to `pes_service_gate::http`,
//! which exists for the same reason - this project is small on purpose, and
//! a real templating stack or a JS framework would be many times the code of
//! everything this panel actually needs to do.
//!
//! # Where this sits
//!
//! [`WebApp::route`] is pure, like `HttpGate::route`: it takes a request and
//! returns a response, and every decision it makes is inspectable without a
//! socket. The listener in `main.rs` is the only part that touches a
//! `TcpStream`, using the same `pes_service_gate::http::read_request` the
//! discovery and asset services already use.
//!
//! # Reaching the live game World
//!
//! The World talks to its callers by message passing on a queue a turn at a
//! time, not by being read from or written to directly. Both directions of
//! that bridge exist: `main.rs`'s observer refreshes `online` and `rooms`
//! from the World after every turn, for [`WebApp::online_card`] and
//! [`WebApp::admin_rooms_page`]; `runtime` is the other way, a
//! [`pes_runtime::RuntimeHandle`] an admin action drops a `Command` on for
//! the World to pick up on its next turn (kicking a connection or account,
//! muting chat, closing a room, ending a match). See the `impl WebApp` block
//! headed "Reaching the live game World" below.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use pes_identity::Credential;
#[cfg(test)]
use pes_identity::IdentityProvider as _;
use pes_runtime::RuntimeMsg;
use pes_service_gate::http::{HttpRequest, HttpResponse};
use pes_service_gate::limit::{AccountCreation, LoginLockout, RateLimiter};
use pes_storage_sqlite::{LinkOutcome, SqliteIdentity};
use pes_world::command::{Command, Event};
use pes_world::ids::{ConnId, LobbyId, ProfileId, RoomId, UserId};
use tokio::sync::mpsc;

use pes_proto::Title;

use crate::config::{Config, SteamVerifyMode};
use crate::steam_openid::{self, SteamOpenIdVerifier};
use crate::steam_verify::{SteamProfile, SteamProfileFetcher, VanityLookup};

/// The cookie this panel sets and reads.
const COOKIE_NAME: &str = "pes_session";

/// One browser's session.
///
/// Anonymous until [`Session::account`] is set, which is deliberate: even the
/// register and login forms carry a CSRF token, and a session has to exist
/// before either can.
#[derive(Clone)]
pub(crate) struct Session {
    pub(crate) account: Option<UserId>,
    pub(crate) admin: bool,
    csrf: String,
    /// When a request last used this session, for [`admit`].
    seen: std::time::Instant,
    /// Whether this request's response carries the CSRF token. A new session
    /// whose token went nowhere has nothing to check it against later and is
    /// not kept.
    csrf_used: std::cell::Cell<bool>,
    /// Set by a successful login or registration. See [`WebApp::finish_session`].
    signed_in_now: bool,
    /// The "Sign in through Steam" attempt this browser has started, if any.
    steam_openid: Option<OpenIdPending>,
    /// A message for the next page this session loads, for a route that
    /// answers with a redirect.
    pub(crate) flash: Option<String>,
    /// When the session began, or when it last signed in, in Unix seconds.
    started: i64,
    /// The address that first reached the session, for the "signed in on"
    /// list. Empty where the listener did not say.
    from: String,
    /// Whether the nav offers "Register": off when `[web] registration` is
    /// closed. Set on every request from the configuration, so it is never
    /// stale.
    register_link: bool,
    /// What the navigation needs from the request. See [`nav::Ctx`].
    pub(crate) nav: nav::Ctx,
}

/// A "Sign in through Steam" attempt, from the redirect to Steam until its
/// callback. Held in the session so an assertion only completes in the
/// browser that asked for it.
#[derive(Clone)]
struct OpenIdPending {
    state: String,
    issued: std::time::Instant,
    /// The signed-in account the proven id is linked to.
    account: UserId,
    /// The device registration this sign-in finishes, as its eight-character
    /// user code. `None` for a plain link of a Steam id.
    device: Option<String>,
}

/// How long a started Steam sign-in may take to come back. **Chosen**: the
/// round trip is a sign-in form on Steam's side, a minute or two at most.
const OPENID_TTL: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// Where Steam sends the browser back to, for both linking and signing in.
const OPENID_CALLBACK_PATH: &str = "/account/steam/openid/callback";

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Session {
    fn anonymous() -> Self {
        Self {
            account: None,
            admin: false,
            csrf: random_hex(16),
            seen: std::time::Instant::now(),
            csrf_used: std::cell::Cell::new(false),
            signed_in_now: false,
            steam_openid: None,
            flash: None,
            started: unix_now(),
            from: String::new(),
            register_link: true,
            nav: nav::Ctx::default(),
        }
    }

    /// The CSRF token, for a form. Marks the session as needing to be kept.
    pub(crate) fn csrf(&self) -> &str {
        self.csrf_used.set(true);
        &self.csrf
    }

    fn idle_limit(&self) -> std::time::Duration {
        if self.account.is_some() {
            SIGNED_IN_IDLE
        } else {
            ANONYMOUS_IDLE
        }
    }

    fn expired(&self, now: std::time::Instant) -> bool {
        now.duration_since(self.seen) >= self.idle_limit()
    }
}

/// How long an unused session is kept. Anonymous sessions go quickly, since
/// one is minted for every visitor who opens a form; a signed-in one lasts
/// about a week of inactivity. Both are chosen.
const ANONYMOUS_IDLE: std::time::Duration = std::time::Duration::from_secs(30 * 60);
const SIGNED_IN_IDLE: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);
/// A hard ceiling on sessions held, so a flood of visitors cannot grow the
/// map without bound. **Chosen.**
const MAX_SESSIONS: usize = 10_000;

/// Add a session to a map that holds at most `max`, making room if needed.
/// `false` when there is no room this session may take.
///
/// Room is made from expired sessions first, then from the least recently
/// used anonymous one. A signed-in session is evicted only for another
/// signed-in one, so a flood of anonymous visitors can never log a player
/// out; an anonymous session that finds the map full of signed-in ones is
/// refused instead.
fn admit(
    sessions: &mut HashMap<String, Session>,
    token: String,
    session: Session,
    max: usize,
) -> bool {
    if sessions.len() >= max {
        let now = std::time::Instant::now();
        sessions.retain(|_, s| !s.expired(now));
    }
    if sessions.len() >= max {
        let oldest = |signed_in: bool| {
            sessions
                .iter()
                .filter(|(_, s)| s.account.is_some() == signed_in)
                .min_by_key(|(_, s)| s.seen)
                .map(|(t, _)| t.clone())
        };
        let victim = oldest(false).or_else(|| {
            if session.account.is_some() {
                oldest(true)
            } else {
                None
            }
        });
        match victim {
            Some(token) => {
                sessions.remove(&token);
            }
            None => return false,
        }
    }
    sessions.insert(token, session);
    true
}

/// Sixteen bytes of hex, for a session token or a CSRF value. Not a
/// [`pes_identity::Credential`]: this project's login tokens are compared for
/// equality against a stored value, and a session token is exactly the same
/// shape of thing, just never persisted anywhere but this map.
pub(crate) fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).expect("the operating system has a random source");
    pes_identity::bearer_hex(&buf)
}

/// Percent-decode a `application/x-www-form-urlencoded` body.
///
/// `pes_service_gate`'s own `form_fields` (in `assets.rs`) does not do this,
/// because none of that crate's fields ever carry a byte worth decoding. A
/// password or a display name typed into a browser form does, so this panel
/// needs its own.
pub(crate) fn form_fields(body: &str) -> HashMap<String, String> {
    fn decode(s: &str) -> String {
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'+' => {
                    out.push(b' ');
                    i += 1;
                }
                b'%' if i + 2 < bytes.len() => {
                    match u8::from_str_radix(
                        std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""),
                        16,
                    ) {
                        Ok(byte) => {
                            out.push(byte);
                            i += 3;
                        }
                        Err(_) => {
                            out.push(bytes[i]);
                            i += 1;
                        }
                    }
                }
                b => {
                    out.push(b);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }
    body.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (decode(k), decode(v)),
            None => (decode(pair), String::new()),
        })
        .collect()
}

/// A shape check, not a validator: one `@` with something on each side and a
/// `.` after it, which is enough to catch a typo before this project ever
/// tries to mail it. The only thing that actually proves an address is real
/// is the verification link sent to it.
/// A password refused beyond its length: one that is
/// the username (case ignored) or contains "1234".
fn weak_password(password: &str, username: &str) -> Option<&'static str> {
    if !username.is_empty() && password.eq_ignore_ascii_case(username) {
        return Some("the password cannot be the username");
    }
    if password.contains("1234") {
        return Some("the password cannot contain 1234");
    }
    None
}

fn looks_like_an_email(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

/// Escape text for a `text/html` response. Every user-controlled string this
/// module writes into a page - a username, a ban reason, a credential's
/// stored value - goes through this first.
pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The account table and player-listing backends this panel reads and
/// writes, and the sessions it keeps in memory.
///
/// Sessions are deliberately not persisted: a restart logging every browser
/// out costs nothing a game server restart does not already cost a player
/// (every socket closes anyway), and keeping them in `SqliteIdentity`'s own
/// database would tie this panel's session lifetime to a schema migration
/// story it does not need.
/// Who is online, as the game World last published it.
pub type OnlineBoard = Arc<Mutex<Vec<pes_world::world::OnlinePlayer>>>;
/// Every room in every lobby, as the game World last published it.
pub type RoomBoard = Arc<Mutex<Vec<pes_world::world::RoomSummary>>>;

/// Every lobby, as the World last published it, for the lobby editor.
pub type LobbyBoard = Arc<Mutex<Vec<pes_world::world::LobbyRow>>>;
pub use crate::web_groups::GroupBoardShared;

#[derive(Clone)]
pub struct WebApp {
    pub(crate) identity: Arc<Mutex<SqliteIdentity>>,
    /// Where a player's own game profiles are read from, and where a
    /// deletion is submitted. `None` when this deployment keeps no database,
    /// in which case the account panel still works and the players list
    /// says so rather than showing nothing silently.
    pub(crate) storage: Option<Arc<Mutex<pes_storage_sqlite::SqliteStorage>>>,
    /// The same event pipeline the World's own turns feed, so a profile
    /// deleted from this panel goes through the one path this project
    /// already trusts to keep the log and the projection in step. `None`
    /// under the same condition as `storage`.
    pub(crate) events: Option<mpsc::Sender<Vec<Event>>>,
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    /// This deployment's own configuration, for the per-game "download client
    /// config" links and the admin page's configuration export. Never
    /// mutated: a running server's configuration only ever changes by
    /// restarting it with a different file.
    pub(crate) config: Arc<Config>,
    /// How hard a player's own Steam id claim is checked before linking. See
    /// [`SteamVerifyMode`].
    steam_verify: SteamVerifyMode,
    steam_fetcher: Arc<dyn SteamProfileFetcher>,
    steam_openid: Arc<dyn SteamOpenIdVerifier>,
    /// Codes issued under `SteamVerifyMode::ProfileCode`, keyed by account.
    /// In-memory like `sessions`: a restart costing a player an unfinished
    /// verification attempt is a small price for not needing a schema for
    /// something that lives thirty minutes.
    steam_codes: Arc<Mutex<HashMap<UserId, (String, std::time::Instant)>>>,
    /// The database and every live feed the Announcements page edits. See
    /// `crate::web_content::AnnouncementsAdmin`.
    pub(crate) announcements: crate::web_content::AnnouncementsAdmin,
    limits: WebLimits,
    /// Limits of the `/launcher/*` endpoints. See `crate::web_launcher`.
    pub(crate) launcher_limits: crate::web_launcher::LauncherLimits,
    /// Who is online, for the admin page. Empty when nothing publishes it.
    online: OnlineBoard,
    /// Every room in every lobby, for the rooms page. Empty when nothing
    /// publishes it.
    rooms: RoomBoard,
    lobbies: LobbyBoard,
    /// Every group, for the groups pages. Empty when nothing publishes it.
    pub(crate) groups: GroupBoardShared,
    /// Where group commands go instead of the runtime, for a test to read.
    pub(crate) group_sink: Option<Arc<Mutex<Vec<Command>>>>,
    /// What the public `/events` page reads. `None` hides the page.
    pub(crate) tournaments: Option<crate::web_events::EventsView>,
    pub(crate) schedule_admin: Option<crate::web_schedule::ScheduleAdmin>,
    pub(crate) pes6_cups_admin: Option<crate::web_pes6_cups::Pes6CupsAdmin>,
    /// What the club pages read. `None` hides them.
    pub(crate) clubs: Option<crate::web_clubs::ClubsView>,
    /// Where an admin action that must reach the live game World is sent:
    /// disconnecting an account or one connection, muting chat, closing a
    /// room, ending a match. `None` runs the panel with no game runtime
    /// behind it (a test, or a deployment with the game services off), in
    /// which case those actions are refused rather than silently no-ops.
    pub(crate) runtime: Option<pes_runtime::RuntimeHandle>,
    /// Where an email-verification or password-reset message actually goes.
    /// `None` before `with_notifier`, which every non-test caller sets - see
    /// `crate::notify`.
    notifier: Option<crate::notify::NotifierChain>,
    /// Where a runtime IP ban is applied and listed. `None` disables that
    /// page rather than leaving it silently unable to do anything.
    access: Option<Arc<pes_era_fixedbinary::access::AccessPolicy>>,
    /// Who shares a rank on the in-game ranking pages (`[ranking] ties`).
    rank_ties: pes_world::records::RankTies,
    /// The server page's log, process figures and run-time switches.
    ops_view: Option<crate::ops_view::OpsView>,
    observe: Option<(crate::observe::ClientErrorRing, crate::observe::EarlyEnds)>,
    /// PES 2010-2013's Konami ID login cache: what an admin's ban action
    /// revokes, so a banned account's already-issued 24 h login window does
    /// not outlive the ban. `None` runs the panel with no such cache to reach
    /// (no key-value title configured, or a test with no need for one), in
    /// which case a ban still refuses the account everywhere else it is
    /// checked, just not this cache.
    konami_logins: Option<pes_era_keyvalue::konami_login::KonamiLogins>,
    /// Signs `"pow"` captcha challenges. Generated fresh per process, unlike
    /// `config.email.token_secret`: a proof-of-work challenge lives minutes
    /// (see `captcha::POW_TTL_SECS`), so a restart invalidating one in
    /// flight costs a retried page load, not a link stranded in someone's
    /// inbox.
    captcha_secret: Arc<Vec<u8>>,
    /// PES4's matches and launcher tickets. See `crate::web_pes4`.
    pub(crate) pes4_lobby: crate::web_pes4::Pes4Lobby,
    /// What the game World last published for the public stats service.
    /// See `crate::web_public`.
    public_board: crate::web_public::PublicBoard,
    /// The live feed, queue and relay figures, and the team names, for the
    /// public Live and Matches pages. See `crate::live_centre`.
    live_feed: crate::live_centre::LiveFeed,
    team_names: crate::live_centre::TeamNames,
    /// A shutdown an operator scheduled here. See `crate::ops::ShutdownSchedule`.
    shutdown: crate::ops::ShutdownSchedule,
}

/// How often one address may use the panel's expensive or guessable
/// endpoints, and how often one username may fail to log in. In memory and
/// bounded; see `pes_service_gate::limit`.
///
/// Keyed on the TCP peer. Behind a reverse proxy every request shares the
/// proxy's address and these become global limits, which fails safe.
#[derive(Clone)]
struct WebLimits {
    login: RateLimiter<IpAddr>,
    register: RateLimiter<IpAddr>,
    steam: RateLimiter<IpAddr>,
    /// Starting a Steam sign-in and its callback. Separate from `steam`
    /// because one sign-in costs up to three requests (see
    /// [`WebApp::steam_openid_callback`]).
    openid: RateLimiter<IpAddr>,
    download: RateLimiter<IpAddr>,
    /// Requests to Steam made for one account, whatever address asks. The
    /// per-address side is `steam`, which every request that could reach
    /// Steam passes first.
    steam_fetches: RateLimiter<UserId>,
    lockout: LoginLockout,
    /// Shared with PES 2013's auto-registering login. See
    /// [`WebApp::with_account_creation`].
    creation: AccountCreation,
    /// A password-reset request costs this project an email send and costs
    /// an uninvolved address a mail it did not ask for; both are worth
    /// limiting even though a wrong guess here reveals nothing (the response
    /// is the same either way - see [`WebApp::do_forgot_password`]).
    forgot_password: RateLimiter<IpAddr>,
    /// Wrong guesses at a six-digit email code, per account: a million
    /// codes and a few guesses an hour is not a search.
    email_code: RateLimiter<UserId>,
    /// Problem reports per account; a tester files a few, not a stream.
    reports: RateLimiter<UserId>,
}

impl Default for WebLimits {
    /// **Chosen**, all of them. A person using the panel posts a login or a
    /// registration a handful of times in a minute at most, links Steam once
    /// or twice, and downloads each game's zip after a link change. Each burst
    /// covers that with room to spare; the refill is what a script is held to.
    fn default() -> Self {
        Self {
            login: RateLimiter::new(10, 1.0 / 6.0),
            register: RateLimiter::new(5, 1.0 / 12.0),
            steam: RateLimiter::new(5, 1.0 / 12.0),
            openid: RateLimiter::new(10, 1.0 / 6.0),
            download: RateLimiter::new(24, 1.0 / 5.0),
            steam_fetches: RateLimiter::new(5, 1.0 / 60.0),
            lockout: LoginLockout::default(),
            creation: AccountCreation::default(),
            forgot_password: RateLimiter::new(5, 1.0 / 12.0),
            email_code: RateLimiter::new(5, 1.0 / 120.0),
            reports: RateLimiter::new(5, 1.0 / 120.0),
        }
    }
}

impl WebLimits {
    /// The limiter for a route, if it has one.
    fn for_route(&self, method: &str, path: &str) -> Option<&RateLimiter<IpAddr>> {
        match (method, path) {
            ("POST", "/login") => Some(&self.login),
            ("POST", "/register") => Some(&self.register),
            ("POST", "/account/credentials/steam") => Some(&self.steam),
            ("POST", "/account/steam/openid/start")
            | ("POST", "/account/device/confirm")
            | ("GET", OPENID_CALLBACK_PATH) => Some(&self.openid),
            ("GET", p) if p.starts_with("/account/download/") => Some(&self.download),
            ("POST", "/forgot-password") => Some(&self.forgot_password),
            _ => None,
        }
    }
}

/// How long a `profile_code` verification code stays valid.
const STEAM_CODE_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);

impl WebApp {
    #[allow(clippy::too_many_arguments)] // the composition root hands over each collaborator by name
    pub fn new(
        identity: Arc<Mutex<SqliteIdentity>>,
        storage: Option<Arc<Mutex<pes_storage_sqlite::SqliteStorage>>>,
        events: Option<mpsc::Sender<Vec<Event>>>,
        config: Arc<Config>,
        steam_verify: SteamVerifyMode,
        steam_fetcher: Arc<dyn SteamProfileFetcher>,
        steam_openid: Arc<dyn SteamOpenIdVerifier>,
        announcements: crate::web_content::AnnouncementsAdmin,
    ) -> Self {
        Self {
            identity,
            storage,
            events,
            sessions: Arc::new(Mutex::new(HashMap::new())),
            config,
            steam_verify,
            steam_fetcher,
            steam_openid,
            steam_codes: Arc::new(Mutex::new(HashMap::new())),
            announcements,
            limits: WebLimits::default(),
            launcher_limits: Default::default(),
            online: Arc::new(Mutex::new(Vec::new())),
            rooms: Arc::new(Mutex::new(Vec::new())),
            lobbies: Arc::new(Mutex::new(Vec::new())),
            groups: Arc::new(Mutex::new(Default::default())),
            group_sink: None,
            tournaments: None,
            runtime: None,
            notifier: None,
            access: None,
            rank_ties: pes_world::records::RankTies::default(),
            ops_view: None,
            observe: None,
            konami_logins: None,
            captcha_secret: Arc::new({
                let mut buf = vec![0u8; 32];
                getrandom::fill(&mut buf).expect("the operating system has a random source");
                buf
            }),
            pes4_lobby: crate::web_pes4::Pes4Lobby::default(),
            clubs: None,
            public_board: Arc::new(Mutex::new(Vec::new())),
            live_feed: crate::live_centre::LiveFeed::new(),
            team_names: crate::live_centre::TeamNames::default(),
            shutdown: crate::ops::ShutdownSchedule::default(),
            schedule_admin: None,
            pes6_cups_admin: None,
        }
    }

    /// Schedule shutdowns through `schedule`, which the process waits on.
    pub fn with_shutdown_schedule(mut self, schedule: crate::ops::ShutdownSchedule) -> Self {
        self.shutdown = schedule;
        self
    }

    /// Serve the public `/events` page from the operator's schedule and the
    /// records the events keep.
    pub fn with_tournaments(mut self, view: crate::web_events::EventsView) -> Self {
        self.tournaments = Some(view);
        self
    }

    /// Let admins create, edit and delete events, leagues, Matchdays and cups.
    pub fn with_schedule_admin(mut self, admin: crate::web_schedule::ScheduleAdmin) -> Self {
        self.schedule_admin = Some(admin);
        self
    }

    /// Let admins create, edit, open, close and delete the PES 5 and PES 6
    /// Competition menu's cups.
    pub fn with_pes6_cups_admin(mut self, admin: crate::web_pes6_cups::Pes6CupsAdmin) -> Self {
        self.pes6_cups_admin = Some(admin);
        self
    }

    /// Show Master League and myClub clubs on the club pages from `view`.
    pub fn with_clubs(mut self, view: crate::web_clubs::ClubsView) -> Self {
        self.clubs = Some(view);
        self
    }

    /// Serve the public stats service from `board`, which the game runtime
    /// refreshes. See `crate::web_public`.
    pub fn with_public_board(mut self, board: crate::web_public::PublicBoard) -> Self {
        self.public_board = board;
        self
    }

    /// Show the live feed, queue sizes and relay health from `feed`, and
    /// name teams from `names`, on the public pages.
    pub fn with_live_centre(
        mut self,
        feed: crate::live_centre::LiveFeed,
        names: crate::live_centre::TeamNames,
    ) -> Self {
        self.live_feed = feed;
        self.team_names = names;
        self
    }

    /// Count registrations against `creation`, the one every path that
    /// creates an account shares, so its hourly cap covers them all.
    /// Show who is online on the admin page, from `board`.
    pub fn with_online(mut self, board: OnlineBoard) -> Self {
        self.online = board;
        self
    }

    /// Show every lobby's rooms on the admin page, from `board`.
    pub fn with_lobbies(mut self, board: LobbyBoard) -> Self {
        self.lobbies = board;
        self
    }

    /// Show and manage groups from `board`, which the game runtime refreshes.
    pub fn with_groups(mut self, board: GroupBoardShared) -> Self {
        self.groups = board;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_group_sink(mut self, sink: Arc<Mutex<Vec<Command>>>) -> Self {
        self.group_sink = Some(sink);
        self
    }

    pub fn with_rooms(mut self, board: RoomBoard) -> Self {
        self.rooms = board;
        self
    }

    pub fn with_account_creation(mut self, creation: AccountCreation) -> Self {
        self.limits.creation = creation;
        self
    }

    /// Give admin actions a way to reach the live game World: kicking a
    /// connection or account, muting chat, closing a room, ending a match.
    pub fn with_runtime(mut self, runtime: pes_runtime::RuntimeHandle) -> Self {
        self.runtime = Some(runtime);
        self
    }

    /// Where an email-verification or password-reset notification actually
    /// goes. `None` runs every such notification as "no delivery channel
    /// configured" - see `crate::notify`.
    pub fn with_notifier(mut self, notifier: crate::notify::NotifierChain) -> Self {
        self.notifier = Some(notifier);
        self
    }

    /// Give the runtime IP ban page something to read and write.
    /// Give a ban action a way to revoke PES 2010-2013's Konami ID login
    /// cache: without this, an account banned mid-session keeps whatever
    /// window `gameid_auth` already opened for it (see
    /// `pes_era_keyvalue::konami_login`).
    /// Share PES4's match lobby with the pairing service, which in
    /// registered mode pairs only the codes this lobby issued.
    pub(crate) fn with_pes4_lobby(mut self, lobby: crate::web_pes4::Pes4Lobby) -> Self {
        self.pes4_lobby = lobby;
        self
    }

    pub fn with_konami_logins(
        mut self,
        logins: pes_era_keyvalue::konami_login::KonamiLogins,
    ) -> Self {
        self.konami_logins = Some(logins);
        self
    }

    pub fn with_observe(
        mut self,
        errors: crate::observe::ClientErrorRing,
        ends: crate::observe::EarlyEnds,
    ) -> Self {
        self.observe = Some((errors, ends));
        self
    }

    pub fn with_ops_view(mut self, view: crate::ops_view::OpsView) -> Self {
        self.ops_view = Some(view);
        self
    }

    pub fn with_rank_ties(mut self, ties: pes_world::records::RankTies) -> Self {
        self.rank_ties = ties;
        self
    }

    pub fn with_access(mut self, access: Arc<pes_era_fixedbinary::access::AccessPolicy>) -> Self {
        self.access = Some(access);
        self
    }

    fn cookie_token(request: &HttpRequest) -> Option<String> {
        request
            .cookie
            .split(';')
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(name, _)| *name == COOKIE_NAME)
            .map(|(_, value)| value.to_string())
    }

    /// The session this request belongs to, and whether it is new. A new
    /// one is not stored yet; see [`Self::finish_session`].
    fn session_for(&self, request: &HttpRequest) -> (String, Session, bool) {
        if let Some(token) = Self::cookie_token(request) {
            let mut sessions = self.sessions.lock().expect("no panic holds this lock");
            let now = std::time::Instant::now();
            match sessions.get_mut(&token) {
                Some(session) if !session.expired(now) => {
                    session.seen = now;
                    return (token, session.clone(), false);
                }
                Some(_) => {
                    sessions.remove(&token);
                }
                None => {}
            }
        }
        (random_hex(16), Session::anonymous(), true)
    }

    #[cfg(test)]
    fn session_count(&self) -> usize {
        self.sessions
            .lock()
            .expect("no panic holds this lock")
            .len()
    }

    /// Keep what the request did to its session, and say which cookie, if
    /// any, the response must set.
    ///
    /// A session that has just logged in gets a new token and a new CSRF
    /// value, so a token planted in the browser before login (or read off an
    /// anonymous page) is worth nothing afterwards. An existing session is
    /// only ever updated in place: if something removed it meanwhile (a ban,
    /// a logout in another tab) it stays removed.
    fn finish_session(&self, token: String, mut session: Session, fresh: bool) -> Option<String> {
        let mut sessions = self.sessions.lock().expect("no panic holds this lock");
        if std::mem::take(&mut session.signed_in_now) {
            sessions.remove(&token);
            session.csrf = random_hex(16);
            session.started = unix_now();
            let token = random_hex(16);
            return admit(&mut sessions, token.clone(), session, MAX_SESSIONS).then_some(token);
        }
        if fresh {
            if !session.csrf_used.get() {
                return None;
            }
            return admit(&mut sessions, token.clone(), session, MAX_SESSIONS).then_some(token);
        }
        if let Some(slot) = sessions.get_mut(&token) {
            *slot = session;
        }
        None
    }

    fn drop_session(&self, token: &str) {
        self.sessions
            .lock()
            .expect("no panic holds this lock")
            .remove(token);
    }

    /// End every live session signed in as `account`.
    fn drop_sessions_of(&self, account: UserId) {
        self.sessions
            .lock()
            .expect("no panic holds this lock")
            .retain(|_, s| s.account != Some(account));
    }

    /// The attributes every session cookie carries.
    fn cookie_attributes(&self) -> &'static str {
        if self.config.web.secure_cookie {
            "HttpOnly; SameSite=Strict; Path=/; Secure"
        } else {
            "HttpOnly; SameSite=Strict; Path=/"
        }
    }

    pub(crate) fn csrf_ok(session: &Session, fields: &HashMap<String, String>) -> bool {
        fields.get("csrf").map(String::as_str) == Some(session.csrf.as_str())
    }

    /// Answer one request. See the module doc for why this is pure.
    pub fn route(&self, request: &HttpRequest) -> HttpResponse {
        let path = request.path.trim_end_matches('/');
        let path = if path.is_empty() { "/" } else { path };
        nav::set_path(path);
        nav::set_hidden(&self.config.disabled_titles);
        nav::set_brand(
            &self.config.server_name,
            &self.config.web.brand_font_css,
            &self.config.web.brand_font_family,
            &self.config.web.brand_font_credit,
        );
        if request.method == "GET" {
            if let Some(code) = path
                .strip_prefix("/static/flags/")
                .and_then(|n| n.strip_suffix(".svg"))
            {
                return flags::flag_response(code);
            }
        }
        // The address every per-request limit below is keyed on. Behind a
        // configured reverse proxy this is the proxy's `X-Forwarded-For`,
        // never a header from a connection that did not come from one of
        // `trusted_proxies` - see `web_security::effective_peer`.
        let peer = crate::web_security::effective_peer(
            request.peer,
            request.forwarded_for,
            &self.config.web.trusted_proxy_addrs(),
        );
        // Before the session is looked up, so a refused request costs no
        // session and no database work.
        if let (Some(limiter), Some(ip)) = (self.limits.for_route(&request.method, path), peer) {
            if !limiter.check(&ip) {
                return HttpResponse::text(
                    429,
                    "Too many requests from this address; wait a minute and try again\n",
                )
                .with_header("Retry-After", "60");
            }
        }
        // The registration endpoints a client's hook calls: JSON, no session.
        if let Some(reply) = self.launcher_route(request, path, peer) {
            return reply;
        }
        // The game's own in-game browser opens these, not a real browser: it
        // presents no cookie jar and has no session to keep, so this skips
        // the session lookup entirely rather than answering with a
        // `Set-Cookie` header a machine-generated request has no use for.
        // Whether an unexpected header is what a 2006-era client's own HTTP
        // parser trips on is not established without a live client; excluding
        // it here removes one plausible cause without waiting on one.
        // POST as well: what the in-game browser sends is not established,
        // and a page served either way costs nothing.
        // PES5 puts its pages under `/pes5ec/` (READ: the string at
        // `0xb18070` in `pes5.exe`, between the host and `ranking/...`).
        // PES5's player page sits beside its ranking pages (READ: the request
        // table at `0xb18104` names `pinfo/send_player_info.html`).
        if matches!(request.method.as_str(), "GET" | "POST")
            && path == crate::rank_pages::PES5_PLAYER_INFO_PATH
        {
            let query = form_fields(request.body.trim_end_matches(['\r', '\n']));
            tracing::info!(page = %path, body = ?request.body.trim_end(), "ranking page requested");
            return match self.storage.as_ref() {
                Some(s) => HttpResponse::text(
                    200,
                    crate::rank_pages::pes5_player_info(
                        &s.lock().expect("no panic holds this lock"),
                        &query,
                    ),
                ),
                None => HttpResponse::text(404, "Not found\n"),
            };
        }
        let rank_path = path
            .strip_prefix(crate::rank_pages::PES5_PREFIX)
            .unwrap_or(path);
        if matches!(request.method.as_str(), "GET" | "POST")
            && rank_path.starts_with(crate::rank_pages::PREFIX.trim_end_matches('/'))
        {
            let name = &rank_path[crate::rank_pages::PREFIX.trim_end_matches('/').len()..]
                .trim_start_matches('/');
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            // The client's own POST body, `key=value&key=value` with no
            // trailing `\r\n` stripped yet - observed in the client's image as
            // e.g. `type=%d&division=%d&from=%d&records=%d&pid=%d&flag=%d`
            // for the player ranking page (`tools/ghidra`, FUN_00ace830 at
            // 0xace830 and its five siblings, all built by the shared sprintf
            // wrapper at 0xace7d0). `form_fields` already tolerates the plain
            // `key=value` shape a GET's query string or this POST body uses.
            let query = form_fields(request.body.trim_end_matches(['\r', '\n']));
            // Logged so a run with a real client shows what its type, division,
            // from, records, pid and flag actually are: the client's argument
            // meanings are not all read from its code.
            tracing::info!(page = %name, body = ?request.body.trim_end(), "ranking page requested");
            return match self.storage.as_ref().and_then(|s| {
                crate::rank_pages::page_ranked(
                    &s.lock().expect("no panic holds this lock"),
                    name,
                    &query,
                    now,
                    self.rank_ties,
                )
            }) {
                Some(body) => HttpResponse::text(200, body),
                None => HttpResponse::text(404, "Not found\n"),
            };
        }

        if request.method == "GET" && matches!(path, "/favicon.svg" | "/favicon.ico") {
            return nav::favicon(path);
        }
        // The credits page is public whether or not the stats service is on.
        if request.method == "GET" && path == "/credits" {
            return crate::web_public::credits_page();
        }
        // So are the site's own text pages: the Info menu links them for every
        // visitor, stats or not.
        if !self.config.web.public_stats
            && request.method == "GET"
            && matches!(path, "/rules" | "/faq" | "/support")
        {
            let ctx = crate::web_public::PublicCtx {
                feed: &self.live_feed,
                teams: &self.team_names,
                config: &self.config,
                clubs: self.clubs.as_ref(),
            };
            if let Some(response) = crate::web_public::page(
                request,
                path,
                &self.public_board,
                self.storage.as_ref(),
                Some(&self.announcements),
                &ctx,
            ) {
                return response;
            }
        }

        // The public stats service, answered before any session exists, so
        // it costs none and sets no cookie. See `crate::web_public`.
        if self.config.web.public_stats {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let ctx = crate::web_public::PublicCtx {
                feed: &self.live_feed,
                teams: &self.team_names,
                config: &self.config,
                clubs: self.clubs.as_ref(),
            };
            if let (Some(view), "GET", "/events") =
                (&self.tournaments, request.method.as_str(), path)
            {
                return crate::web_events::page(view, now);
            }
            if let Some(response) = crate::web_public::route(
                request,
                path,
                &self.public_board,
                self.storage.as_ref(),
                now,
                &ctx,
            ) {
                return response;
            }
            if let Some(response) = crate::web_public::page(
                request,
                path,
                &self.public_board,
                self.storage.as_ref(),
                Some(&self.announcements),
                &ctx,
            ) {
                return response;
            }
        }

        // The PES4 launcher's view of one account's seat: a script, like the
        // in-game browser above, with no cookie jar and no session to keep.
        if request.method == "GET" && self.pes4_enabled() {
            if let Some(ticket) = path.strip_prefix("/pes4/seat/") {
                return self.pes4_seat(ticket);
            }
        }

        let (token, mut session, fresh) = self.session_for(request);
        session.register_link =
            self.config.web.registration_mode() != crate::config::RegistrationMode::Closed;
        session.nav = nav::Ctx {
            path: path.to_string(),
            public: self.config.web.public_stats,
        };
        if session.from.is_empty() {
            session.from = peer.map(|ip| ip.to_string()).unwrap_or_default();
        }
        let fields = form_fields(&request.body);

        let response = match (request.method.as_str(), path) {
            ("GET", "/") => HttpResponse::redirect(if session.account.is_some() {
                "/account"
            } else {
                "/login"
            }),
            ("GET", "/register") => {
                let invite = form_fields(&request.query)
                    .get("invite")
                    .cloned()
                    .unwrap_or_default();
                self.register_form_with(&session, None, &invite)
            }
            ("POST", "/register") => self.do_register(&mut session, &fields, peer),
            ("GET", "/login") => {
                let flash = session.flash.take();
                self.login_form(&session, flash.as_deref())
            }
            ("POST", "/login") => self.do_login(&mut session, &fields),
            ("POST", "/logout") => {
                // Checked like any other form, or a page on another site could
                // log a player out.
                if !Self::csrf_ok(&session, &fields) {
                    return HttpResponse::text(403, "Bad request\n");
                }
                self.drop_session(&token);
                return HttpResponse::redirect("/login").with_header(
                    "Set-Cookie",
                    format!("{COOKIE_NAME}=; Max-Age=0; {}", self.cookie_attributes()),
                );
            }
            ("GET", "/dashboard") => self.dashboard_page(&session),
            ("GET", "/account/settings") => {
                let flash = session.flash.take();
                self.settings_page(&session, &token, flash.as_deref())
            }
            ("POST", "/account/settings/profile") => self.save_profile(&session, &token, &fields),
            ("POST", "/account/settings/country") => self.save_country(&session, &fields),
            ("POST", "/account/sessions/end") => self.end_sessions(&session, &token, &fields),
            ("GET", "/account") => {
                let flash = session.flash.take();
                self.account_page(&session, flash.as_deref(), &request.query)
            }
            ("POST", "/account/password") => self.change_password(&session, &fields),
            ("POST", "/account/deactivate") => {
                let Ok(account) = self.require_login(&session) else {
                    return HttpResponse::redirect("/login");
                };
                if !Self::csrf_ok(&session, &fields) {
                    return HttpResponse::text(403, "Bad request\n");
                }
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_deactivated(account, true);
                self.drop_session(&token);
                return HttpResponse::redirect("/login").with_header(
                    "Set-Cookie",
                    format!("{COOKIE_NAME}=; Max-Age=0; {}", self.cookie_attributes()),
                );
            }
            ("POST", "/account/game-password/regenerate") => {
                self.regenerate_game_password(&session, &fields)
            }
            ("POST", "/account/email") => self.set_email(&session, &fields),
            ("POST", "/account/email/resend") => self.resend_verification_email(&session, &fields),
            ("POST", "/account/email/code") => self.confirm_email_code(&session, &fields),
            ("POST", "/account/email/announcements") => self.set_announcements(&session, &fields),
            ("GET", "/verify-email") => self.verify_email(&request.query),
            ("GET", "/forgot-password") => self.forgot_password_form(&session, None),
            ("POST", "/forgot-password") => self.do_forgot_password(&session, &fields),
            ("GET", "/reset-password") => self.reset_password_form(&session, &request.query, None),
            ("POST", "/reset-password") => self.do_reset_password(&session, &fields),
            ("POST", "/account/credentials/cdkey") => {
                let chosen = fields.get("game").map(String::as_str).unwrap_or("");
                match self.config.cd_keys.iter().find(|g| g.game == chosen) {
                    Some(game) => self.link_cd_key(&session, &fields, game),
                    None => self.account_page(&session, Some("choose a game"), ""),
                }
            }
            ("POST", path) if self.cd_key_entry(path).is_some() => self.link_cd_key(
                &session,
                &fields,
                self.cd_key_entry(path).expect("checked by the guard"),
            ),
            ("POST", path)
                if path
                    .strip_suffix("/unlink")
                    .is_some_and(|p| self.cd_key_entry(p).is_some()) =>
            {
                let game = self
                    .cd_key_entry(path.strip_suffix("/unlink").expect("checked by the guard"))
                    .expect("checked by the guard");
                self.unlink_cd_key(&session, &fields, game)
            }
            ("POST", "/account/credentials/steam") => self.link_steam(&session, &fields),
            ("POST", "/account/credentials/steam/unlink") => self.unlink_steam(&session, &fields),
            ("POST", "/account/credentials/pes2008-cdkey/unlink") => {
                self.unlink_pes2008_key(&session, &fields)
            }
            ("POST", "/account/game-files-secret/reset") => {
                self.reset_game_files_secret(&session, &fields)
            }
            ("POST", "/account/pes2008-token/reset") => self.reset_pes2008_token(&session, &fields),
            ("POST", "/account/pes6-key/reset") => self.reset_pes6_key(&session, &fields),
            ("POST", "/account/steam/openid/start") => {
                self.steam_openid_start(&mut session, &fields)
            }
            ("GET", OPENID_CALLBACK_PATH) => {
                self.steam_openid_callback(&mut session, request, fresh)
            }
            ("GET", "/account/device") => self.device_page(&session, &request.query),
            ("POST", "/account/device/confirm") => self.device_confirm(&mut session, &fields),
            ("POST", "/account/keys/revoke") => self.revoke_launcher_key(&session, &fields),
            ("POST", "/account/keys/reset") => self.reset_launcher_keys(&session, &fields),
            ("GET", p) if p.starts_with("/account/download/") => {
                self.download_game_files(&session, &p["/account/download/".len()..])
            }
            ("GET", "/admin") => self.admin_page(&session, &request.query),
            ("GET", "/admin/config") => self.download_server_config(&session),
            ("GET", "/admin/accounts/new") => self.admin_account_new(&session),
            ("POST", "/admin/accounts/create") => self.admin_account_create(&session, &fields),
            ("GET", p) if p.starts_with("/admin/accounts/") => {
                self.admin_account_page(&session, id_from_path(p, "/admin/accounts/"))
            }
            ("POST", p) if p.starts_with("/admin/accounts/") => {
                self.admin_account_action(&session, &fields, p)
            }
            ("GET", "/admin/announcements") => self.admin_announcements_page(&session),
            ("GET", "/admin/site") => self.admin_site_page(&session, &request.query),
            ("POST", "/admin/site") => self.admin_site_save(&session, &fields),
            ("POST", "/admin/announcements/notice") => self.admin_set_notice(&session, &fields),
            ("POST", "/admin/announcements/lobby") => self.admin_set_lobby(&session, &fields),
            ("POST", "/admin/announcements/news") => self.admin_add_news(&session, &fields),
            ("POST", p) if p.starts_with("/admin/announcements/news/") => {
                self.admin_news_action(&session, &fields, p)
            }
            ("POST", "/admin/online/kick") => self.admin_kick(&session, &fields),
            ("POST", "/admin/online/mute") => self.admin_mute(&session, &fields),
            ("POST", "/admin/online/unmute") => self.admin_unmute(&session, &fields),
            ("GET", "/admin/rooms") => self.admin_rooms_page(&session, &request.query),
            ("POST", "/admin/rooms/close") => self.admin_close_room(&session, &fields),
            ("POST", "/admin/competitions") => self.admin_competition(&session, &fields),
            ("POST", "/admin/broadcast") => self.admin_broadcast(&session, &fields),
            ("POST", "/admin/mail") => self.admin_mail(&session, &fields),
            ("POST", "/admin/mass-email") => self.admin_mass_email(&session, &fields),
            ("POST", "/admin/shutdown") => self.admin_schedule_shutdown(&session, &fields),
            ("POST", "/admin/shutdown/cancel") => self.admin_cancel_shutdown(&session, &fields),
            ("POST", "/admin/rooms/end-match") => self.admin_end_match(&session, &fields),
            ("GET", "/admin/competition-reports") => {
                self.admin_competition_reports_page(&session, &request.query)
            }
            ("GET", "/admin/matches") => self.admin_matches_page(&session, &request.query),
            ("GET", "/admin/matches/edit") => self.admin_match_edit_page(&session, &request.query),
            ("POST", "/admin/matches/edit") => self.admin_edit_match(&session, &fields),
            ("GET", "/admin/chat") => self.admin_chat_page(&session, &request.query),
            ("GET", "/admin/ipbans") => self.admin_ipbans_page(&session),
            ("GET", "/admin/logins") => self.admin_logins_page(&session, &request.query),
            ("GET", "/admin/server") => {
                let flash = session.flash.take();
                self.admin_server_page(&session, &request.query, flash.as_deref())
            }
            ("GET", "/admin/lobbies") => self.admin_lobbies_page(&session),
            ("POST", "/admin/lobbies") => self.admin_edit_lobbies(&session, &fields),
            ("POST", "/admin/settings/server-name") => {
                self.admin_set_server_name(&session, &fields)
            }
            ("POST", "/admin/server/switch") => self.admin_server_switch(&session, &fields),
            ("POST", "/admin/server/address") => self.admin_requery_address(&mut session, &fields),
            ("POST", "/admin/ipbans/add") => self.admin_ipban_add(&session, &fields),
            ("POST", "/admin/ipbans/remove") => self.admin_ipban_remove(&session, &fields),
            ("POST", "/admin/ipbans/unpin") => self.admin_unpin(&session, &fields),
            ("POST", "/admin/settings/max-users") => self.admin_set_max_users(&session, &fields),
            ("POST", "/admin/settings/maintenance") => {
                self.admin_set_maintenance(&session, &fields)
            }
            ("GET", "/club") => self.club_page(&session, &request.query),
            ("GET", "/friends") => self.friends_page(&session),
            ("GET", "/admin/clubs") => self.admin_clubs_page(&session, &request.query),
            ("GET", p) if p.starts_with("/admin/clubs/") => {
                self.admin_club_page(&session, p, &request.query)
            }
            ("POST", p) if p.starts_with("/admin/clubs/") => {
                self.admin_club_action(&session, &fields, p)
            }
            ("GET", "/admin/myclub") => self.admin_myclub_page(&session, &request.query),
            ("POST", p) if p.starts_with("/admin/myclub/") => {
                self.admin_myclub_post(&session, &fields, p)
            }
            ("GET", "/admin/divisions") => self.admin_divisions_page(&session, &request.query),
            ("POST", "/admin/divisions/set") => self.admin_divisions_set(&session, &fields),
            ("GET", "/admin/events") => self.admin_events_page(&session, &request.query),
            ("GET", "/admin/events/edit") => self.admin_event_edit_page(&session, &request.query),
            ("POST", "/admin/events/save") => self.admin_event_save(&session, &fields),
            ("POST", "/admin/events/delete") => self.admin_event_delete(&session, &fields),
            ("GET", "/groups") => self.groups_page(&session),
            ("POST", p) if p.starts_with("/groups/") => self.groups_post(&session, &fields, p),
            ("GET", "/admin/groups") => self.admin_groups_page(&session, &request.query),
            ("POST", p) if p.starts_with("/admin/groups/") => {
                self.admin_groups_post(&session, &fields, p)
            }
            ("GET", "/admin/pes6-cups") => self.admin_pes6_cups_page(&session),
            ("GET", "/admin/pes6-cups/edit") => {
                self.admin_pes6_cup_edit_page(&session, &request.query)
            }
            ("POST", "/admin/pes6-cups/save") => self.admin_pes6_cup_save(&session, &fields),
            ("POST", p) if p.starts_with("/admin/pes6-cups/") => {
                self.admin_pes6_cup_action(&session, &fields, p)
            }
            ("GET", "/admin/cups") => self.admin_cups_page(&session, &request.query),
            ("POST", p) if p.starts_with("/admin/cups/") => {
                self.admin_cup_action(&session, &fields, p)
            }
            ("GET", "/admin/audit") => self.admin_audit_page(&session, &request.query),
            ("GET", "/admin/errors") => self.admin_errors_page(&session, &request.query),
            ("GET", "/account/report") => self.report_page(&session),
            ("POST", "/account/report") => self.report_submit(&session, &fields),
            ("GET", "/admin/reports") => self.admin_reports_page(&session, &request.query),
            ("POST", "/admin/reports/resolve") => self.admin_reports_resolve(&session, &fields),
            ("GET", "/admin/invites") => self.admin_invites_page(&session),
            ("POST", "/admin/invites/create") => self.admin_invites_create(&session, &fields),
            ("POST", "/admin/invites/delete") => self.admin_invites_delete(&session, &fields),
            ("GET", "/play") => self.play_page(&session),
            ("GET", "/pes4") if self.pes4_enabled() => {
                let flash = session.flash.take();
                self.pes4_page(&session, flash.as_deref())
            }
            ("POST", "/pes4/host") if self.pes4_enabled() => {
                self.pes4_action(&mut session, &fields, "host")
            }
            ("POST", "/pes4/join") if self.pes4_enabled() => {
                self.pes4_action(&mut session, &fields, "join")
            }
            ("POST", "/pes4/leave") if self.pes4_enabled() => {
                self.pes4_action(&mut session, &fields, "leave")
            }
            _ => HttpResponse::text(404, "Not found\n"),
        };

        // The panel's pages carry a session, so they are never framed by
        // another site and never sniffed into a script type.
        let response = response
            .with_header("X-Frame-Options", "DENY")
            .with_header("X-Content-Type-Options", "nosniff")
            .with_header("Referrer-Policy", "same-origin");
        match self.finish_session(token, session, fresh) {
            Some(token) => response.with_header(
                "Set-Cookie",
                format!("{COOKIE_NAME}={token}; {}", self.cookie_attributes()),
            ),
            None => response,
        }
    }
}

/// Seconds since the Unix epoch as `YYYY-MM-DD HH:MM:SS UTC`, for the admin
/// logs. Days to a civil date by the usual proleptic Gregorian arithmetic, so
/// the panel needs no date library.
pub(crate) fn utc_time(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        rem / 3_600,
        rem % 3_600 / 60,
        rem % 60
    )
}

/// A PES5/PES6-family CD key as the game holds it: trimmed, dashes and spaces
/// removed, upper case, exactly 20 of `A-Z0-9` (observed: a real PES6 login
/// carries the 20-character key without dashes). `None` for anything else.
pub(crate) fn normalise_cd_key(typed: &str) -> Option<String> {
    let key: String = typed
        .trim()
        .chars()
        .filter(|c| *c != '-' && *c != ' ')
        .collect::<String>()
        .to_ascii_uppercase();
    (key.len() == 20
        && key
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
    .then_some(key)
}

/// Seconds played as hours and minutes, `H:MM`.
fn format_play_time(secs: u32) -> String {
    format!("{}:{:02}", secs / 3600, secs % 3600 / 60)
}

/// The numeric id trailing `prefix` in a path, e.g. `id_from_path("/admin/accounts/7/ban", "/admin/accounts/")` is `7`.
pub(crate) fn id_from_path(path: &str, prefix: &str) -> Option<u32> {
    path.strip_prefix(prefix)?.split('/').next()?.parse().ok()
}

// --- Page chrome -------------------------------------------------------

/// Wrap `body` in the page shell every route shares: a header naming the
/// site and the signed-in nav, a centered content column, and the CSS every
/// card and form on the panel relies on.
pub(crate) fn page(title: &str, session: &Session, flash: Option<&str>, body: &str) -> String {
    let nav = if session.account.is_some() {
        nav::top_bar(session, &session.nav)
    } else {
        let register = if session.register_link {
            "<a href=\"/register\">Register</a>"
        } else {
            ""
        };
        format!("<nav><a href=\"/login\">Log in</a>{register}</nav>")
    };
    let flash = flash
        .map(|f| format!("<p class=\"flash\">{}</p>", esc(&sentence(f))))
        .unwrap_or_default();
    let sidebar = nav::admin_sidebar(session, &session.nav);
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <title>{title} - {site}</title>{brand_head}<style>{CSS}{NAV_CSS}{UI_CSS}</style></head><body{body_class}>\
         <header><div class=\"header-inner\">{brand}\
         {nav}</div></header>{strip}\
         {open}<main>{head}{flash}{tidy}</main>{close}{footer}\
         <script>{COPY_SCRIPT}</script>{picker}</body></html>",
        picker = if body.contains("data-picker") { format!("<script>{}</script>", ui::PICKER_SCRIPT) } else { String::new() },
        footer = "",
        tidy = ui::tidy(body, title),
        head = ui::page_header(title, "", &ui::take_header_action()),
        title = esc(title),
        site = nav::brand_name(),
        brand_head = nav::brand_head(),
        brand = nav::brand_link(),
        body_class = if session.admin && session.nav.path.starts_with("/admin") {
            " class=\"wide\""
        } else {
            ""
        },
        strip = nav::section_strip(session, &session.nav),
        open = sidebar.as_ref().map(|s| format!("<div class=\"admin-layout\">{s}")).unwrap_or_default(),
        close = if sidebar.is_some() { "</div>" } else { "" },
    )
}

/// Wires up every `[data-copy]` button on the page: clicking one copies the
/// text of the element its `data-copy` names (an `<input>`'s value, or an
/// element's text) to the clipboard. One listener for the whole document
/// rather than one per button, since buttons are rendered into the page
/// after this script would otherwise have looked for them.
const COPY_SCRIPT: &str = "
document.addEventListener('click', function (e) {
  var btn = e.target.closest('[data-copy]');
  if (!btn) return;
  var el = document.getElementById(btn.getAttribute('data-copy'));
  if (!el) return;
  var text = 'value' in el ? el.value : el.textContent;
  navigator.clipboard.writeText(text).then(function () {
    var label = btn.textContent;
    btn.textContent = 'Copied';
    setTimeout(function () { btn.textContent = label; }, 1200);
  });
});
";

/// The panel's whole stylesheet, for the public pages to share.
pub(crate) fn shared_css() -> String {
    format!("{CSS}{NAV_CSS}{UI_CSS}")
}

const NAV_CSS: &str = nav::CSS;
const UI_CSS: &str = ui::CSS;

const CSS: &str = "
:root {
  --bg: #f4f7fb; --surface: #ffffff; --text: #17202e; --muted: #5a6678;
  --border: #dfe5ee; --header-bg: #0b1530; --header-text: #c9d6f2;
  --accent: #2563eb; --accent-hover: #1d4fd1; --accent-text: #ffffff; --accent-2: #12b886; --ok: #0f9d70; --error: #c4233a;
  --flash-bg: #fff3cd; --flash-text: #664d03; --code-bg: #eef2f8;
  --input-bg: #ffffff; --input-border: #c6cfdd; --shadow: 0 1px 2px rgba(15,30,60,0.05), 0 6px 18px rgba(15,30,60,0.07);
  --shadow-lift: 0 12px 30px rgba(15,30,60,0.14); --card-radius: 0.75rem;
  --tap: 2.75rem;
}
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #0c1118; --surface: #131b26; --text: #e6ebf3; --muted: #9aa7ba;
    --border: #243042; --header-bg: #080d18; --header-text: #a9b9d6;
    --accent: #6ea0ff; --accent-hover: #8bb4ff; --accent-text: #0a1220; --accent-2: #3fd7a5; --ok: #3fd7a5; --error: #ff7b8f;
    --flash-bg: #3a3110; --flash-text: #f5deb3; --code-bg: #182231;
    --input-bg: #17212e; --input-border: #2f3d52; --shadow: 0 1px 2px rgba(0,0,0,0.4), 0 6px 18px rgba(0,0,0,0.3);
    --shadow-lift: 0 12px 30px rgba(0,0,0,0.5);
  }
}
* { box-sizing: border-box; }
html { -webkit-text-size-adjust: 100%; }
body { font-family: system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif; font-size: 1rem; line-height: 1.55; margin: 0; color: var(--text); background: var(--bg); }
.ic { width: 1em; height: 1em; vertical-align: -0.125em; flex: none; }
.flag { width: 20px; height: 15px; vertical-align: -2px; border-radius: 2px; box-shadow: 0 0 0 1px rgba(127,127,127,0.3); object-fit: cover; }
header { background: var(--header-bg); position: sticky; top: 0; z-index: 20; }
.header-inner {
  max-width: 90rem; margin: 0 auto; padding: 0.5rem 1.5rem; min-height: 3.75rem; box-sizing: border-box;
  display: flex; align-items: center; align-content: center; justify-content: space-between; flex-wrap: wrap; gap: 0.25rem 1rem;
}
.brand { color: white; text-decoration: none; font-weight: 700; font-size: 1.15rem; display: inline-flex; align-items: center; gap: 0.65rem; min-height: var(--tap); }
header .brand, header .brand:visited, header .brand:hover, header .brand:focus { color: white; text-decoration: none; }
.mark { display: inline-flex; align-items: center; justify-content: center; width: 2.1rem; height: 2.1rem; border-radius: 0.55rem; background: var(--accent); color: #fff; font-size: 1.05rem; }
header nav { display: flex; align-items: center; gap: 0.25rem; flex-wrap: wrap; }
header nav a, header nav .link { color: var(--header-text); text-decoration: none; font-size: 0.95rem; display: inline-flex; align-items: center; gap: 0.5rem;
  min-height: var(--tap); padding: 0 0.85rem; border-radius: 0.5rem; }
header nav a:hover, header nav .link:hover { color: white; background: rgba(255,255,255,0.08); text-decoration: none; }
header nav form { margin: 0; }
header nav .link { background: none; border: none; font: inherit; font-size: 0.95rem; cursor: pointer; margin: 0; }
main { max-width: 90rem; margin: 2rem auto 4rem; padding: 0 1.5rem; }
h1 { font-size: 1.85rem; line-height: 1.2; font-weight: 700; letter-spacing: -0.015em; margin: 0 0 1.5rem; }
h2 { font-size: 1.15rem; font-weight: 650; margin: 0 0 1rem; display: flex; align-items: center; gap: 0.6rem; }
h3 { font-size: 1rem; font-weight: 650; margin: 0 0 0.75rem; }
.page-head { display: flex; align-items: flex-start; justify-content: space-between; gap: 1rem; flex-wrap: wrap; margin-bottom: 1.5rem; }
.page-head h1 { margin: 0; }
.page-head .lede { margin: 0.35rem 0 0; }
.page-actions { display: flex; gap: 0.5rem; flex-wrap: wrap; }
.card { background: var(--surface); border: 1px solid var(--border); border-radius: 0.75rem;
        padding: 1.5rem; margin-bottom: 1.5rem; box-shadow: var(--shadow); overflow-x: auto; }
.card:hover { border-color: var(--input-border); }
.av { width: 24px; height: 24px; vertical-align: middle; margin-right: 6px; border-radius: 3px; background: var(--border); }
.card h3:not(:first-child) { margin-top: 1.5rem; }
.card-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(18rem, 1fr)); gap: 1.5rem; margin-bottom: 1.5rem; }
.card-grid .card { margin-bottom: 0; }
form { margin: 0 0 1rem; }
form:last-child { margin-bottom: 0; }
label { display: block; margin-top: 1rem; font-size: 0.9rem; font-weight: 550; }
label:first-child { margin-top: 0; }
input[type=text], input[type=password], input[type=email], input[type=number], input[type=search], textarea, select {
  width: 100%; min-height: var(--tap); padding: 0.6rem 0.8rem; margin-top: 0.35rem; font: inherit; font-weight: 400;
  background: var(--input-bg); color: var(--text); border: 1px solid var(--input-border); border-radius: 0.5rem;
}
textarea { min-height: 6rem; }
input[type=checkbox] { width: 1.15rem; height: 1.15rem; margin-right: 0.5rem; vertical-align: -0.2rem; accent-color: var(--accent); }
.card form:not(.inline):not(.filter):not(.push):not(.form-row) { max-width: 40rem; }
.card form + form { margin-top: 1rem; }
button {
  margin-top: 1rem; min-height: var(--tap); padding: 0.55rem 1.1rem; cursor: pointer; border-radius: 0.5rem;
  border: 1px solid var(--input-border); background: var(--surface); color: var(--text); font: inherit; font-weight: 500;
  display: inline-flex; align-items: center; justify-content: center; gap: 0.5rem;
}
button:hover { border-color: var(--accent); }
.download-era { margin-top: 1rem; }
.era-label { display: block; color: var(--muted); font-size: 0.8rem; text-transform: uppercase; letter-spacing: 0.05em; margin-bottom: 0.5rem; }
.download-row { display: flex; flex-wrap: wrap; gap: 0.75rem; }
.dl-item { display: block; position: relative; }
.button.disabled { background: transparent; color: var(--muted); border: 1px dashed var(--muted); opacity: 0.5; cursor: not-allowed; box-shadow: none; }
.button.disabled:hover { background: transparent; color: var(--muted); }
.button.disabled .ic { font-size: 0.85em; }
.button.disabled:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; opacity: 0.8; }
.button.disabled[data-tip]::after { content: attr(data-tip); position: absolute; left: 0; bottom: calc(100% + 0.4rem); z-index: 15; width: max-content; max-width: 16rem;
  background: var(--text); color: var(--bg); padding: 0.35rem 0.6rem; border-radius: 0.4rem; font-size: 0.8rem; font-weight: 500; opacity: 0; pointer-events: none; transition: opacity 0.12s; }
.button.disabled:hover::after, .button.disabled:focus-visible::after { opacity: 1; }
.dl-item .button.disabled { position: relative; }
#cdkeys, #steam { scroll-margin-top: 5rem; }
.locked-table { width: 100%; border-collapse: collapse; font-size: 0.85rem; }
.locked-table th, .locked-table td { text-align: left; padding: 0.4rem 0.5rem; border-top: 1px solid var(--border); vertical-align: top; }
.locked-table td { white-space: nowrap; }
.locked-table td.key { white-space: normal; }
.locked-table td.key code { overflow-wrap: break-word; }
.table-wrap { overflow-x: auto; }
footer { margin: 2rem 0 1rem; font-size: 0.85rem; }
footer:empty { display: none; }
.button-row { display: flex; gap: 0.75rem; flex-wrap: wrap; }
.button-row button { flex: none; }
table { border-collapse: collapse; width: 100%; margin-top: 0.75rem; }
td, th { text-align: left; padding: 0.75rem 1rem; border-bottom: 1px solid var(--border); font-size: 0.92rem; vertical-align: middle; }
td button, td form { margin: 0; }
td button { min-height: 2.25rem; padding: 0.3rem 0.8rem; }
th { font-size: 0.75rem; text-transform: uppercase; letter-spacing: 0.05em; }
tbody tr:hover, table tr:hover td { background: rgba(127,127,127,0.06); }
.flash { background: var(--flash-bg); color: var(--flash-text); padding: 0.85rem 1.1rem;
         border-radius: 0.6rem; margin-bottom: 1.5rem; }
.button {
  display: inline-flex; align-items: center; gap: 0.5rem; min-height: var(--tap); background: var(--accent); color: var(--accent-text); padding: 0.55rem 1.2rem;
  border-radius: 0.5rem; text-decoration: none; font-weight: 600; border: none;
}
.button:hover { background: var(--accent-hover); text-decoration: none; }
.error { color: var(--error); }
.muted { color: var(--muted); font-size: 0.88rem; }
code { background: var(--code-bg); padding: 0.15rem 0.4rem; border-radius: 0.3rem; font-size: 0.9em; }
.field { display: flex; gap: 0.5rem; align-items: center; margin-top: 0.35rem; }
.field input[readonly] {
  font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; background: var(--code-bg); margin-top: 0;
}
.field button { margin-top: 0; font-size: 0.85rem; white-space: nowrap; }
.mono { font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 0.92rem; }
.steps { counter-reset: step; }
.step { counter-increment: step; margin-bottom: 0.5rem; }
.step > h2::before {
  content: counter(step); display: inline-flex; align-items: center; justify-content: center;
  width: 1.8rem; height: 1.8rem; border-radius: 50%;
  background: var(--accent); color: var(--accent-text); font-size: 0.85rem;
}
.card > h3 + p.muted { margin-top: -0.4rem; }
.card > p:first-child { margin-top: 0; }
.card > p:last-child { margin-bottom: 0; }
.row { display: flex; flex-wrap: wrap; align-items: center; gap: 0.5rem 1rem; padding: 0.75rem 0; min-height: var(--tap); }
.row + .row { border-top: 1px solid var(--border); }
.row-label { min-width: 8rem; font-weight: 600; }
.key-list { width: 100%; }
.key-list td, .key-list th { vertical-align: middle; }
.key-list td.key-action { text-align: right; white-space: nowrap; }
.sr-only { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
fieldset.add-key { margin: 1.25rem 0 0.5rem; padding: 0.5rem 1rem 1rem; border: 1px solid var(--border); border-radius: 0.6rem; background: var(--surface); color: var(--text); min-width: 0; }
fieldset.add-key legend { padding: 0 0.5rem; font-weight: 600; color: var(--text); }
fieldset.add-key .muted { margin: 0.75rem 0 0; }
@media (max-width: 40rem) {
  .key-list thead { display: none; }
  .key-list, .key-list tbody, .key-list tr, .key-list td { display: block; width: 100%; box-sizing: border-box; }
  .key-list tr { padding: 0.6rem 0; border-top: 1px solid var(--border); }
  .key-list tr:first-child { border-top: 0; }
  .key-list td { border: 0; padding: 0.15rem 0; }
  .key-list td[data-label]::before { content: attr(data-label) ': '; color: var(--muted); }
  .key-list td.key-action { text-align: left; padding-top: 0.4rem; }
  fieldset.add-key .form-row { flex-direction: column; align-items: stretch; }
  fieldset.add-key .form-row label { flex: 0 0 auto; }
  fieldset.add-key .form-row button { width: 100%; }
}
.push { margin: 0 0 0 auto; }
.inline { display: flex; gap: 0.5rem; flex: 1; margin: 0; min-width: 14rem; }
.inline input[type=text] { margin-top: 0; flex: 1; }
.inline button, .row button { margin-top: 0; }
details { margin: 0.75rem 0; }
details:not(.card):not(.push) { background: var(--surface); border: 1px solid var(--border); border-radius: 0.6rem; }
details > summary { list-style: none; display: flex; align-items: center; gap: 0.6rem; box-sizing: border-box; width: 100%; min-height: var(--tap);
  padding: 0.5rem 1rem; border-radius: 0.5rem; background: var(--code-bg); color: var(--text); border: 1px solid var(--border);
  font-size: 0.95rem; font-weight: 600; cursor: pointer; }
details > summary::-webkit-details-marker { display: none; }
details > summary::after { content: ''; flex: none; margin-left: auto; width: 0.5rem; height: 0.5rem; border-right: 2px solid currentColor; border-bottom: 2px solid currentColor;
  transform: translateY(-0.1rem) rotate(45deg); transition: transform 0.15s; }
details[open] > summary::after { transform: translateY(0.1rem) rotate(-135deg); }
details > summary:hover { border-color: var(--accent); }
details > summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
details:not(.card):not(.push) > summary { border: 0; }
details[open] > summary { margin-bottom: 0.75rem; }
details > :not(summary) { max-width: 70ch; }
details:not(.card):not(.push) > :not(summary) { margin-left: 1rem; margin-right: 1rem; }
details:not(.card):not(.push) > :last-child { margin-bottom: 1rem; }
details.push > summary { width: auto; }
details[open] .inline { margin-top: 0.5rem; }
details.card > summary { font-size: 1.05rem; }
.ok { color: var(--ok); font-weight: 600; }
.badge { display: inline-flex; align-items: center; gap: 0.3rem; font-size: 0.78rem; font-weight: 600; padding: 0.15rem 0.6rem; border-radius: 1rem; background: var(--code-bg); color: var(--text); }
.kv { display: grid; grid-template-columns: 7rem 1fr; align-items: center; gap: 0.5rem 1rem; margin-top: 0.75rem; }
.kv label { margin: 0; }
.kv .field { margin: 0; }
button.small { min-height: 2.25rem; padding: 0.3rem 0.8rem; font-size: 0.85rem; }
pre { overflow-x: auto; max-width: 100%; }
@media (max-width: 40rem) {
  main { margin-top: 1.25rem; padding: 0 1rem; }
  .header-inner { padding: 0 1rem; }
  .kv { grid-template-columns: 1fr; gap: 0.25rem; }
  .inline { min-width: 0; flex-wrap: wrap; }
  .card { padding: 1.1rem; }
}
";

/// A message as a player reads it: starting with a capital letter, whatever
/// case the code that raised it wrote it in.
pub(crate) fn sentence(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub(crate) fn csrf_field(session: &Session) -> String {
    format!(
        "<input type=\"hidden\" name=\"csrf\" value=\"{}\">",
        esc(session.csrf())
    )
}

/// A read-only, monospace field with a small "Copy" button beside it, for a
/// value a player needs to paste into a game rather than read as prose:
/// a username, a game password, a CD key, a SteamID64. `id` must be unique
/// on the page it appears in.
pub(crate) fn copy_field(id: &str, value: &str) -> String {
    format!(
        "<div class=\"field\"><input type=\"text\" id=\"{id}\" value=\"{value}\" readonly>\
         <button type=\"button\" data-copy=\"{id}\">Copy</button></div>",
        id = esc(id),
        value = esc(value),
    )
}

/// Steam titles with no `Title` here, so no server: PES 2015 and PES 2016.
/// Their disc carried a Steam activation key rather than a registry serial
/// (INFERRED from general knowledge; no install of either has been read), so
/// the account's linked SteamID64 in the downloaded toml is all the panel can
/// give them. The hook's per-title details (executable name, which Steam API
/// entry point the game uses, bitness) are unread, a named seam.
/// The titles that read a Steam id, so the ones whose downloads carry the
/// account's linked id and game files secret.
const STEAM_TITLES: [Title; 7] = [
    Title::Pes2015,
    Title::Pes2016,
    Title::Pes2017,
    Title::Pes2018,
    Title::Pes2019,
    Title::Pes2020,
    Title::Pes2021,
];

/// The download rows, oldest first.
const DOWNLOAD_ERAS: [&str; 3] = ["2004 - 2007", "2008 - 2014", "2015 - 2021"];

/// Which of [`DOWNLOAD_ERAS`] a title's button sits in.
fn download_era(title: Title) -> usize {
    match title {
        Title::Pes5 | Title::We9 | Title::We9Le | Title::Pes6 | Title::We2007 => 0,
        Title::Pes2008
        | Title::Pes2009
        | Title::Pes2010
        | Title::Pes2011
        | Title::Pes2012
        | Title::Pes2013
        | Title::Pes2014 => 1,
        _ => 2,
    }
}

/// The short name on a download button: the same shape for every game.
fn download_label(title: Title) -> String {
    match title {
        Title::Pes5 => "PES 5".into(),
        Title::We9 => "WE9".into(),
        Title::We9Le => "WE9 LE".into(),
        Title::Pes6 => "PES 6".into(),
        Title::We2007 => "WE 2007".into(),
        Title::Pes2017 => "PES 2017".into(),
        Title::Pes2018 => "PES 2018".into(),
        Title::Pes2019 => "PES 2019".into(),
        Title::Pes2020 => "PES 2020".into(),
        Title::Pes2021 => "PES 2021".into(),
        other => other.spec().display.to_string(),
    }
}

/// What an account still has to add before a game's files are of use to it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DownloadNeed {
    CdKey,
    Steam,
}

impl DownloadNeed {
    /// The short reason shown beside a disabled button and sent when the
    /// download itself is refused.
    fn reason(self) -> &'static str {
        match self {
            DownloadNeed::CdKey => "Add your CD key first",
            DownloadNeed::Steam => "Link Steam first",
        }
    }
}

/// CHOSEN: a Steam-era title needs a linked Steam id (its files sign in as
/// that account), and a title with a `[[cd_keys]]` entry needs a key for it
/// (the registry `code` the game reads is written from that key).
fn download_need(
    config: &crate::config::Config,
    title: Title,
    steam_linked: bool,
    key_linked: bool,
) -> Option<DownloadNeed> {
    if STEAM_TITLES.contains(&title) {
        return (!steam_linked).then_some(DownloadNeed::Steam);
    }
    // PES 2008's and PES6's downloads carry an account key in the key's
    // place, made on download, so they never wait for one.
    if title == Title::Pes2008 || title == Title::Pes6 {
        return None;
    }
    let wants_key = config.cd_keys.iter().any(|g| g.game == title.as_str());
    (wants_key && !key_linked).then_some(DownloadNeed::CdKey)
}

/// A locked download button: a link to the shared help, not to the zip, so
/// it works without scripts. The tooltip is `title` (touch and assistive
/// tech) and `data-tip` (the styled hover bubble).
fn locked_button(id: &str, label: &str, need: DownloadNeed) -> String {
    let tip = match need {
        DownloadNeed::CdKey => format!("Add your CD key for {label} first"),
        DownloadNeed::Steam => "Link Steam first".to_string(),
    };
    format!(
        "<div class=\"dl-item\"><a class=\"button disabled\" href=\"{href}\" data-game=\"{id}\" \
         aria-disabled=\"true\" title=\"{tip}\" data-tip=\"{tip}\" \
         {onclick}>{lock}{label}</a></div>",
        href = match need {
            DownloadNeed::CdKey => "#cdkeys",
            DownloadNeed::Steam => "#steam",
        },
        onclick = match need {
            DownloadNeed::CdKey =>
                "onclick=\"var d=document.getElementById('cdkey-help');if(d)d.open=true\"",
            DownloadNeed::Steam => "",
        },
        id = esc(id),
        label = esc(label),
        tip = esc(&tip),
        lock = ui::icon("lock"),
    )
}

/// Where a player finds each offered game's CD key: the box first, then the
/// registry key the game itself reads, from the deployment's own templates.
/// A registry path that wraps after its backslashes, never inside a name.
fn break_at_backslashes(path: &str) -> String {
    esc(path).replace('\\', "\\<wbr>")
}

fn cd_key_where(entries: &[&crate::config::CdKeyConfig]) -> String {
    let mut rows = String::new();
    for entry in entries {
        for tpl in entry
            .registry
            .iter()
            .filter(|r| r.values.contains_key("code"))
        {
            let wow = tpl.key.replacen("SOFTWARE\\", "SOFTWARE\\WOW6432Node\\", 1);
            rows += &format!(
                "<tr><td>{}</td><td class=\"key\"><code>{}</code><br><span class=\"muted\">32-bit game on 64-bit Windows: </span><code>{}</code></td><td><code>code</code></td></tr>",
                esc(&entry.label),
                break_at_backslashes(&tpl.key),
                break_at_backslashes(&wow)
            );
        }
    }
    let table = if rows.is_empty() {
        String::new()
    } else {
        format!(
            "<p>If the game is installed on a PC, the key is also in the Windows registry:</p>\
             <div class=\"table-wrap\"><table class=\"locked-table\"><thead><tr><th>Game</th><th>Registry key</th><th>Value</th></tr></thead><tbody>{rows}</tbody></table></div>"
        )
    };
    format!(
        "<details id=\"cdkey-help\"><summary>Where do I find my CD key?</summary>\
         <p>Your CD key is printed on the game's CD or DVD case, in the manual, or on a sticker inside the box.</p>{table}</details>"
    )
}

const STEAM_ONLY_TITLES: &[&str] = &["PES 2015", "PES 2016"];

/// A game's CD key: the linked key with a Change form folded away, or the
/// empty form.
/// The linked Steam id among an account's `serial` credentials: the one made
/// of digits. Other serials (PES 2008's `pes2008:` token and CD keys) are not
/// Steam links and never show in, or get removed by, the Steam card.
fn steam_serial(creds: &[(String, String)]) -> Option<&str> {
    creds
        .iter()
        .find(|(s, v)| s == "serial" && !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        .map(|(_, v)| v.as_str())
}

/// A bearer secret shown only by its ends: first four and last four.
fn mask_token(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 8 {
        return "*".repeat(chars.len());
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}{}{tail}", "*".repeat(chars.len() - 8))
}

/// The PES 2008 row of the CD keys card: the account's server-issued token
/// stands in for the game's CD key, shown masked, with a Reset in the place
/// of Unlink.
fn pes2008_token_row(session: &Session, token: Option<&str>) -> String {
    issued_key_row(session, "PES 2008", "/account/pes2008-token/reset", token)
}

/// The PES6 row of the CD keys card, the same shape as PES 2008's: the
/// account's issued key, masked, with a Reset.
fn pes6_key_row(session: &Session, key: Option<&str>) -> String {
    issued_key_row(session, "PES6", "/account/pes6-key/reset", key)
}

/// One row of the CD keys list: game, who the key comes from, the key as
/// the page may show it, and the row's action.
fn key_list_row(game: &str, source: &str, shown: &str, action: &str) -> String {
    format!(
        "<tr><td data-label=\"Game\"><strong>{game}</strong></td>\
         <td data-label=\"Key from\">{source}</td>\
         <td data-label=\"Key\">{shown}</td>\
         <td class=\"key-action\">{action}</td></tr>",
        game = esc(game),
    )
}

fn key_list(rows: &str) -> String {
    format!(
        "<div class=\"table-wrap\"><table class=\"key-list\"><thead><tr><th>Game</th><th>Key from</th>\
         <th>Key</th><th><span class=\"sr-only\">Action</span></th></tr></thead><tbody>{rows}</tbody></table></div>"
    )
}

fn issued_key_row(session: &Session, game: &str, action: &str, token: Option<&str>) -> String {
    let shown = match token {
        Some(t) => format!("<span class=\"mono\">{}</span>", esc(&mask_token(t))),
        None => "<span class=\"muted\">Issued with your first download</span>".to_string(),
    };
    let reset = if token.is_some() {
        format!(
            "<form method=\"post\" action=\"{action}\" \
             onsubmit=\"return confirm('Reset the {game} key? Files you downloaded before stop working.')\">{csrf}\
             <button type=\"submit\" class=\"small btn-danger\">Reset</button></form>",
            csrf = csrf_field(session),
            action = esc(action),
            game = esc(game),
        )
    } else {
        String::new()
    };
    key_list_row(game, "Issued by the server", &shown, &reset)
}

/// A player's own key, shown masked with a Remove: the key is also what the
/// game logs in with, so it is not offered for editing in place. Removing it
/// returns the game to the key the server issues, where there is one.
fn linked_key_row(session: &Session, label: &str, game: &str, key: &str) -> String {
    let remove = format!(
        "<form method=\"post\" action=\"/account/credentials/{game}-cdkey/unlink\" \
         onsubmit=\"return confirm('Remove the {label} key?')\">{csrf}\
         <button type=\"submit\" class=\"small btn-danger\">Remove</button></form>",
        game = esc(game),
        label = esc(label),
        csrf = csrf_field(session),
    );
    key_list_row(
        label,
        "Your key",
        &format!("<span class=\"mono\">{}</span>", esc(&mask_token(key))),
        &remove,
    )
}

mod account;
mod dashboard;
mod device;
pub(crate) mod flags;
mod icons;
pub(crate) mod nav;
// The kit's helpers are used as pages need them.
mod reports;
#[allow(dead_code)]
pub(crate) mod ui;
use account::normalise_invite;

// --- Register / log in / log out ---------------------------------------

impl WebApp {
    fn register_form(&self, session: &Session, error: Option<&str>) -> HttpResponse {
        self.register_form_with(session, error, "")
    }

    fn register_form_with(
        &self,
        session: &Session,
        error: Option<&str>,
        invite: &str,
    ) -> HttpResponse {
        use crate::config::RegistrationMode;
        let invite_field = match self.config.web.registration_mode() {
            RegistrationMode::Open => String::new(),
            RegistrationMode::Invite => format!(
                "<label>Invite code <input type=\"text\" name=\"invite\" value=\"{}\" \
                 maxlength=\"32\" autocomplete=\"off\" required></label>",
                esc(invite)
            ),
            RegistrationMode::Closed => {
                return HttpResponse::html(
                    200,
                    page(
                        "Register",
                        session,
                        None,
                        "<div class=\"card\"><p>Registration is closed.</p></div>",
                    ),
                );
            }
        };
        let email_field = if self.config.email.enabled {
            "<label>Email (optional) <input type=\"email\" name=\"email\" maxlength=\"254\"></label>"
        } else {
            ""
        };
        let body = format!(
            "<div class=\"auth-wrap\"><div class=\"card\">{err}\
             <form method=\"post\" action=\"/register\">{csrf}\
             <label>Username <input type=\"text\" name=\"username\" minlength=\"3\" maxlength=\"32\" required></label>\
             <label>Password <input type=\"password\" name=\"password\" required></label>\
             {email_field}{invite_field}\
             {captcha}\
             {button}</form></div>\
             <p class=\"muted\" style=\"text-align:center\">Already registered? <a href=\"/login\">Log in</a></p></div>",
            button = ui::button("Create account", ui::Kind::Primary),
            csrf = csrf_field(session),
            captcha = crate::captcha::widget(&self.config.captcha, &self.captcha_secret),
            err = error.map(|e| format!("<p class=\"flash\">{}</p>", esc(&sentence(e)))).unwrap_or_default(),
        );
        HttpResponse::html(200, page("Register", session, None, &body))
    }

    fn do_register(
        &self,
        session: &mut Session,
        fields: &HashMap<String, String>,
        peer: Option<IpAddr>,
    ) -> HttpResponse {
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let mode = self.config.web.registration_mode();
        if mode == crate::config::RegistrationMode::Closed {
            return self.register_form(session, None);
        }
        let invite = fields.get("invite").map(String::as_str).unwrap_or("");
        // A banned address cannot register either (inferred): otherwise a ban
        // only costs the player one account.
        if let (Some(access), Some(ip)) = (&self.access, peer) {
            if access.is_banned(ip) {
                return self.register_form(session, Some("Cannot register: your IP is banned"));
            }
        }
        let username = fields
            .get("username")
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        let password = fields.get("password").map(String::as_str).unwrap_or("");
        let email = fields
            .get("email")
            .map(|e| e.trim())
            .filter(|e| !e.is_empty());
        if let Err(why) = pes_identity::username::validate(username) {
            return self.register_form(session, Some(why));
        }
        if password.len() < 8 {
            return self.register_form(session, Some("a password is at least 8 characters"));
        }
        if let Some(why) = weak_password(password, username) {
            return self.register_form(session, Some(why));
        }
        if let Some(email) = email {
            if !looks_like_an_email(email) {
                return self
                    .register_form(session, Some("that does not look like an email address"));
            }
        }
        if !crate::captcha::verify(&self.config.captcha, &self.captcha_secret, fields, peer) {
            return self.register_form(session, Some("please complete the verification"));
        }
        // Checked last, so a form rejected for its contents does not spend
        // the address's allowance.
        if !self.limits.creation.allow(peer) {
            return self.register_form(
                session,
                Some("too many new accounts from here recently; try again later"),
            );
        }
        // Spent in the statement that checks it, so two forms racing on one
        // code cannot both register; given back if the account is refused.
        let invite_code =
            (mode == crate::config::RegistrationMode::Invite).then(|| normalise_invite(invite));
        if let Some(code) = &invite_code {
            let spent = self
                .identity
                .lock()
                .expect("no panic holds this lock")
                .consume_invite(code, self.now())
                .unwrap_or(false);
            if !spent {
                return self.register_form_with(
                    session,
                    Some("that invite code is not valid, was used already, or has expired"),
                    invite,
                );
            }
        }
        // Hashed before the lock is taken: argon2 is tens of milliseconds, and
        // every game login in the process waits on this lock.
        let hash = pes_identity::password::hash(password);
        // Bound first: a guard in a `match` scrutinee lives through the arms,
        // and the failing arm takes this lock again to give the invite back.
        let registered = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .register_hashed(username, &hash);
        let id = match registered {
            Ok(id) => id,
            Err(e) => {
                if let Some(code) = &invite_code {
                    let _ = self
                        .identity
                        .lock()
                        .expect("no panic holds this lock")
                        .release_invite(code);
                }
                return self.register_form_with(session, Some(&e.to_string()), invite);
            }
        };
        if let Some(code) = &invite_code {
            let _ = self
                .identity
                .lock()
                .expect("no panic holds this lock")
                .set_invite_user(code, id);
        }
        // Generated now and not on the first visit to the account page, so
        // the game login works the moment the account exists.
        let _ = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .ensure_game_password(id);
        if let Some(email) = email {
            let mut identity = self.identity.lock().expect("no panic holds this lock");
            if identity.set_email(id, email).is_ok() {
                drop(identity);
                self.send_verification_email(id, email);
            }
        }
        if self.config.web.signup_approval {
            let _ = self
                .identity
                .lock()
                .expect("no panic holds this lock")
                .set_pending(id, true);
            return self.login_form(
                session,
                Some("Your account waits for an administrator's approval."),
            );
        }
        session.account = Some(id);
        session.admin = false;
        session.signed_in_now = true;
        HttpResponse::redirect("/account")
    }

    /// Send a signed, expiring link to `/verify-email` through whatever
    /// channel is configured (`crate::notify`). Silently does nothing when
    /// `config.email.token_secret` is empty - there is no link to send
    /// without a secret to sign it, whatever channel would carry it - or
    /// when no channel delivers: a bounced or undeliverable verification
    /// message is not a reason to fail the registration or the email-change
    /// request that asked for it, only to leave the address unverified,
    /// which the account page already shows.
    fn send_verification_email(&self, account: UserId, email: &str) {
        if self.config.email.token_secret.is_empty() {
            return;
        }
        let token = crate::tokens::issue(
            self.config.email.token_secret.as_bytes(),
            "verify-email",
            account,
            std::time::Duration::from_secs(24 * 3600),
        );
        let link = format!(
            "{}/verify-email?token={token}",
            self.config.web_public_url()
        );
        let code = crate::tokens::code(
            self.config.email.token_secret.as_bytes(),
            "verify-email",
            account,
            email,
        );
        let body = format!(
            "Confirm this address for your account on {name}:\n\n{link}\n\n\
             This link expires in 24 hours. Or type this code on your account page:\n\n{code}\n\n\
             The code works for 15 minutes. If you did not request this, ignore it.",
            name = self.config.server_name,
        );
        // The in-game courtesy never carries the link (or attests anything
        // about the address at all) - see `crate::notify`'s module doc for
        // why that would defeat the point of verifying an address.
        let courtesy = format!(
            "A verification email was sent to {email} for your account on {}. \
             Check your inbox (and spam folder); an admin can help if it never arrives.",
            self.config.server_name,
        );
        let Some(notifier) = &self.notifier else {
            return;
        };
        let result = notifier.notify(&crate::notify::Notification {
            purpose: crate::notify::Purpose::VerifyEmail,
            account,
            subject: "Confirm your email address",
            credential_body: &body,
            courtesy: &courtesy,
        });
        if let crate::notify::Delivery::NotDelivered(reason) = result {
            tracing::warn!(reason, "verification email not sent");
        }
    }

    fn login_form(&self, session: &Session, error: Option<&str>) -> HttpResponse {
        let forgot = if self.config.email.enabled {
            "<p><a href=\"/forgot-password\">Forgot your password?</a></p>"
        } else {
            ""
        };
        let body = format!(
            "<div class=\"auth-wrap\"><div class=\"card\">{err}\
             <form method=\"post\" action=\"/login\">{csrf}\
             <label>Username or email <input type=\"text\" name=\"username\" autocomplete=\"username\" required></label>\
             <label>Password <input type=\"password\" name=\"password\" autocomplete=\"current-password\" required></label>\
             {button}</form>\
             {forgot}</div>{register}</div>",
            csrf = csrf_field(session),
            button = ui::button("Log in", ui::Kind::Primary),
            register = if session.register_link {
                "<p class=\"muted\" style=\"text-align:center\">New here? <a href=\"/register\">Create an account</a></p>"
            } else {
                ""
            },
            err = error
                .map(|e| format!("<p class=\"flash\">{}</p>", esc(&sentence(e))))
                .unwrap_or_default(),
        );
        HttpResponse::html(200, page("Log in", session, None, &body))
    }

    fn do_login(&self, session: &mut Session, fields: &HashMap<String, String>) -> HttpResponse {
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let username = fields.get("username").map(String::as_str).unwrap_or("");
        let password = fields.get("password").map(String::as_str).unwrap_or("");
        if let Err(wait) = self.limits.lockout.check(username) {
            return self.login_form(
                session,
                Some(&{
                    let secs = wait.as_secs().max(1);
                    format!(
                        "too many failed logins for this username; try again in {secs} second{}",
                        if secs == 1 { "" } else { "s" }
                    )
                }),
            );
        }
        // The hash is fetched under the lock and verified after it is released,
        // for the reason `do_register` hashes first.
        // A username never holds an `@`, so an address is unambiguous.
        let candidate = {
            let identity = self.identity.lock().expect("no panic holds this lock");
            if username.contains('@') {
                identity.login_hash_by_email(username.trim())
            } else {
                identity.login_hash(username)
            }
        };
        let found = candidate.map(|c| {
            c.filter(|(_, hash)| pes_identity::password::verify(password, hash))
                .map(|(account, _)| account)
        });
        match found {
            Ok(Some(account)) if account.status == pes_identity::AccountStatus::Pending => {
                self.limits.lockout.record_success(username);
                self.login_form(
                    session,
                    Some("Your account waits for an administrator's approval."),
                )
            }
            Ok(Some(account)) if !account.is_usable() && self.reactivate(account.id) => {
                self.limits.lockout.record_success(username);
                session.account = Some(account.id);
                session.signed_in_now = true;
                session.flash = Some("Your account is active again.".into());
                HttpResponse::redirect("/account")
            }
            Ok(Some(account)) if !account.is_usable() => {
                self.limits.lockout.record_success(username);
                self.login_form(session, Some("this account is banned"))
            }
            Ok(Some(account)) => {
                self.limits.lockout.record_success(username);
                let admin = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .is_admin(account.id)
                    .unwrap_or(false);
                session.account = Some(account.id);
                session.admin = admin;
                session.signed_in_now = true;
                HttpResponse::redirect("/account")
            }
            // Wrong username and wrong password read the same, deliberately:
            // telling them apart is how a login form enumerates accounts. A
            // name with no account is counted like any other, for the same
            // reason.
            Ok(None) => {
                self.limits.lockout.record_failure(username);
                self.login_form(session, Some("wrong username or password"))
            }
            Err(_) => self.login_form(session, Some("wrong username or password")),
        }
    }

    /// Turn a player's own deactivated account back on; whether it was one.
    fn reactivate(&self, account: UserId) -> bool {
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let deactivated = identity
            .account_row(account)
            .ok()
            .flatten()
            .is_some_and(|r| r.status == "deactivated");
        deactivated && identity.set_deactivated(account, false).is_ok()
    }

    fn forgot_password_form(&self, session: &Session, notice: Option<&str>) -> HttpResponse {
        let body = format!(
            "<div class=\"card\">\
             <form method=\"post\" action=\"/forgot-password\">{csrf}\
             <label>Email <input type=\"email\" name=\"email\" required></label>\
             <button type=\"submit\">Send reset link</button></form>\
             {notice}</div>",
            csrf = csrf_field(session),
            notice = notice
                .map(|n| format!("<p>{}</p>", esc(n)))
                .unwrap_or_default(),
        );
        HttpResponse::html(200, page("Forgot password", session, None, &body))
    }

    /// Answers the same way whether or not the address is on file - the
    /// whole point of a reset-by-email flow is that its response cannot be
    /// used to check which addresses are registered - **unless nothing
    /// configured here can actually carry a reset credential at all**, in
    /// which case every visitor is told that plainly rather than being sent
    /// away thinking a mail is on its way. That case is a property of this
    /// server's configuration, not of any one visitor's input, so saying it
    /// plainly leaks nothing about which addresses are registered.
    ///
    /// The in-game channel is deliberately not enough on its own to skip this
    /// (see `crate::notify`'s module doc for why a password reset is never
    /// handed out over game chat).
    fn do_forgot_password(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        const SENT: &str = "If that address is on file, a reset link has been sent to it.";
        const NOTHING_CONFIGURED: &str =
            "This server has no way to send a password reset link. Contact an admin, who can reset your password from the panel.";
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let can_deliver = !self.config.email.token_secret.is_empty()
            && self
                .notifier
                .as_ref()
                .is_some_and(crate::notify::NotifierChain::has_credential_channel);
        if !can_deliver {
            return self.forgot_password_form(session, Some(NOTHING_CONFIGURED));
        }
        let Some(email) = fields
            .get("email")
            .map(|e| e.trim())
            .filter(|e| !e.is_empty())
        else {
            return self.forgot_password_form(session, Some(SENT));
        };
        // Looked up and the lock dropped before `notifier.notify` runs below:
        // `SmtpNotifier` locks this same `identity` to read the account's
        // address, and a guard from an `if let` scrutinee lives for the whole
        // arm in Rust, not just the condition - holding it across that call
        // would deadlock against itself the first time this ran for real.
        let found = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .find_by_email(email);
        if let Ok(Some(account)) = found {
            let token = crate::tokens::issue(
                self.config.email.token_secret.as_bytes(),
                "reset-password",
                account.id,
                std::time::Duration::from_secs(3600),
            );
            let link = format!(
                "{}/reset-password?token={token}",
                self.config.web_public_url()
            );
            let body = format!(
                "A password reset was requested for your account on {name}.\n\n\
                 Set a new website password here:\n\n{link}\n\n\
                 This link expires in one hour and works once. Your in-game login \
                 password is separate and is not changed by this - see the account \
                 page's \"New password\" button under \"Log in from the game\" if \
                 you need a new one of those too. If you did not request this, \
                 ignore this message.",
                name = self.config.server_name,
            );
            // The in-game courtesy never carries the link or the token - see
            // `crate::notify`'s module doc.
            let courtesy = format!(
                "A password reset was requested for your account on {}. Check your \
                 email, or use \"Forgot your password?\" on the website if you did \
                 not request this.",
                self.config.server_name,
            );
            if let Some(notifier) = &self.notifier {
                let result = notifier.notify(&crate::notify::Notification {
                    purpose: crate::notify::Purpose::ResetPassword,
                    account: account.id,
                    subject: "Reset your password",
                    credential_body: &body,
                    courtesy: &courtesy,
                });
                if let crate::notify::Delivery::NotDelivered(reason) = result {
                    tracing::warn!(reason, "password reset not sent");
                }
            }
        }
        self.forgot_password_form(session, Some(SENT))
    }

    fn reset_password_form(
        &self,
        session: &Session,
        query: &str,
        error: Option<&str>,
    ) -> HttpResponse {
        let token = form_fields(query).get("token").cloned().unwrap_or_default();
        let body = format!(
            "<div class=\"card\">\
             <form method=\"post\" action=\"/reset-password\">{csrf}\
             <input type=\"hidden\" name=\"token\" value=\"{token}\">\
             <label>New password <input type=\"password\" name=\"password\" minlength=\"8\" required></label>\
             <button type=\"submit\">Set new password</button></form>\
             {err}</div>",
            csrf = csrf_field(session),
            token = esc(&token),
            err = error.map(|e| format!("<p class=\"error\">{}</p>", esc(&sentence(e)))).unwrap_or_default(),
        );
        HttpResponse::html(200, page("Reset password", session, None, &body))
    }

    fn do_reset_password(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let token = fields.get("token").map(String::as_str).unwrap_or("");
        let password = fields.get("password").map(String::as_str).unwrap_or("");
        if password.len() < 8 {
            return self.reset_password_form(
                session,
                &format!("token={token}"),
                Some("a password is at least 8 characters"),
            );
        }
        if self.config.email.token_secret.is_empty() {
            return HttpResponse::text(404, "Not found\n");
        }
        match crate::tokens::verify(
            self.config.email.token_secret.as_bytes(),
            "reset-password",
            token,
        ) {
            Some(account) => {
                let hash = pes_identity::password::hash(password);
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_password_hash(account, &hash);
                // Ends every other session logged in as this account, the
                // same as a ban does - a reset is usually requested because
                // the old password (and any session it started) is no
                // longer trusted.
                self.drop_sessions_of(account);
                HttpResponse::html(
                    200,
                    page(
                        "Password reset",
                        session,
                        None,
                        "<p>Your website password has been reset. <a href=\"/login\">Log in</a></p>\
                         <p class=\"muted\">Your in-game login password is separate and unchanged by this.</p>",
                    ),
                )
            }
            None => self.reset_password_form(
                session,
                &format!("token={token}"),
                Some("this link is invalid or has expired"),
            ),
        }
    }
}

// --- The player's own account page --------------------------------------

impl WebApp {
    pub(crate) fn require_login(&self, session: &Session) -> Result<UserId, HttpResponse> {
        session
            .account
            .ok_or_else(|| HttpResponse::redirect("/login"))
    }

    fn account_page(&self, session: &Session, flash: Option<&str>, _query: &str) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let Some(row) = identity.account_row(account).ok().flatten() else {
            drop(identity);
            return HttpResponse::redirect("/login");
        };
        let creds = identity.credentials_of(account).unwrap_or_default();
        let cd_keys: Vec<Option<String>> = self
            .config
            .cd_keys
            .iter()
            .map(|g| identity.cd_key(account, &g.game).unwrap_or(None))
            .collect();
        let (steam_persona, steam_verified) =
            identity.steam_profile(account).unwrap_or((None, false));
        let steam_code = match self.steam_verify {
            SteamVerifyMode::ProfileCode if steam_serial(&creds).is_none() => {
                Some(self.steam_code_for_display(account))
            }
            _ => None,
        };
        // Every visit gets one, lazily: this is what makes "each account gets
        // a server-generated game password" true for an account that
        // existed before this feature and has never asked for one.
        let game_password = identity.ensure_game_password(account).unwrap_or_default();
        let pes2008_token = identity.pes2008_token(account).unwrap_or(None);
        let pes6_issued = identity.pes6_issued_key(account).unwrap_or(None);
        drop(identity);

        let steamid = steam_serial(&creds);
        let username = row.username.as_deref().unwrap_or(row.display_name.as_str());

        // A section appears only for games this deployment serves, or for a
        // link the account already holds, so a player never sees a form for
        // a game they cannot play here.
        let serves = |titles: &[Title]| {
            titles
                .iter()
                .any(|t| crate::client_config::serves_title(&self.config, *t))
        };
        let named = |titles: &[(Title, &str)]| -> Vec<String> {
            titles
                .iter()
                .filter(|(t, _)| serves(&[*t]))
                .map(|(_, n)| n.to_string())
                .collect()
        };
        let steam_games = named(&[
            (Title::Pes2015, "PES 2015"),
            (Title::Pes2016, "PES 2016"),
            (Title::Pes2017, "PES 2017"),
            (Title::Pes2018, "PES 2018"),
            (Title::Pes2019, "PES 2019"),
            (Title::Pes2020, "PES 2020"),
            (Title::Pes2021, "PES 2021"),
        ]);
        let password_games = named(&[
            (Title::Pes5, "PES5"),
            (Title::We9, "WE9"),
            (Title::We9Le, "WE9 LE"),
            (Title::Pes6, "PES6"),
            (Title::We2007, "WE2007"),
            (Title::Pes2008, "PES 2008"),
            (Title::Pes2009, "PES 2009"),
            (Title::Pes2010, "PES 2010"),
            (Title::Pes2011, "PES 2011"),
            (Title::Pes2012, "PES 2012"),
            (Title::Pes2013, "PES 2013"),
            (Title::Pes2014, "PES 2014"),
        ]);
        let show_steam = !steam_games.is_empty() || steamid.is_some();

        let mut link_cards = String::new();
        if show_steam {
            link_cards += &self.steam_card(
                session,
                &steam_games,
                steamid,
                steam_persona.as_deref(),
                steam_verified,
                &steam_code,
            );
        }
        let offered: Vec<(&crate::config::CdKeyConfig, &Option<String>)> = self
            .config
            .cd_keys
            .iter()
            .zip(&cd_keys)
            .filter(|(g, key)| {
                // A game with no `Title` (registry-only, no server here) has
                // nothing to be served, so it is always offered.
                Title::from_str(&g.game).is_none_or(|t| serves(&[t])) || key.is_some()
            })
            .collect();
        let show_pes2008 = serves(&[Title::Pes2008])
            && crate::game_files::downloadable_titles(&self.config).contains(&Title::Pes2008);
        let show_pes6 = serves(&[Title::Pes6])
            && crate::game_files::downloadable_titles(&self.config).contains(&Title::Pes6);
        if !offered.is_empty() || show_pes2008 || show_pes6 {
            let token_row = if show_pes2008 {
                pes2008_token_row(session, pes2008_token.as_deref())
            } else {
                String::new()
            };
            let own_pes6 = offered
                .iter()
                .any(|(g, key)| g.game == "pes6" && key.is_some());
            let pes6_row = if show_pes6 && !own_pes6 {
                pes6_key_row(session, pes6_issued.as_deref())
            } else {
                String::new()
            };
            let real_pes2008 = offered
                .iter()
                .any(|(g, key)| g.game == "pes2008" && key.is_some());
            let token_row = if real_pes2008 {
                String::new()
            } else {
                token_row
            };
            let linked: String = offered
                .iter()
                .filter(|(_, key)| key.is_some())
                .map(|(g, key)| {
                    linked_key_row(session, &g.label, &g.game, key.as_deref().unwrap_or(""))
                })
                .collect();
            let options: String = offered
                .iter()
                .filter(|(_, key)| key.is_none())
                .map(|(g, _)| {
                    format!(
                        "<option value=\"{}\">{}</option>",
                        esc(&g.game),
                        esc(&g.label)
                    )
                })
                .collect();
            let where_ = cd_key_where(&offered.iter().map(|(g, _)| *g).collect::<Vec<_>>());
            // The help belongs to typing a key in, so it sits inside the add
            // form's fieldset; with nothing to add it stands on its own.
            let add = if options.is_empty() {
                where_
            } else {
                format!(
                    "<fieldset class=\"add-key\"><legend>Add a new key</legend>\
                     <form method=\"post\" action=\"/account/credentials/cdkey\" class=\"form-row\">{csrf}\
                     <label>Game <select name=\"game\">{options}</select></label>\
                     <label>CD key <input type=\"text\" name=\"cdkey\" placeholder=\"20 letters and digits\" required></label>\
                     {button}</form>\
                     <p class=\"muted\">PES 2008 and PES6 need no key, because the download carries one. \
                     A key of your own replaces the issued one.</p>{where_}</fieldset>",
                    csrf = csrf_field(session),
                    button = ui::button("Add key", ui::Kind::Primary),
                )
            };
            let rows = format!("{token_row}{pes6_row}{linked}");
            let list = if rows.is_empty() {
                "<p class=\"muted\">No CD key linked yet.</p>".to_string()
            } else {
                key_list(&rows)
            };
            link_cards +=
                &format!("<div class=\"card\" id=\"cdkeys\"><h3>CD keys</h3>{list}{add}</div>");
        }

        let mut steps = String::new();
        if !link_cards.is_empty() {
            steps +=
                &format!("<section class=\"step\"><h2>Link your games</h2>{link_cards}</section>");
        }
        let downloads = crate::game_files::downloadable_titles(&self.config);
        if !downloads.is_empty() || self.pes4_enabled() {
            // One button per game, oldest first, grouped by era so a long list
            // reads as three short rows. PES 4 has no `Title`, so it leads.
            let mut eras: [Vec<(String, String)>; 3] = Default::default();
            if self.pes4_enabled() {
                eras[0].push(("pes4".into(), "PES 4".into()));
            }
            for t in &downloads {
                eras[download_era(*t)].push((t.as_str().into(), download_label(*t)));
            }
            if crate::game_files::fl27_offered(&self.config) {
                eras[download_era(Title::Pes2021)].push(("fl27".into(), "FL27".into()));
            }
            let mut buttons = String::new();
            let mut locked_steam = false;
            let mut locked_cd = false;
            for (era, games) in DOWNLOAD_ERAS.iter().zip(&eras) {
                if games.is_empty() {
                    continue;
                }
                let mut links = String::new();
                for (id, label) in games {
                    let title = if id == "fl27" {
                        Some(Title::Pes2021)
                    } else {
                        Title::from_str(id)
                    };
                    let need = title.and_then(|t| {
                        let key_linked = self
                            .config
                            .cd_keys
                            .iter()
                            .zip(&cd_keys)
                            .find(|(g, _)| g.game == t.as_str())
                            .is_none_or(|(_, k)| k.is_some());
                        download_need(&self.config, t, steamid.is_some(), key_linked)
                    });
                    match (need, title) {
                        (Some(need), Some(_)) => {
                            match need {
                                DownloadNeed::Steam => locked_steam = true,
                                DownloadNeed::CdKey => locked_cd = true,
                            }
                            links += &locked_button(id, label, need);
                        }
                        _ => {
                            links += &format!(
                                "<div class=\"dl-item\"><a class=\"button\" href=\"/account/download/{id}\">{label}</a></div>"
                            );
                        }
                    }
                }
                buttons += &format!(
                    "<div class=\"download-era\"><span class=\"era-label\">{era}</span>\
                     <div class=\"download-row\">{links}</div></div>"
                );
            }
            if downloads.contains(&Title::Pes2008) {
                buttons += "<p class=\"muted\">The PES 2008 files sign you in with the key issued by the server (see CD keys), so a shared key works. \
                     Keep them private: whoever has them can play as this account.</p>";
            }
            if downloads.contains(&Title::Pes6) {
                buttons += "<p class=\"muted\">The PES6 files carry a key issued by the server unless you linked your own (see CD keys), \
                     so no CD key is needed. Log in with your username and game password.</p>";
            }
            if locked_steam || locked_cd {
                buttons += "<p class=\"muted\">Locked games need a <a href=\"#cdkeys\">CD key</a> or a <a href=\"#steam\">Steam account</a> from step 1.</p>";
            }
            let steam_note = if !self.serves_steam_title() {
                String::new()
            } else if steamid.is_some() {
                format!(
                    "<p class=\"muted\">The files for PES 2015 and later sign you in as your linked Steam account, \
                     with or without Steam. Keep them private: whoever has them can play as this account.</p>\
                     <form method=\"post\" action=\"/account/game-files-secret/reset\" \
                     onsubmit=\"return confirm('Reset the game files secret? Files you downloaded before stop working.')\">{csrf}\
                     <button type=\"submit\" class=\"small\">Reset game files secret</button></form>",
                    csrf = csrf_field(session),
                )
            } else if self.steam_verify == SteamVerifyMode::OpenId {
                format!(
                    "<p class=\"muted\">Link your Steam account first to play PES 2015 and later.</p>\
                     <form method=\"post\" action=\"/account/steam/openid/start\">{csrf}\
                     <button type=\"submit\">Link your Steam account</button></form>",
                    csrf = csrf_field(session),
                )
            } else {
                "<p class=\"muted\">Link your Steam account first to play PES 2015 and later.</p>\
                 <a class=\"button\" href=\"#steam\">Link your Steam account</a>"
                    .to_string()
            };
            steps += &format!(
                "<section class=\"step\"><h2 id=\"downloads\">Download your game's files</h2><div class=\"card\">\
                 {buttons}\
                 <p class=\"muted\">Extract the zip into the folder that holds the game's <code>.exe</code>.</p>\
                 {steam_note}</div>{hosts}</section>",
                hosts = crate::client_config::hosts_file_section(&self.config),
            );
        }
        let mut login_card = String::new();
        if !password_games.is_empty() {
            login_card = format!(
                "<h2>Log in from the game</h2><div class=\"card\">\
                 <p class=\"muted\">{games}</p>\
                 <div class=\"kv\"><label for=\"login-user\">Username</label>{user}</div>\
                 <div class=\"kv\"><label for=\"login-pass\">Password</label>{pass}</div>\
                 <form method=\"post\" action=\"/account/game-password/regenerate\" \
                 onsubmit=\"return confirm('Replace your game password?')\">{csrf}\
                 <button type=\"submit\" class=\"small\">New password</button></form></div>",
                games = esc(&password_games.join(", ")),
                user = copy_field("login-user", username),
                pass = copy_field("login-pass", &game_password),
                csrf = csrf_field(session),
            );
        }

        let email_card = if self.config.email.enabled {
            self.email_card(session, account)
        } else {
            String::new()
        };

        let body = format!(
            "<p class=\"lede\">Signed in as <strong>{username}</strong>.</p>\
             <div class=\"steps\">{steps}</div>\
             {login_card}\
             {keys_card}\
             <h2>Your players</h2><div class=\"card\">{players}</div>\
             {email_card}\
             <details class=\"card\"><summary>Change website password</summary>\
             <form method=\"post\" action=\"/account/password\">{csrf}\
             <label>New password <input type=\"password\" name=\"password\" minlength=\"8\" required></label>\
             <button type=\"submit\">Save</button></form></details>\
             <details class=\"card\"><summary>Deactivate account</summary>\
             <p>Your players leave every ranking and the games stop logging you in. \
             Logging in here again turns it back on.</p>\
             <form method=\"post\" action=\"/account/deactivate\">{csrf}\
             <button type=\"submit\" class=\" btn-danger\">Deactivate</button></form></details>",
            username = esc(username),
            players = self.players_table(account, &creds),
            keys_card = self.launcher_keys_card(session, account),
            csrf = csrf_field(session),
        );
        HttpResponse::html(200, page("Account", session, flash, &body))
    }

    /// `/play`: where to start. Setup and downloads first, a line on how each
    /// era of game connects, the PES 4 lobby folded away when it is enabled,
    /// and the live pages when they are public.
    fn play_page(&self, session: &Session) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let downloads = crate::game_files::downloadable_titles(&self.config);
        let password = self.pes4_enabled() || downloads.iter().any(|t| download_era(*t) < 2);
        let steam = downloads.iter().any(|t| download_era(*t) == 2);
        // CHOSEN wording; the sign-in methods are the ones the account page offers.
        let mut how = String::from(
            "<li>Extract the files next to the game's <code>.exe</code> and start the game.</li>",
        );
        let mut signin = Vec::new();
        if password {
            signin.push("PES 4 to PES 2014: sign in with your username and <a href=\"/account\">game password</a>.");
        }
        if steam {
            signin
                .push("PES 2015 to PES 2021: you are signed in through your linked Steam account.");
        }
        if !signin.is_empty() {
            how += &format!("<li>{}</li>", signin.join("<br>"));
        }
        let live = if self.config.web.public_stats {
            "<p><a class=\"button\" href=\"/live\">Live</a> <a class=\"button\" href=\"/matches\">Matches</a></p>"
        } else {
            ""
        };
        let pes4 = if self.pes4_enabled() {
            format!(
                "<details id=\"pes4\"><summary>PES 4 matches</summary>{}</details>",
                self.pes4_body(session, account, "/play")
            )
        } else {
            String::new()
        };
        let body = format!(
            "<div class=\"card\"><h2>Get playing</h2>\
             <ol><li><a href=\"/account\">Set up your account</a>: link your games.</li>\
             <li><a href=\"/account#downloads\">Download your game's files</a>.</li>\
             {how}</ol></div>\
             {live}{pes4}"
        );
        HttpResponse::html(200, page("Play", session, None, &body))
    }

    /// The account page's email card: the current address and its
    /// verification state, a form to set or change it, and - only while
    /// unverified - a way to have the link mailed again.
    fn email_card(&self, session: &Session, account: UserId) -> String {
        let current = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .email_of(account)
            .unwrap_or(None);
        let status = match &current {
            Some((email, true)) => {
                let on = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .announce_opt_in(account)
                    .unwrap_or(false);
                format!(
                    "<p>{} <span class=\"muted\">(verified)</span></p>\
                     <form method=\"post\" action=\"/account/email/announcements\">{csrf}\
                     <input type=\"hidden\" name=\"on\" value=\"{next}\">\
                     <p>Server announcements by email: {state} \
                     <button type=\"submit\" class=\"small\">{action}</button></p></form>",
                    esc(email),
                    csrf = csrf_field(session),
                    next = if on { "0" } else { "1" },
                    state = if on { "On" } else { "Off" },
                    action = if on { "Turn off" } else { "Turn on" },
                )
            }
            Some((email, false)) => format!(
                "<p>{} <span class=\"muted\">(not verified)</span></p>\
                 <form method=\"post\" action=\"/account/email/code\">{csrf}\
                 <label>Code from the email <input type=\"text\" name=\"code\" inputmode=\"numeric\" \
                 pattern=\"[0-9]{{6}}\" maxlength=\"6\" autocomplete=\"one-time-code\" required></label>\
                 <button type=\"submit\" class=\"small\">Confirm</button></form>\
                 <form method=\"post\" action=\"/account/email/resend\">{csrf}\
                 <button type=\"submit\" class=\"small\">Resend verification email</button></form>",
                esc(email),
                csrf = csrf_field(session),
            ),
            None => "<p class=\"muted\">No email address on file.</p>".to_string(),
        };
        format!(
            "<details class=\"card\"><summary>Email</summary>{status}\
             <form method=\"post\" action=\"/account/email\">{csrf}\
             <label>New email <input type=\"email\" name=\"email\" maxlength=\"254\" required></label>\
             <button type=\"submit\">Save</button></form></details>",
            csrf = csrf_field(session),
        )
    }

    fn set_email(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(email) = fields
            .get("email")
            .map(|e| e.trim())
            .filter(|e| !e.is_empty())
        else {
            return self.account_page(session, Some("enter an email address"), "");
        };
        if !looks_like_an_email(email) {
            return self.account_page(
                session,
                Some("that does not look like an email address"),
                "",
            );
        }
        // Bound to `result` and the lock dropped before `send_verification_email`
        // runs, which (through `SmtpNotifier`) locks this same `identity` -
        // a guard from a `match` scrutinee otherwise lives for the whole
        // match, which would deadlock against itself the first time this
        // actually sent anything.
        let result = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .set_email(account, email);
        match result {
            Ok(()) => {
                self.send_verification_email(account, email);
                self.account_page(
                    session,
                    Some("email saved; check it for a verification link"),
                    "",
                )
            }
            Err(e) => self.account_page(session, Some(&e.to_string()), ""),
        }
    }

    fn resend_verification_email(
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
        // See `WebApp::set_email`'s identical comment: the lock must not
        // still be held when `send_verification_email` calls into
        // `SmtpNotifier`, which locks the same `identity`.
        let on_file = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .email_of(account)
            .unwrap_or(None);
        match on_file {
            Some((email, false)) => {
                self.send_verification_email(account, &email);
                self.account_page(session, Some("verification email sent"), "")
            }
            Some((_, true)) => self.account_page(session, Some("already verified"), ""),
            None => self.account_page(session, Some("no email address on file"), ""),
        }
    }

    fn set_announcements(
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
        let on = fields.get("on").map(String::as_str) == Some("1");
        let saved = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .set_announce_opt_in(account, on);
        match saved {
            Ok(()) if on => self.account_page(session, Some("announcements by email on"), ""),
            Ok(()) => self.account_page(session, Some("announcements by email off"), ""),
            Err(_) => self.account_page(session, Some("could not save that"), ""),
        }
    }

    /// `GET /verify-email?token=...`, reachable with no session: the link is
    /// followed from a mail client, which usually has no cookie for this
    /// site at all.
    fn verify_email(&self, query: &str) -> HttpResponse {
        let params = form_fields(query);
        let token = params.get("token").cloned().unwrap_or_default();
        if self.config.email.token_secret.is_empty() {
            return HttpResponse::text(404, "Not found\n");
        }
        match crate::tokens::verify(
            self.config.email.token_secret.as_bytes(),
            "verify-email",
            &token,
        ) {
            Some(account) => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .mark_email_verified(account);
                HttpResponse::html(
                    200,
                    page(
                        "Email verified",
                        &Session::anonymous(),
                        None,
                        "<p>Your email address is verified. <a href=\"/login\">Log in</a></p>",
                    ),
                )
            }
            None => HttpResponse::html(
                400,
                page(
                    "Email verification",
                    &Session::anonymous(),
                    None,
                    "<p class=\"error\">This link is invalid or has expired.</p>",
                ),
            ),
        }
    }

    fn players_table(&self, account: UserId, creds: &[(String, String)]) -> String {
        let players = self.players_of(account, creds);
        if players.is_empty() {
            return "<p class=\"muted\">None yet.</p>".to_string();
        }
        let standings = self
            .storage
            .as_ref()
            .map(|s| crate::web_public::standings(&s.lock().expect("no panic holds this lock")))
            .unwrap_or_default();
        let rows: String = players
            .iter()
            .map(|p| {
                let s = &p.stats;
                // Ranked, and its points counted, within its own title.
                let standing = standings.iter().find(|r| r.profile == p.profile);
                let points = standing.map_or_else(|| s.fixed_points(), |r| r.points);
                let rank = standing.map_or_else(|| "-".to_string(), |r| r.rank.to_string());
                let games = s.won + s.drawn + s.lost;
                // Wins over matches played, rounded (chosen).
                let win_pct = if s.played == 0 { 0 } else { (f64::from(s.won) * 100.0 / f64::from(s.played)).round() as u32 };
                let per_game = if games == 0 { 0.0 } else { f64::from(s.goals_for) / f64::from(games) };
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td>\
                     <td>{}/{}</td><td>{}</td><td>{}</td><td>{win_pct}%</td><td>{}-{}</td><td>{per_game:.2}</td></tr>",
                    esc(&p.name), s.played, s.won, s.drawn, s.lost, points,
                    s.fixed_division(), rank,
                    s.win_streak, s.best_win_streak, s.disconnects,
                    format_play_time(s.play_seconds),
                    s.goals_for, s.goals_against,
                )
            })
            .collect();
        format!(
            "<table><tr><th>Name</th><th>Played</th><th>Won</th><th>Drawn</th><th>Lost</th><th>Points</th>\
             <th>Division</th><th>Rank</th><th>Streak (now/best)</th><th>Disconnects</th><th>Hours played</th>\
             <th>Win %</th><th>Goals</th><th>Goals per game</th></tr>{rows}</table>"
        )
    }

    /// The "Sign in through Steam" button under `SteamVerifyMode::OpenId`, one
    /// text box for an id64, a profile link or a custom URL name (see
    /// [`classify_steam_input`]) under the other modes, or the linked account
    /// and an Unlink button.
    fn steam_card(
        &self,
        session: &Session,
        games: &[String],
        steamid: Option<&str>,
        persona: Option<&str>,
        verified: bool,
        code: &Option<String>,
    ) -> String {
        let games = format!(
            "<p class=\"muted\">{}</p>",
            esc(&games
                .iter()
                .map(String::as_str)
                .chain(
                    STEAM_ONLY_TITLES
                        .iter()
                        .map(|t| &**t)
                        .filter(|t| !games.iter().any(|g| g == t)),
                )
                .collect::<Vec<_>>()
                .join(", "))
        );
        let body = match steamid {
            Some(id) => format!(
                "<div class=\"row\"><span class=\"ok\">Linked</span>{who}<span class=\"mono\">{id}</span>{badge}\
                 <form method=\"post\" action=\"/account/credentials/steam/unlink\" class=\"push\">{csrf}\
                 <button type=\"submit\" class=\"small btn-danger\">Unlink</button></form></div>",
                who = persona.filter(|n| !n.is_empty()).map(|n| format!("<strong>{}</strong>", esc(n))).unwrap_or_default(),
                id = esc(id),
                badge = if verified { "" } else { "<span class=\"badge\">unverified</span>" },
                csrf = csrf_field(session),
            ),
            None if self.steam_verify == SteamVerifyMode::OpenId => format!(
                "<form method=\"post\" action=\"/account/steam/openid/start\">{csrf}\
                 <button type=\"submit\">Sign in through Steam</button></form>",
                csrf = csrf_field(session),
            ),
            None => format!(
                "{hint}<form method=\"post\" action=\"/account/credentials/steam\" class=\"inline\">{csrf}\
                 <input type=\"text\" name=\"steamid\" aria-label=\"Steam profile\" \
                 placeholder=\"Steam profile link, name or SteamID64\" required>\
                 <button type=\"submit\">Link</button></form>",
                hint = code
                    .as_deref()
                    .map(|c| format!(
                        "<p class=\"muted\">First put <code>{}</code> in your Steam profile's name or summary.</p>",
                        esc(c)
                    ))
                    .unwrap_or_default(),
                csrf = csrf_field(session),
            ),
        };
        format!("<div class=\"card\" id=\"steam\"><h3>Steam</h3>{games}{body}</div>")
    }

    /// Whether the deployment serves a title that reads the Steam id.
    fn serves_steam_title(&self) -> bool {
        STEAM_TITLES
            .iter()
            .any(|t| crate::client_config::serves_title(&self.config, *t))
    }

    /// Replace the account's game files secret. Every zip downloaded before
    /// stops working for the Steam titles.
    fn reset_game_files_secret(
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
        let result = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .ensure_game_files_secret(account, true);
        let flash = match result {
            Ok(_) => "Game files secret reset. Download the game files again; earlier downloads no longer work",
            Err(_) => "could not reset the secret",
        };
        self.account_page(session, Some(flash), "")
    }

    /// Replace the account's PES 2008 token. Every PES 2008 download made
    /// before stops logging in.
    fn reset_pes2008_token(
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
        let result = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .ensure_pes2008_token(account, true);
        let flash = match result {
            Ok(_) => "PES 2008 token reset. Download the PES 2008 files again; earlier downloads no longer work",
            Err(_) => "Could not reset the token",
        };
        self.account_page(session, Some(flash), "")
    }

    /// Replace the account's issued PES6 key. Every PES6 download made
    /// before, with that key, stops logging in.
    fn reset_pes6_key(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let result = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .ensure_pes6_key(account, true);
        let flash = match result {
            Ok(_) => {
                "PES6 key reset. Download the PES6 files again; earlier downloads no longer work"
            }
            Err(_) => "Could not reset the key",
        };
        self.account_page(session, Some(flash), "")
    }

    /// One game's download: the client hook of its bitness, the configuration
    /// (including this account's own linked Steam id and CD keys, so PES6/PES5
    /// need no CD key retyped and PES 2017/2021 report the right Steam
    /// account), and a README. `game` is a title id or `pes4`. See
    /// `crate::game_files`.
    fn download_game_files(&self, session: &Session, game: &str) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let built = if game == "pes4" {
            self.pes4_files(account)
                .map(|files| crate::game_files::build_pes4_zip(&self.config, &files))
        } else {
            // FL27 logs in as PES 2021 and its zip is PES 2021's plus
            // fl27-online.dll, so it is gated and filled as PES 2021's.
            let fl27 = game == "fl27";
            let title = if fl27 {
                Some(Title::Pes2021)
            } else {
                pes_proto::Title::from_str(game)
            };
            let Some(title) = title else {
                return HttpResponse::text(404, "No such game\n");
            };
            let mut identity = self.identity.lock().expect("no panic holds this lock");
            let key_linked = identity.cd_key(account, game).unwrap_or(None).is_some();
            let steam_linked = identity
                .credentials_of(account)
                .unwrap_or_default()
                .iter()
                .any(|(scheme, value)| {
                    scheme == "serial" && value.bytes().all(|b| b.is_ascii_digit())
                });
            let offered = if fl27 {
                crate::game_files::fl27_offered(&self.config)
            } else {
                crate::game_files::downloadable_titles(&self.config).contains(&title)
            };
            if let Some(need) =
                download_need(&self.config, title, steam_linked, key_linked).filter(|_| offered)
            {
                return HttpResponse::text(403, format!("{}\n", need.reason()));
            }
            let steam_id: Option<u64> =
                steam_serial(&identity.credentials_of(account).unwrap_or_default())
                    .and_then(|value| value.parse().ok());
            // The secret goes in only beside a linked Steam id, for a title
            // that reads one: it signs for that identity and nothing else.
            let steam_secret = steam_id
                .filter(|_| STEAM_TITLES.contains(&title))
                .and_then(|_| identity.ensure_game_files_secret(account, false).ok());
            let mut cd_keys = identity.cd_keys(account).unwrap_or_default();
            let real_key = cd_keys
                .iter()
                .any(|(g, k)| g == "pes2008" && pes_identity::pes2008_code_accepted(k));
            if title == Title::Pes2008 && !real_key {
                // PES 2008's login carries the key field and nothing else, so
                // without a real key of the player's own the account's token
                // goes where it would.
                match identity.ensure_pes2008_token(account, false) {
                    Ok(token) => {
                        cd_keys.retain(|(g, _)| g != "pes2008");
                        cd_keys.push(("pes2008".to_string(), token));
                    }
                    Err(_) => return HttpResponse::text(500, "Could not issue a PES 2008 token\n"),
                }
            }
            let own_pes6 = cd_keys.iter().any(|(g, _)| g == "pes6");
            if title == Title::Pes6 && !own_pes6 {
                // The player linked no key of their own, so the account's
                // issued one goes where it would.
                match identity.ensure_pes6_key(account, false) {
                    Ok(key) => cd_keys.push(("pes6".to_string(), key)),
                    Err(_) => return HttpResponse::text(500, "Could not issue a PES6 key\n"),
                }
            }
            drop(identity);
            if fl27 {
                crate::game_files::build_fl27_zip(
                    &self.config,
                    steam_id,
                    steam_secret.as_deref(),
                    &cd_keys,
                )
            } else {
                crate::game_files::build_game_zip(
                    &self.config,
                    title,
                    steam_id,
                    steam_secret.as_deref(),
                    &cd_keys,
                )
            }
        };
        match built {
            None => HttpResponse::text(404, "This server does not offer that game\n"),
            Some(Ok(bytes)) => HttpResponse::octet_stream(200, bytes).with_header(
                "Content-Disposition",
                format!("attachment; filename=\"{game}-files.zip\""),
            ),
            Some(Err(e)) => HttpResponse::text(500, format!("could not build the download: {e}\n")),
        }
    }

    fn download_server_config(&self, session: &Session) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        match self.config.to_toml_redacted() {
            Ok(text) => HttpResponse::text(200, text).with_header(
                "Content-Disposition",
                "attachment; filename=\"revoserver.toml\"",
            ),
            Err(e) => HttpResponse::text(500, format!("could not render the configuration: {e}\n")),
        }
    }

    fn change_password(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let password = fields.get("password").map(String::as_str).unwrap_or("");
        if password.len() < 8 {
            return self.account_page(session, Some("password must be at least 8 characters"), "");
        }
        let hash = pes_identity::password::hash(password);
        let _ = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .set_password_hash(account, &hash);
        self.account_page(session, Some("password updated"), "")
    }

    /// The panel's "Regenerate" button for the game password. See
    /// [`pes_storage_sqlite::SqliteIdentity::regenerate_game_password`].
    fn regenerate_game_password(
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
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let result = identity.regenerate_game_password(account);
        drop(identity);
        match result {
            Ok(_) => self.account_page(session, Some("game password regenerated"), ""),
            Err(e) => self.account_page(session, Some(&e.to_string()), ""),
        }
    }

    /// The configured CD key a `/account/credentials/<game>-cdkey` path names.
    fn cd_key_entry(&self, path: &str) -> Option<&crate::config::CdKeyConfig> {
        let game = path
            .strip_prefix("/account/credentials/")?
            .strip_suffix("-cdkey")?;
        self.config.cd_keys.iter().find(|g| g.game == game)
    }

    fn link_cd_key(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
        game: &crate::config::CdKeyConfig,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let typed = fields.get("cdkey").map(String::as_str).unwrap_or("");
        // A key the login is built from (the PES5/PES6 family) is stored as
        // the game holds it, so the digest stored with it is the one the
        // client computes; any other title's key is stored as typed.
        let cd_key = if game.login_digest {
            match normalise_cd_key(typed) {
                // PES5's login screen refuses a code its own check fails
                // (`pes_identity::credential::pes5_code_accepted`), so one
                // linked here could never be used. PES6 has its own check
                // (`pes_identity::pes6_code_accepted`). Whether WE9, WE9 LE
                // and WE2007 run either is not read.
                Some(key)
                    if game.game == "pes5"
                        && !pes_identity::credential::pes5_code_accepted(&key) =>
                {
                    return self.account_page(
                        session,
                        Some("This is not a PES 5 code the game accepts (check each character)"),
                        "",
                    )
                }
                Some(key) if game.game == "pes6" && !pes_identity::pes6_code_accepted(&key) => {
                    return self.account_page(
                        session,
                        Some("This is not a PES6 key the game accepts (check each character)"),
                        "",
                    )
                }
                Some(key) => key,
                None => {
                    return self.account_page(
                        session,
                        Some("A CD key is 20 letters and digits (dashes and spaces are ignored)"),
                        "",
                    )
                }
            }
        } else {
            match game.format.normalise(typed) {
                // The game's own registration check
                // (`pes_identity::pes2008_code_accepted`) refuses a code it
                // does not pass, so one linked here could never log in.
                Some(key)
                    if game.game == "pes2008" && !pes_identity::pes2008_code_accepted(&key) =>
                {
                    return self.account_page(
                        session,
                        Some("This is not a PES 2008 key the game accepts (check each character)"),
                        "",
                    )
                }
                Some(key) => key,
                None => {
                    return self.account_page(
                        session,
                        Some(&format!(
                            "A {} CD key is 20 letters and digits (dashes and spaces are ignored)",
                            game.label
                        )),
                        "",
                    )
                }
            }
        };
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let result = identity.link_cd_key(account, &game.game, &cd_key, game.login_digest);
        drop(identity);
        match result {
            Ok(_) => self.account_page(session, Some(&format!("{} linked", game.label)), ""),
            Err(e) => self.account_page(session, Some(&e.to_string()), ""),
        }
    }

    fn unlink_cd_key(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
        game: &crate::config::CdKeyConfig,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let result = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .unlink_cd_key(account, &game.game);
        let flash = match result {
            Ok(_) => format!("{} key removed", game.label),
            Err(_) => "Could not remove the key".to_string(),
        };
        self.account_page(session, Some(&flash), "")
    }

    fn unlink_pes2008_key(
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
        let result = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .unlink_cd_key(account, "pes2008");
        let flash = match result {
            Ok(_) => {
                "PES 2008 key unlinked. Download the PES 2008 files again to use the server's code"
            }
            Err(_) => "Could not unlink the key",
        };
        self.account_page(session, Some(flash), "")
    }

    fn steam_code_for_display(&self, account: UserId) -> String {
        self.valid_steam_code(account)
            .unwrap_or_else(|| self.issue_steam_code(account))
    }

    fn valid_steam_code(&self, account: UserId) -> Option<String> {
        let codes = self.steam_codes.lock().expect("no panic holds this lock");
        codes
            .get(&account)
            .and_then(|(code, at)| (at.elapsed() < STEAM_CODE_TTL).then(|| code.clone()))
    }

    fn issue_steam_code(&self, account: UserId) -> String {
        let code = random_hex(4);
        self.steam_codes
            .lock()
            .expect("no panic holds this lock")
            .insert(account, (code.clone(), std::time::Instant::now()));
        code
    }

    /// Whether `account` may make another request to Steam now. Asked
    /// immediately before each one, so input refused without a lookup costs
    /// nothing.
    fn steam_fetch_allowed(&self, account: UserId) -> bool {
        self.limits.steam_fetches.check(&account)
    }

    const STEAM_BUSY: &'static str =
        "too many Steam lookups for this account; wait a minute and try again";
    const OPENID_ONLY: &'static str = "use Sign in through Steam";

    fn link_steam(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if self.steam_verify == SteamVerifyMode::OpenId {
            return self.account_page(session, Some(Self::OPENID_ONLY), "");
        }
        let input = fields
            .get("steamid")
            .map(String::as_str)
            .unwrap_or("")
            .trim();
        if input.is_empty() {
            return self.account_page(
                session,
                Some("enter a SteamID64, profile link, or profile name"),
                "",
            );
        }
        match classify_steam_input(input) {
            SteamInput::Id64(candidate) if is_steamid64_shape(&candidate) => {
                self.link_steam_id(session, account, &candidate)
            }
            SteamInput::Id64(_) => self.account_page(
                session,
                Some("that steamcommunity.com/profiles/ link does not end in a 17-digit SteamID64"),
                "",
            ),
            SteamInput::Vanity(vanity) if !is_valid_vanity(&vanity) => self.account_page(
                session,
                Some("enter a SteamID64, profile link, or profile name (letters, digits, - and _ only)"),
                "",
            ),
            SteamInput::Vanity(_) if !self.steam_fetch_allowed(account) => {
                self.account_page(session, Some(Self::STEAM_BUSY), "")
            }
            SteamInput::Vanity(vanity) => match self.steam_fetcher.resolve_vanity(&vanity) {
                Ok(VanityLookup::Found { steamid64, .. }) => self.link_steam_id(session, account, &steamid64),
                Ok(VanityLookup::NotFound) => {
                    self.account_page(session, Some("no Steam profile exists with that name"), "")
                }
                Err(_) => self.account_page(session, Some("could not reach Steam to resolve that name; try again"), ""),
            },
        }
    }

    /// The mode-appropriate follow-up once an input box has resolved to a
    /// SteamID64, whether it arrived as one directly or by resolving a
    /// vanity name first.
    fn link_steam_id(&self, session: &Session, account: UserId, steamid: &str) -> HttpResponse {
        match self.steam_verify {
            SteamVerifyMode::OpenId => self.account_page(session, Some(Self::OPENID_ONLY), ""),
            SteamVerifyMode::None => self.finish_steam_link(session, account, steamid, None, false),
            SteamVerifyMode::Exists if !self.steam_fetch_allowed(account) => {
                self.account_page(session, Some(Self::STEAM_BUSY), "")
            }
            SteamVerifyMode::Exists => match self.steam_fetcher.fetch(steamid) {
                Ok(SteamProfile::Found { persona_name, .. }) => {
                    self.finish_steam_link(session, account, steamid, Some(persona_name), true)
                }
                Ok(SteamProfile::NotFound) => {
                    self.account_page(session, Some("no Steam profile exists with that id"), "")
                }
                Err(_) => {
                    // A profile check that could not run is not the same as a
                    // profile that does not exist: refusing here would lock a
                    // player out over this server's own network trouble, so
                    // the id is accepted and marked unverified instead.
                    self.finish_steam_link(session, account, steamid, None, false)
                }
            },
            SteamVerifyMode::ProfileCode => {
                let code = match self.valid_steam_code(account) {
                    Some(code) => code,
                    None => {
                        let fresh = self.issue_steam_code(account);
                        return self.account_page(
                            session,
                            Some(&format!(
                                "your verification code expired; a new one ({fresh}) is shown below - \
                                 add it to your Steam profile and try again"
                            )),
                            "",
                        );
                    }
                };
                if !self.steam_fetch_allowed(account) {
                    return self.account_page(session, Some(Self::STEAM_BUSY), "");
                }
                match self.steam_fetcher.fetch(steamid) {
                    Ok(SteamProfile::Found {
                        persona_name,
                        summary,
                    }) => {
                        if persona_name.contains(&code) || summary.contains(&code) {
                            self.steam_codes
                                .lock()
                                .expect("no panic holds this lock")
                                .remove(&account);
                            self.finish_steam_link(
                                session,
                                account,
                                steamid,
                                Some(persona_name),
                                true,
                            )
                        } else {
                            self.account_page(
                                session,
                                Some("code not found on that profile yet - add it to your name or summary and try again"),
                                "",
                            )
                        }
                    }
                    Ok(SteamProfile::NotFound) => {
                        self.account_page(session, Some("no Steam profile exists with that id"), "")
                    }
                    Err(_) => self.account_page(
                        session,
                        Some("could not reach Steam to verify; try again"),
                        "",
                    ),
                }
            }
        }
    }

    fn finish_steam_link(
        &self,
        session: &Session,
        account: UserId,
        steamid: &str,
        persona: Option<String>,
        verified: bool,
    ) -> HttpResponse {
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let outcome =
            identity.link_credential_exclusive(account, &Credential::Serial(steamid.to_string()));
        let response = match outcome {
            Ok(LinkOutcome::Linked) => {
                let _ = identity.set_steam_profile(account, persona.as_deref(), verified);
                Some("Steam ID linked")
            }
            Ok(LinkOutcome::AlreadyLinkedTo(_)) => {
                Some("that Steam ID is already linked to a different account")
            }
            Err(_) => Some("could not link that Steam ID"),
        };
        drop(identity);
        self.account_page(session, response, "")
    }

    fn unlink_steam(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        if let Ok(creds) = identity.credentials_of(account) {
            if let Some(value) = steam_serial(&creds) {
                let _ = identity.remove_credential("serial", value);
            }
        }
        let _ = identity.set_steam_profile(account, None, false);
        drop(identity);
        self.account_page(session, Some("Steam ID unlinked"), "")
    }
}

// --- Sign in through Steam (OpenID 2.0) ---------------------------------

impl WebApp {
    fn openid_return_to(&self, state: &str) -> String {
        format!(
            "{}{OPENID_CALLBACK_PATH}?state={state}",
            self.config.web_public_url()
        )
    }

    /// Send the browser to Steam to prove which Steam account to link.
    fn steam_openid_start(
        &self,
        session: &mut Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(account) => account,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let state = random_hex(16);
        let return_to = self.openid_return_to(&state);
        session.steam_openid = Some(OpenIdPending {
            state,
            issued: std::time::Instant::now(),
            account,
            device: None,
        });
        HttpResponse::redirect(&steam_openid::login_url(
            &return_to,
            &self.config.web_public_url(),
        ))
    }

    /// Where Steam sends the browser back.
    ///
    /// The session cookie is `SameSite=Strict`, so the browser leaves it off
    /// a navigation that a redirect from Steam started. A request with no
    /// cookie at all is answered with a page that reloads the same URL from
    /// this site, which the browser does send the cookie with; that page
    /// sets no cookie of its own, so it cannot displace the real one.
    fn steam_openid_callback(
        &self,
        session: &mut Session,
        request: &HttpRequest,
        fresh: bool,
    ) -> HttpResponse {
        let params = form_fields(&request.query);
        if Self::cookie_token(request).is_none() && !params.contains_key("bounce") {
            let target = esc(&format!(
                "{OPENID_CALLBACK_PATH}?{}&bounce=1",
                request.query
            ));
            return HttpResponse::html(
                200,
                format!(
                    "<!doctype html><html><head><meta charset=\"utf-8\">\
                     <meta http-equiv=\"refresh\" content=\"0;url={target}\"><title>{site}</title></head>\
                     <body><a href=\"{target}\">Continue</a></body></html>",
                    site = nav::brand_name(),
                ),
            )
            .with_header("Referrer-Policy", "no-referrer");
        }
        // Taken whatever happens next, so a state is good for one callback.
        let pending = session.steam_openid.take();
        let Some(account) = pending.as_ref().map(|p| p.account) else {
            return self.openid_refused(session, fresh, Self::OPENID_FAILED);
        };
        if session.account != Some(account) {
            return HttpResponse::redirect("/login");
        }
        let steamid = match self.verify_openid_assertion(pending.as_ref(), &params) {
            Ok(id) => id,
            Err(why) => return self.openid_refused(session, fresh, why),
        };
        if let Some(code) = pending.as_ref().and_then(|p| p.device.as_deref()) {
            session.flash = Some(self.finish_device(account, code, &steamid));
            return HttpResponse::redirect("/account");
        }
        session.flash = Some(self.link_proven_steamid(account, &steamid).to_string());
        HttpResponse::redirect("/account")
    }

    const OPENID_FAILED: &'static str = "Steam sign-in failed; try again";

    /// Every check this server can make on its own, then Steam's own word on
    /// the signature. Returns the proven SteamID64.
    ///
    /// Steam refuses to confirm a nonce it has already confirmed once, so a
    /// replayed assertion fails at `check_authentication` even when it
    /// arrives with a state this server has not consumed yet.
    fn verify_openid_assertion(
        &self,
        pending: Option<&OpenIdPending>,
        params: &HashMap<String, String>,
    ) -> Result<String, &'static str> {
        let field = |k: &str| params.get(k).map(String::as_str).unwrap_or("");
        let Some(pending) = pending else {
            return Err(Self::OPENID_FAILED);
        };
        if field("state") != pending.state || pending.issued.elapsed() >= OPENID_TTL {
            return Err(Self::OPENID_FAILED);
        }
        if field("openid.mode") != "id_res"
            || field("openid.op_endpoint") != steam_openid::STEAM_OPENID_ENDPOINT
            || field("openid.return_to") != self.openid_return_to(&pending.state)
            || field("openid.identity") != field("openid.claimed_id")
        {
            return Err(Self::OPENID_FAILED);
        }
        let Some(steamid) = steam_openid::claimed_steamid(field("openid.claimed_id")) else {
            return Err(Self::OPENID_FAILED);
        };
        let mut check: Vec<(String, String)> = params
            .iter()
            .filter(|(k, _)| k.starts_with("openid."))
            .map(|(k, v)| {
                let v = if k == "openid.mode" {
                    "check_authentication"
                } else {
                    v.as_str()
                };
                (k.clone(), v.to_string())
            })
            .collect();
        check.sort();
        match self.steam_openid.check_authentication(&check) {
            Ok(true) => Ok(steamid.to_string()),
            Ok(false) => Err(Self::OPENID_FAILED),
            Err(_) => Err("could not reach Steam; try again"),
        }
    }

    /// Back to where the attempt started, with `why` shown there.
    fn openid_refused(&self, session: &mut Session, fresh: bool, why: &str) -> HttpResponse {
        if fresh {
            // No session to carry a message across a redirect.
            return self.login_form(session, Some(why));
        }
        session.flash = Some(why.to_string());
        HttpResponse::redirect(if session.account.is_some() {
            "/account"
        } else {
            "/login"
        })
    }

    /// Link a SteamID64 that Steam has just vouched for. The persona name is
    /// a nicety fetched after the link is stored, so a failed fetch leaves
    /// the link in place with no name.
    fn link_proven_steamid(&self, account: UserId, steamid: &str) -> &'static str {
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let current = identity.credentials_of(account).unwrap_or_default();
        if steam_serial(&current).is_some_and(|v| v != steamid) {
            return "unlink your current Steam account first";
        }
        match identity.link_credential_exclusive(account, &Credential::Serial(steamid.to_string()))
        {
            Ok(LinkOutcome::Linked) => {
                let _ = identity.set_steam_profile(account, None, true);
            }
            Ok(LinkOutcome::AlreadyLinkedTo(_)) => {
                return "that Steam account is already linked to a different account"
            }
            Err(_) => return "could not link that Steam account",
        }
        drop(identity);
        if self.steam_fetch_allowed(account) {
            if let Ok(SteamProfile::Found { persona_name, .. }) = self.steam_fetcher.fetch(steamid)
            {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_steam_profile(account, Some(&persona_name), true);
            }
        }
        "Steam account linked"
    }
}

/// What the single Steam text box's input turned out to name.
///
/// A bare SteamID64 or a `.../profiles/<id>` link is already the id this
/// panel needs. Everything else - a `.../id/<vanity>` link or a bare name -
/// names a vanity URL, which only Steam can resolve to an id.
enum SteamInput {
    Id64(String),
    Vanity(String),
}

/// Whether `s` has the shape of an individual account's SteamID64.
///
/// **Chosen** validation, stated by the deployment operator rather than read
/// out of Steam's own documentation: every such id starts `7656119` and is 17
/// digits long, which is what every id this project has ever seen matches.
fn is_steamid64_shape(s: &str) -> bool {
    s.len() == 17 && s.starts_with("7656119") && s.bytes().all(|b| b.is_ascii_digit())
}

/// Whether `s` is a syntactically possible Steam vanity name: Steam itself
/// restricts these to letters, digits, `-` and `_`. Checked before building a
/// URL out of it, so a stray `/`, `?` or `#` from a player's typo cannot
/// change what gets requested.
fn is_valid_vanity(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The text following `marker` in `trimmed` up to the next `/`, `?` or `#`,
/// or `None` if `marker` does not appear. Byte offsets found in a lowercased
/// copy line up with `trimmed` exactly, since lowercasing only touches ASCII.
fn segment_after(trimmed: &str, lower: &str, marker: &str) -> Option<String> {
    let pos = lower.find(marker)?;
    let after = &trimmed[pos + marker.len()..];
    Some(
        after
            .trim_matches('/')
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .to_string(),
    )
}

/// Classify the account panel's one Steam input box: a SteamID64, a
/// `steamcommunity.com/profiles/<id>` link, a `steamcommunity.com/id/<vanity>`
/// link, or a bare name - the four forms `docs/setup.md` documents.
fn classify_steam_input(input: &str) -> SteamInput {
    let trimmed = input.trim();
    let lower = trimmed.to_ascii_lowercase();
    if let Some(candidate) = segment_after(trimmed, &lower, "steamcommunity.com/profiles/") {
        return SteamInput::Id64(candidate);
    }
    if let Some(vanity) = segment_after(trimmed, &lower, "steamcommunity.com/id/") {
        return SteamInput::Vanity(vanity);
    }
    if is_steamid64_shape(trimmed) {
        SteamInput::Id64(trimmed.to_string())
    } else {
        SteamInput::Vanity(trimmed.to_string())
    }
}

/// One player, as the account page lists it.
struct PlayerRow {
    profile: i32,
    name: String,
    slot: u8,
    stats: pes_storage_sqlite::ProfileStats,
}

impl WebApp {
    /// This account's players, found the ways this project can actually
    /// resolve one back to a World user id today.
    ///
    /// PES6/WE2007 share it directly: `Pes6Profile::resolve_login` hands
    /// `Command::Authenticated` the identity account's own id, so the World
    /// keys that title's profiles by exactly the id this page already has.
    /// PES 2017/2021 key theirs by the low 32 bits of the player's SteamID
    /// (see `pes_era_keyvalue::bridge`'s doc comments), so a linked `serial`
    /// credential is checked the same way. PES 2010 to PES 2013 key a profile by
    /// `bridge::stable_id` of the Konami ID typed at login, which is the account's username in some
    /// capitalization, so `account_users` links the username's hash (see
    /// `WebApp::konami_users` for the spellings and the collision rule).
    /// PES 2014 to PES 2016 on a PC derive an id from a digest the client
    /// sends, which nothing here can recompute, so those are not covered.
    fn players_of(&self, account: UserId, credentials: &[(String, String)]) -> Vec<PlayerRow> {
        let Some(storage) = &self.storage else {
            return Vec::new();
        };
        let storage = storage.lock().expect("no panic holds this lock");
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        let candidates: Vec<i64> = self
            .account_users(account)
            .into_iter()
            .map(|(u, _)| u)
            .collect();
        let _ = credentials;
        for user in candidates {
            let Ok(rows) = storage.profiles_of(user) else {
                continue;
            };
            for (profile, name, slot) in rows {
                if !seen.insert(profile) {
                    continue;
                }
                let stats = storage.stats(profile).unwrap_or_default();
                out.push(PlayerRow {
                    profile,
                    name,
                    slot,
                    stats,
                });
            }
        }
        out
    }
}

// --- Admin panel ---------------------------------------------------------

impl WebApp {
    /// Checks the account table, not the session's copy of the flag, so a
    /// revoked admin or a banned one loses the panel on their next request.
    pub(crate) fn require_admin(&self, session: &Session) -> Result<(), HttpResponse> {
        let Some(account) = session.account else {
            return Err(HttpResponse::redirect("/login"));
        };
        let row = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .account_row(account);
        match row {
            Ok(Some(row)) if row.admin && row.status != "banned" && row.status != "deleted" => {
                Ok(())
            }
            _ => Err(HttpResponse::text(403, "Admin only\n")),
        }
    }

    /// Who is online and what the server is doing, from the World's last
    /// published snapshot: the operator view, with a kick button and a mute form per row when `session` can
    /// use them (an admin viewing their own live server, not a test reading
    /// the summary text alone).
    fn online_card(&self, session: &Session) -> String {
        let players = self
            .online
            .lock()
            .expect("no panic holds this lock")
            .clone();
        let in_rooms = players.iter().filter(|p| p.room.is_some()).count();
        let playing = players.iter().filter(|p| p.playing).count();
        let mut rooms: Vec<(&str, &str)> = players
            .iter()
            .filter_map(|p| Some((p.lobby.as_deref().unwrap_or(""), p.room.as_deref()?)))
            .collect();
        rooms.sort();
        rooms.dedup();
        let rows = self.online_rows_with_actions(session, &players);
        format!(
            "<div class=\"card\"><h2>Online</h2>\
             <p>{n} players online, {in_rooms} in rooms, {playing} in matches, {r} rooms open.</p>\
             <table><tr><th>Game</th><th>Player</th><th>Lobby</th><th>Room</th><th></th><th>Address</th><th></th></tr>{rows}</table></div>",
            n = players.len(),
            r = rooms.len(),
        )
    }

    fn admin_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let search = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == "q")
            .map(|(_, v)| v);
        let identity = self.identity.lock().expect("no panic holds this lock");
        let total = identity.account_count().unwrap_or(0);
        let rows = identity.list_accounts(search, 50, 0).unwrap_or_default();
        drop(identity);

        let table: Vec<Vec<String>> = {
            let identity = self.identity.lock().expect("no panic holds this lock");
            rows.iter()
                .map(|r| {
                    let country = identity.account_profile(r.id).unwrap_or_default().country;
                    vec![
                        format!("<a href=\"/admin/accounts/{id}\">{id}</a>", id = r.id.get()),
                        format!("{}{}", flags::flag_img(&country), esc(&r.display_name)),
                        r.username.as_deref().map(esc).unwrap_or_default(),
                        ui::badge(
                            &r.status,
                            if r.status == "active" {
                                ui::Tone::Good
                            } else {
                                ui::Tone::Warn
                            },
                        ),
                        if r.admin {
                            ui::badge("Admin", ui::Tone::Neutral)
                        } else {
                            String::new()
                        },
                        esc(&r.relay),
                    ]
                })
                .collect()
        };
        let list = if table.is_empty() {
            ui::empty_state("No accounts match.", None)
        } else {
            ui::table(
                &["Id", "Name", "Username", "Status", "Role", "Relay"],
                table,
            )
        };

        ui::set_header_action(&ui::button_link(
            "Create account",
            "/admin/accounts/new",
            ui::Kind::Primary,
        ));
        let online = self.online_card(session);
        let body = format!(
            "{cards}<div class=\"card\" id=\"accounts\"><h2>{icon}Accounts</h2>\
             <form method=\"get\" action=\"/admin\" class=\"form-row\">\
             <label>Search <input type=\"search\" name=\"q\" value=\"{q}\" placeholder=\"Name or username\"></label>\
             {search}</form>\
             <p class=\"muted\">{total} accounts in total.</p>\
             {list}</div>\
             {online}",
            cards = nav::admin_cards(),
            icon = ui::icon("user"),
            search = ui::button("Search", ui::Kind::Primary),
            q = esc(search.unwrap_or("")),
        );
        HttpResponse::html(200, page("Admin", session, None, &body))
    }

    fn admin_account_page(&self, session: &Session, id: Option<u32>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(id) = id else {
            return HttpResponse::text(404, "Not found\n");
        };
        let account = UserId(id);
        let identity = self.identity.lock().expect("no panic holds this lock");
        let Some(row) = identity.account_row(account).ok().flatten() else {
            return HttpResponse::text(404, "No such account\n");
        };
        let schemes = identity.credential_schemes(account).unwrap_or_default();
        let linked_keys = identity.cd_keys(account).unwrap_or_default();
        let key_rows: String = linked_keys
            .iter()
            .map(|(game, key)| {
                let others: Vec<String> = identity
                    .cd_key_holders(game, key)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|h| *h != account)
                    .map(|h| format!("<a href=\"/admin/accounts/{0}\">{0}</a>", h.get()))
                    .collect();
                let shared = if others.is_empty() {
                    String::new()
                } else {
                    format!(" - also linked to account {}", others.join(", "))
                };
                format!(
                    "<li>{game}: {key}{shared} <form method=\"post\" \
                     action=\"/admin/accounts/{id}/unlink-cdkey\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"game\" value=\"{game}\">\
                     <button type=\"submit\" class=\"btn-danger\">Unlink</button></form></li>",
                    game = esc(game),
                    key = esc(key),
                    csrf = csrf_field(session),
                )
            })
            .collect();
        drop(identity);
        let patch = self
            .storage
            .as_ref()
            .and_then(|s| {
                s.lock()
                    .expect("no panic holds this lock")
                    .account_roster(id)
                    .ok()
                    .flatten()
            })
            .map(|hash| {
                let name = self.config.patches.get(&hash.to_ascii_lowercase());
                format!(
                    "<p>Roster: {}{}</p>",
                    esc(name.map_or(hash.as_str(), String::as_str)),
                    if name.is_some() {
                        format!(" ({})", esc(&hash))
                    } else {
                        String::new()
                    }
                )
            })
            .unwrap_or_default();

        let players = self.players_of(account, &[]);
        let player_rows: String = players
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td><form method=\"post\" \
                     action=\"/admin/accounts/{id}/delete-profile\" style=\"margin:0\">{csrf}\
                     <input type=\"hidden\" name=\"slot\" value=\"{slot}\">\
                     <button type=\"submit\" class=\" btn-danger\">Delete</button></form>\
                     <form method=\"post\" action=\"/admin/accounts/{id}/rename-profile\" style=\"margin:0\">{csrf}\
                     <input type=\"hidden\" name=\"slot\" value=\"{slot}\">\
                     <input type=\"text\" name=\"name\" maxlength=\"48\" required>\
                     <button type=\"submit\">Rename</button></form></td></tr>",
                    esc(&p.name), p.slot, csrf = csrf_field(session), slot = i,
                )
            })
            .collect();

        let (ban_form, ban_note) = if row.status == "banned" {
            (
                format!(
                    "<form method=\"post\" action=\"/admin/accounts/{id}/unban\">{csrf}\
                     <button type=\"submit\">Unban</button></form>",
                    csrf = csrf_field(session),
                ),
                format!(
                    "<p class=\"error\">Banned: {}</p>",
                    esc(row.ban_reason.as_deref().unwrap_or("no reason recorded")),
                ),
            )
        } else {
            (
                format!(
                    "<form method=\"post\" action=\"/admin/accounts/{id}/ban\">{csrf}\
                     <label>Reason <input type=\"text\" name=\"reason\" required></label>\
                     <label>Days (0 is permanent) <input type=\"number\" name=\"days\" min=\"0\" value=\"0\"></label>\
                     <button type=\"submit\" class=\" btn-danger\">Ban</button></form>",
                    csrf = csrf_field(session),
                ),
                String::new(),
            )
        };
        let sanctions = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .sanctions(account)
            .unwrap_or_default();
        let sanction_rows: String = sanctions
            .iter()
            .map(|s| {
                format!(
                    "<tr><td>{kind}</td><td>{reason}</td><td>{from}</td><td>{until}</td><td>{state}</td></tr>",
                    kind = match s.kind {
                        pes_storage_sqlite::SanctionKind::Warning => "Warning",
                        pes_storage_sqlite::SanctionKind::Ban => "Ban",
                        pes_storage_sqlite::SanctionKind::Inactive => "Inactive",
                    },
                    reason = esc(&s.reason),
                    from = pes_world::clock::date_time(s.created),
                    until = if s.expires == 0 { "permanent".to_string() } else { pes_world::clock::date_time(s.expires) },
                    state = if s.active { "standing" } else { "ended" },
                )
            })
            .collect();
        let delete_form = if row.status == "pending" {
            format!(
                "<p class=\"error\">Waiting for approval.</p>\
                 <form method=\"post\" action=\"/admin/accounts/{id}/approve\">{csrf}\
                 <button type=\"submit\">Approve</button></form>\
                 <form method=\"post\" action=\"/admin/accounts/{id}/reject\">{csrf}\
                 <button type=\"submit\">Reject</button></form>",
                csrf = csrf_field(session),
            )
        } else if row.status == "deleted" {
            format!(
                "<p class=\"error\">Deleted: every login is refused.</p>\
                 <form method=\"post\" action=\"/admin/accounts/{id}/restore-account\">{csrf}\
                 <button type=\"submit\">Restore account</button></form>",
                csrf = csrf_field(session),
            )
        } else {
            format!(
                "<form method=\"post\" action=\"/admin/accounts/{id}/delete-account\">{csrf}\
                 <button type=\"submit\" class=\" btn-danger\">Delete account</button></form>",
                csrf = csrf_field(session),
            )
        };
        let warning_form = format!(
            "<form method=\"post\" action=\"/admin/accounts/{id}/warn\">{csrf}\
             <label>Warning <input type=\"text\" name=\"reason\" required></label>\
             <label>Days (0 is permanent) <input type=\"number\" name=\"days\" min=\"0\" value=\"7\"></label>\
             <button type=\"submit\">Warn</button></form>\
             <form method=\"post\" action=\"/admin/accounts/{id}/lift-warning\">{csrf}\
             <button type=\"submit\">Lift warnings</button></form>\
             <h2>Sanctions</h2><table><tr><th>Kind</th><th>Reason</th><th>From</th><th>Until</th><th></th></tr>{sanction_rows}</table>",
            csrf = csrf_field(session),
        );

        let admin_action = if row.admin {
            "revoke-admin"
        } else {
            "grant-admin"
        };
        let admin_label = if row.admin {
            "Revoke admin"
        } else {
            "Grant admin"
        };
        let relay_action = if row.relay == "relayed" {
            "unrelay"
        } else {
            "relay"
        };
        let relay_label = if row.relay == "relayed" {
            "Turn relay off"
        } else {
            "Turn relay on"
        };

        let body = format!(
            "<div class=\"card\"><p>{name} (id {id}){username}</p>{patch}{ban_note}\
             {ban_form}{delete_form}{warning_form}\
             <form method=\"post\" action=\"/admin/accounts/{id}/reset-password\">{csrf}\
             <label>New password <input type=\"password\" name=\"password\" required></label>\
             <button type=\"submit\">Reset password</button></form>\
             <form method=\"post\" action=\"/admin/accounts/{id}/{admin_action}\">{csrf}\
             <button type=\"submit\">{admin_label}</button></form>\
             <form method=\"post\" action=\"/admin/accounts/{id}/{relay_action}\">{csrf}\
             <button type=\"submit\">{relay_label}</button></form>\
             <form method=\"post\" action=\"/admin/accounts/{id}/link-steam\">{csrf}\
             <label>SteamID64 <input type=\"text\" name=\"steamid\" required></label>\
             <button type=\"submit\">Link SteamID</button></form>\
             <form method=\"post\" action=\"/admin/accounts/{id}/unlink-steam\">{csrf}\
             <button type=\"submit\" class=\" btn-danger\">Unlink SteamID</button></form>\
             <h2>Game credentials</h2><ul>{schemes}</ul>\
             <h2>CD keys</h2><ul>{key_rows}</ul></div>\
             <div class=\"card\"><h2>Players</h2><table><tr><th>Name</th><th>Slot</th><th></th></tr>{player_rows}</table>\
             <p class=\"muted\">Deleting a profile here removes it from storage; a session \
             already playing as it is unaffected until it reconnects.</p></div>\
             <div class=\"card\"><h2>Friends, follows and blocks</h2>\
             <p class=\"muted\">Read only, as the player sees them on their Friends page.</p></div>{friends}",
            id = id,
            name = esc(&row.display_name),
            username = row.username.as_deref().map(|u| format!(" - {}", esc(u))).unwrap_or_default(),
            csrf = csrf_field(session),
            schemes = schemes.iter().map(|s| format!("<li>{}</li>", esc(s))).collect::<String>(),
            key_rows = key_rows,
            friends = match self.friends_cards(account) {
                Some(c) if !c.is_empty() => c,
                Some(_) => "<div class=\"card\"><p class=\"muted\">No friends or follows.</p></div>".to_string(),
                None => String::new(),
            },
        );
        HttpResponse::html(200, page("Account detail", session, None, &body))
    }

    fn admin_account_action(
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
        let rest = path.strip_prefix("/admin/accounts/").unwrap_or("");
        let Some((id, action)) = rest.split_once('/') else {
            return HttpResponse::text(404, "Not found\n");
        };
        let Ok(id) = id.parse::<u32>() else {
            return HttpResponse::text(404, "Not found\n");
        };
        let account = UserId(id);

        match action {
            "unlink-cdkey" => {
                let game = fields.get("game").map(String::as_str).unwrap_or("");
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .unlink_cd_key(account, game);
                self.audit(session, "unlink-cdkey", &format!("account {id}"), game);
            }
            "warn" => {
                let reason = fields
                    .get("reason")
                    .map(String::as_str)
                    .unwrap_or("no reason given");
                let days = fields
                    .get("days")
                    .and_then(|d| d.trim().parse::<i64>().ok())
                    .unwrap_or(7)
                    .max(0);
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .add_sanction(
                        account,
                        pes_storage_sqlite::SanctionKind::Warning,
                        reason,
                        crate::ops::unix_now(),
                        days,
                    );
                self.audit(session, "warn", &format!("account {id}"), reason);
            }
            "approve" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_pending(account, false);
                self.audit(session, "approve", &format!("account {id}"), "");
            }
            "reject" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_deleted(account, true);
                self.audit(session, "reject", &format!("account {id}"), "");
            }
            "delete-account" => {
                let deleted = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_deleted(account, true);
                if deleted.is_ok() {
                    self.drop_sessions_of(account);
                    self.disconnect_account(account);
                    self.audit(session, "delete-account", &format!("account {id}"), "");
                }
            }
            "restore-account" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_deleted(account, false);
                self.audit(session, "restore-account", &format!("account {id}"), "");
            }
            "lift-warning" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .lift_sanctions(account, pes_storage_sqlite::SanctionKind::Warning);
                self.audit(session, "lift-warning", &format!("account {id}"), "");
            }
            "ban" => {
                let reason = fields
                    .get("reason")
                    .map(String::as_str)
                    .unwrap_or("no reason given");
                let days = fields
                    .get("days")
                    .and_then(|d| d.trim().parse::<i64>().ok())
                    .unwrap_or(0)
                    .max(0);
                let banned = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .add_sanction(
                        account,
                        pes_storage_sqlite::SanctionKind::Ban,
                        reason,
                        crate::ops::unix_now(),
                        days,
                    );
                if banned.is_ok() {
                    // The account's login is already refused from here on
                    // (`LoginBackend::login*` reads `status` on every
                    // attempt); this is what ends a session already under
                    // way, on the web panel and in the game both.
                    self.drop_sessions_of(account);
                    self.disconnect_account(account);
                    // PES 2013's Konami-ID cache (`konami_login.rs`) checks a
                    // `gameid_auth`-issued secret only, never this account's
                    // live status, so a login already cached under its
                    // username (what that cache keys on) would otherwise
                    // outlive the ban for up to its 24 h window.
                    if let Some(logins) = &self.konami_logins {
                        let username = self
                            .identity
                            .lock()
                            .expect("no panic holds this lock")
                            .account_row(account)
                            .ok()
                            .flatten()
                            .and_then(|row| row.username);
                        if let Some(username) = username {
                            logins.revoke(&username);
                        }
                    }
                    self.audit(session, "ban", &format!("account {id}"), reason);
                }
            }
            "unban" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .lift_sanctions(account, pes_storage_sqlite::SanctionKind::Ban);
                self.audit(session, "unban", &format!("account {id}"), "");
            }
            "reset-password" => {
                let password = fields.get("password").map(String::as_str).unwrap_or("");
                if password.len() >= 8 {
                    let hash = pes_identity::password::hash(password);
                    let _ = self
                        .identity
                        .lock()
                        .expect("no panic holds this lock")
                        .set_password_hash(account, &hash);
                    self.audit(session, "reset-password", &format!("account {id}"), "");
                }
            }
            "grant-admin" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_admin(account, true);
                self.audit(session, "grant-admin", &format!("account {id}"), "");
            }
            "revoke-admin" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_admin(account, false);
                self.audit(session, "revoke-admin", &format!("account {id}"), "");
            }
            "relay" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_relay(account, pes_world::model::RelayPolicy::Relayed);
            }
            "unrelay" => {
                let _ = self
                    .identity
                    .lock()
                    .expect("no panic holds this lock")
                    .set_relay(account, pes_world::model::RelayPolicy::Direct);
            }
            "link-steam" => {
                // Unlike the player's own linking form, this always
                // reassigns: an admin doing this by hand is exactly the case
                // `add_credential` (not `link_credential_exclusive`) exists
                // for, such as fixing a player's own mislink.
                if let Some(steamid) = fields.get("steamid") {
                    let credential = Credential::Serial(steamid.clone());
                    let _ = self
                        .identity
                        .lock()
                        .expect("no panic holds this lock")
                        .add_credential(account, &credential);
                }
            }
            "unlink-steam" => {
                let mut identity = self.identity.lock().expect("no panic holds this lock");
                if let Ok(creds) = identity.credentials_of(account) {
                    if let Some(value) = steam_serial(&creds) {
                        let _ = identity.remove_credential("serial", value);
                    }
                }
                let _ = identity.set_steam_profile(account, None, false);
            }
            "rename-profile" => {
                let name = fields
                    .get("name")
                    .map(|n| n.trim().to_string())
                    .unwrap_or_default();
                if name.is_empty() || name.len() > 48 {
                    return HttpResponse::text(400, "A name of 1 to 48 bytes\n");
                }
                let Some(storage) = &self.storage else {
                    return HttpResponse::text(400, "No database configured\n");
                };
                let (profiles, taken) = {
                    let storage = storage.lock().expect("no panic holds this lock");
                    let taken = storage
                        .all_profiles()
                        .unwrap_or_default()
                        .iter()
                        .any(|(_, n)| n.to_lowercase() == name.to_lowercase());
                    (storage.profiles_of(id as i64).unwrap_or_default(), taken)
                };
                if taken {
                    return HttpResponse::text(400, "That name is taken\n");
                }
                let online = self
                    .online
                    .lock()
                    .expect("no panic holds this lock")
                    .iter()
                    .any(|p| p.account == Some(account));
                if online {
                    return HttpResponse::text(
                        400,
                        "The player is online; rename when they are not\n",
                    );
                }
                let Some((profile, _, _)) = fields
                    .get("slot")
                    .and_then(|s| s.parse::<usize>().ok())
                    .and_then(|s| profiles.get(s).cloned())
                else {
                    return HttpResponse::text(404, "No such profile\n");
                };
                // A PES5-family client sends and shows a name of at most 16
                // bytes (`CREATE_NAME_LEN`); PES6's field is 48.
                let pes5 = storage
                    .lock()
                    .expect("no panic holds this lock")
                    .profile_titles()
                    .unwrap_or_default()
                    .iter()
                    .any(|(p, t)| *p == profile && pes_world::records::ranking_pool(t) == "pes5");
                if pes5 && name.len() > pes_era_fixedbinary::CREATE_NAME_LEN {
                    return HttpResponse::text(400, "A PES5 name of 1 to 16 bytes\n");
                }
                if let Some(rt) = &self.runtime {
                    rt.try_send(RuntimeMsg::Command(Command::AdminRenameProfile {
                        profile: ProfileId(profile),
                        name: name.clone(),
                    }));
                }
                self.audit(
                    session,
                    "rename-profile",
                    &format!("profile {profile}"),
                    &name,
                );
            }
            "delete-profile" => {
                if let (Some(events), Some(storage)) = (&self.events, &self.storage) {
                    if let Some(slot) = fields.get("slot").and_then(|s| s.parse::<usize>().ok()) {
                        let profiles = storage
                            .lock()
                            .expect("no panic holds this lock")
                            .profiles_of(id as i64)
                            .unwrap_or_default();
                        if let Some((profile, _, _)) = profiles.get(slot) {
                            let event = Event::ProfileDeleted {
                                profile: ProfileId(*profile),
                                user: account,
                            };
                            let _ = events.try_send(vec![event]);
                        }
                    }
                }
            }
            _ => return HttpResponse::text(404, "Not found\n"),
        }
        HttpResponse::redirect(&format!("/admin/accounts/{id}"))
    }
}

// --- Reaching the live game World, and the moderation views -------------
//
/// The connections whose address the access policy now refuses.
fn connections_from_banned_addresses(
    online: &[pes_world::world::OnlinePlayer],
    access: &pes_era_fixedbinary::access::AccessPolicy,
) -> Vec<ConnId> {
    online
        .iter()
        .filter(|p| p.address.is_some_and(|ip| access.is_banned(ip)))
        .map(|p| p.conn)
        .collect()
}

// The panel and the game runtimes share one process. `online` and `rooms`
// are the World-to-panel direction, refreshed by the observer in `main.rs`;
// `runtime` is the other direction, a queue the panel drops a `Command` on
// for the World to pick up on its next turn. Neither call blocks: a panel
// request answers from the last published snapshot and fires the command
// without waiting for it to apply, the same way a game connection's own
// commands are queued rather than awaited.
impl WebApp {
    pub(crate) fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    /// Record one admin action, admin identified by account id since that is
    /// all a session carries. Best-effort: a panel with no database still
    /// takes the action, it just is not written to the audit log.
    pub(crate) fn audit(&self, session: &Session, action: &str, target: &str, detail: &str) {
        let Some(storage) = &self.storage else { return };
        let admin = session
            .account
            .map(|a| format!("account {}", a.get()))
            .unwrap_or_else(|| "unknown".into());
        let _ = storage
            .lock()
            .expect("no panic holds this lock")
            .audit_log_add(self.now(), &admin, action, target, detail);
    }

    /// Hand a command to the World, or to the test sink that stands in for it.
    /// False when nothing runs the game, so a page never reports an action
    /// that went nowhere.
    pub(crate) fn submit_admin_command(&self, command: Command) -> bool {
        if let Some(sink) = &self.group_sink {
            sink.lock().expect("no panic holds this lock").push(command);
            return true;
        }
        match &self.runtime {
            Some(rt) => rt.try_send(RuntimeMsg::Command(command)),
            None => false,
        }
    }

    /// End every live connection on `account`. Fired and forgotten, like
    /// every other command this panel submits to the runtime: the World
    /// applies it on its next turn, and the panel has nothing to wait for.
    fn disconnect_account(&self, account: UserId) {
        if let Some(rt) = &self.runtime {
            rt.try_send(RuntimeMsg::Command(Command::AdminDisconnectAccount {
                account,
            }));
        }
    }

    fn admin_kick(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if let Some(conn) = fields.get("conn").and_then(|c| c.parse::<u64>().ok()) {
            if let Some(rt) = &self.runtime {
                rt.try_send(RuntimeMsg::Command(Command::AdminKickConn {
                    conn: ConnId(conn),
                }));
            }
            self.audit(session, "kick", &format!("connection {conn}"), "");
        }
        HttpResponse::redirect("/admin")
    }

    /// Mute the account behind `conn`'s chat for `minutes` (default 10).
    /// Named by connection, like a kick, because that is what the online
    /// list offers to click on; the World keys the mute on the account so it
    /// follows every connection that account has open.
    fn admin_mute(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let account = fields
            .get("account")
            .and_then(|a| a.parse::<u32>().ok())
            .map(UserId);
        let minutes: i64 = fields
            .get("minutes")
            .and_then(|m| m.parse().ok())
            .unwrap_or(10);
        if let Some(account) = account {
            let until = self.now() + minutes.max(1) * 60;
            if let Some(rt) = &self.runtime {
                rt.try_send(RuntimeMsg::Command(Command::AdminMuteAccount {
                    account,
                    until,
                }));
            }
            self.audit(
                session,
                "mute",
                &format!("account {}", account.get()),
                &format!("{minutes} minutes"),
            );
        }
        HttpResponse::redirect("/admin")
    }

    fn admin_unmute(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if let Some(account) = fields
            .get("account")
            .and_then(|a| a.parse::<u32>().ok())
            .map(UserId)
        {
            if let Some(rt) = &self.runtime {
                rt.try_send(RuntimeMsg::Command(Command::AdminUnmuteAccount { account }));
            }
            self.audit(session, "unmute", &format!("account {}", account.get()), "");
        }
        HttpResponse::redirect("/admin")
    }

    /// Who is online and what the server is doing, extended with a kick
    /// button and a mute form per row.
    fn online_rows_with_actions(
        &self,
        session: &Session,
        players: &[pes_world::world::OnlinePlayer],
    ) -> String {
        players
            .iter()
            .map(|p| {
                let mute = p
                    .account
                    .map(|a| {
                        format!(
                            "<form method=\"post\" action=\"/admin/online/mute\" style=\"display:inline\">{csrf}\
                             <input type=\"hidden\" name=\"account\" value=\"{a}\">\
                             <input type=\"number\" name=\"minutes\" value=\"10\" style=\"width:4em\">\
                             <button type=\"submit\">Mute</button></form>",
                            csrf = csrf_field(session),
                            a = a.get(),
                        )
                    })
                    .unwrap_or_default();
                let ban = p
                    .address
                    .map(|ip| {
                        format!(
                            "<form method=\"post\" action=\"/admin/ipbans/add\" style=\"display:inline\">{csrf}\
                             <input type=\"hidden\" name=\"address\" value=\"{ip}\">\
                             <button type=\"submit\" class=\" btn-danger\">Ban address</button></form>",
                            csrf = csrf_field(session),
                        )
                    })
                    .unwrap_or_default();
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td>\
                     <td><form method=\"post\" action=\"/admin/online/kick\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"conn\" value=\"{conn}\">\
                     <button type=\"submit\" class=\" btn-danger\">Kick</button></form>{mute}{ban}</td></tr>",
                    esc(p.title.as_str()),
                    esc(&p.name),
                    esc(p.lobby.as_deref().unwrap_or("")),
                    esc(p.room.as_deref().unwrap_or("")),
                    if p.playing { "playing" } else { "" },
                    p.address.map(|ip| ip.to_string()).unwrap_or_default(),
                    csrf = csrf_field(session),
                    conn = p.conn.get(),
                )
            })
            .collect()
    }

    fn admin_rooms_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let rooms = self.rooms.lock().expect("no panic holds this lock").clone();
        let wanted = ui::game_wanted(&form_fields(query));
        let present = ui::games_present(rooms.iter().map(|r| r.title.as_str()));
        let rows: String = rooms
            .iter()
            .filter(|r| wanted.is_none_or(|w| w == r.title))
            .map(|r| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}-{}</td><td>{}</td><td>{}</td>\
                     <td><form method=\"post\" action=\"/admin/rooms/close\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"lobby\" value=\"{lobby}\">\
                     <input type=\"hidden\" name=\"room\" value=\"{room}\">\
                     <button type=\"submit\">Close</button></form>\
                     <form method=\"post\" action=\"/admin/rooms/end-match\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"lobby\" value=\"{lobby}\">\
                     <input type=\"hidden\" name=\"room\" value=\"{room}\">\
                     <button type=\"submit\" class=\" btn-danger\">End match (no contest)</button></form></td></tr>",
                    esc(&ui::game_name(r.title.as_str())),
                    esc(&r.lobby_name),
                    esc(&r.name),
                    r.occupants.len(),
                    esc(&format!("{:?}", r.phase)),
                    r.score.home,
                    r.score.away,
                    if r.phase == pes_world::model::MatchPhase::Playing {
                        format!("{}' (state {})", r.clock, r.state)
                    } else {
                        String::new()
                    },
                    r.match_time.map(|t| t.to_string()).unwrap_or_default(),
                    csrf = csrf_field(session),
                    lobby = r.lobby.get(),
                    room = r.room.get(),
                )
            })
            .collect();
        let scheduled = match self.shutdown.get() {
            Some(at) => format!(
                "<p>Shutdown scheduled at {} UTC.</p>\
                 <form method=\"post\" action=\"/admin/shutdown/cancel\">{csrf}<button type=\"submit\">Cancel it</button></form>",
                crate::ops::hh_mm(at),
                csrf = csrf_field(session),
            ),
            None => String::new(),
        };
        let body = format!(
            "<div class=\"card\"><h2>Rooms</h2>{filter}\
             <table><tr><th>Game</th><th>Lobby</th><th>Room</th><th>Occupants</th><th>Phase</th>\
             <th>Score</th><th>Clock</th><th>Match time</th><th></th></tr>{rows}</table></div>\
             <div class=\"card\"><h2>Tell every player</h2>\
             <form method=\"post\" action=\"/admin/broadcast\">{csrf}\
             <input type=\"text\" name=\"text\" maxlength=\"126\" required><button type=\"submit\">Send now</button></form></div>\
             <div class=\"card\"><h2>Mail a player</h2>\
             <p>From the server, with no sender, to the player of that name (online or not).</p>\
             <form method=\"post\" action=\"/admin/mail\">{csrf}\
             <label>Player <input type=\"text\" name=\"to\" required></label>\
             <label>Subject <input type=\"text\" name=\"subject\" maxlength=\"64\" required></label>\
             <label>Text <textarea name=\"body\" maxlength=\"512\" required></textarea></label>\
             <button type=\"submit\">Send</button></form></div>\
             <div class=\"card\"><h2>Email every opted-in player</h2>\
             <p>To each verified address whose player turned server announcements on.</p>\
             <form method=\"post\" action=\"/admin/mass-email\">{csrf}\
             <label>Subject <input type=\"text\" name=\"subject\" maxlength=\"200\" required></label>\
             <label>Text <textarea name=\"body\" maxlength=\"20000\" required></textarea></label>\
             <button type=\"submit\">Send</button></form></div>\
             <div class=\"card\"><h2>Stuck competition</h2>\
             <p>Each game has its own copy of a cup. <em>End qualifying</em> starts the playoff from the table \
             as it stands (needs every place taken and a match played); <em>Reset</em> cancels the cup, tells \
             its entrants it is over and opens it for entries again. A cup whose qualifying sits unchanged for \
             six hours is closed the same way without an operator.</p>\
             <form method=\"post\" action=\"/admin/competitions\">{csrf}\
             <label>Game <select name=\"title\">{title_options}</select></label>\
             <label>Cup id <input type=\"number\" name=\"compe\" min=\"1\" required></label>\
             <label>Action <select name=\"action\"><option value=\"close\">End qualifying</option>\
             <option value=\"reset\">Reset</option></select></label>\
             <button type=\"submit\">Apply</button></form></div>\
             <div class=\"card\"><h2>Scheduled shutdown</h2>{scheduled}\
             <p>Players are warned when it is set and every five minutes until then; at the time the \
             server shuts down as on <code>SIGTERM</code>, grace period included.</p>\
             <form method=\"post\" action=\"/admin/shutdown\">{csrf}\
             <label>At (HH:MM, UTC) <input type=\"text\" name=\"at\" placeholder=\"23:30\" required></label>\
             <button type=\"submit\">Schedule</button></form></div>",
            csrf = csrf_field(session),
            filter = ui::game_filter("/admin/rooms", &present, wanted, &[]),
            title_options = Title::ALL
                .iter()
                .filter(|t| crate::client_config::serves_title(&self.config, **t))
                .map(|t| {
                    format!(
                        "<option value=\"{}\">{}</option>",
                        esc(t.as_str()),
                        esc(ui::short_title(*t))
                    )
                })
                .collect::<String>(),
        );
        HttpResponse::html(200, page("Rooms", session, None, &body))
    }

    /// Post a line to every player now, from the server.
    fn admin_broadcast(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(text) = fields
            .get("text")
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
        else {
            return HttpResponse::text(400, "Nothing to send\n");
        };
        let Some(rt) = &self.runtime else {
            return HttpResponse::text(503, "No game World is running\n");
        };
        rt.notify(text.clone());
        self.audit(session, "broadcast", "", &text);
        HttpResponse::redirect("/admin/rooms")
    }

    /// Schedule a graceful shutdown at the next `HH:MM` (UTC): players are
    /// warned now and every five minutes until then.
    fn admin_schedule_shutdown(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let now = crate::ops::unix_now();
        let Some(at) = fields
            .get("at")
            .and_then(|t| crate::ops::next_time_of_day(t, now))
        else {
            return HttpResponse::text(400, "A shutdown time is HH:MM, UTC\n");
        };
        self.shutdown.set(Some(at));
        self.audit(session, "schedule-shutdown", &crate::ops::hh_mm(at), "");
        HttpResponse::redirect("/admin/rooms")
    }

    fn admin_cancel_shutdown(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if self.shutdown.get().is_some() {
            self.shutdown.set(None);
            if let Some(rt) = &self.runtime {
                rt.notify("The scheduled shutdown is cancelled.");
            }
            self.audit(session, "cancel-shutdown", "", "");
        }
        HttpResponse::redirect("/admin/rooms")
    }

    fn admin_close_room(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if let (Some(lobby), Some(room)) = (
            fields.get("lobby").and_then(|l| l.parse::<u16>().ok()),
            fields.get("room").and_then(|r| r.parse::<i32>().ok()),
        ) {
            if let Some(rt) = &self.runtime {
                rt.try_send(RuntimeMsg::Command(Command::AdminCloseRoom {
                    lobby: LobbyId(lobby),
                    room: RoomId(room),
                }));
            }
            self.audit(
                session,
                "close-room",
                &format!("lobby {lobby} room {room}"),
                "",
            );
        }
        HttpResponse::redirect("/admin/rooms")
    }

    /// End a stuck competition's qualifying or reset it. See
    /// [`pes_world::competition::CompetitionAdmin`].
    fn admin_competition(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        use pes_world::competition::CompetitionAdmin;
        let action = match fields.get("action").map(String::as_str) {
            Some("close") => CompetitionAdmin::CloseQualifying,
            Some("reset") => CompetitionAdmin::Reset,
            Some("accept-report") => CompetitionAdmin::AcceptReport(
                fields
                    .get("report")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0),
            ),
            Some("void-report") => CompetitionAdmin::VoidReport(
                fields
                    .get("report")
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(0),
            ),
            _ => return HttpResponse::text(400, "Unknown action\n"),
        };
        let (Some(title), Some(compe)) = (
            fields.get("title").and_then(|t| Title::from_str(t)),
            fields.get("compe").and_then(|c| c.parse::<u32>().ok()),
        ) else {
            return HttpResponse::text(400, "Unknown game or cup\n");
        };
        if let Some(rt) = &self.runtime {
            rt.try_send(RuntimeMsg::Command(Command::AdminCompetition {
                title,
                compe,
                action,
            }));
        }
        self.audit(
            session,
            "competition",
            &format!("{} cup {compe}", title.as_str()),
            &format!("{action:?}"),
        );
        if matches!(
            action,
            CompetitionAdmin::AcceptReport(_) | CompetitionAdmin::VoidReport(_)
        ) {
            return HttpResponse::redirect("/admin/competition-reports");
        }
        HttpResponse::redirect("/admin/rooms")
    }

    /// Disputed and rejected competition match reports, with the raw reports
    /// and the operator's accept and void actions (the same
    /// `/admin/competitions` form as the stuck-cup actions).
    fn admin_competition_reports_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(storage) = &self.storage else {
            return HttpResponse::html(
                200,
                page(
                    "Competition reports",
                    session,
                    None,
                    "<p>No database configured.</p>",
                ),
            );
        };
        let all = crate::web_competitions::load(&storage.lock().expect("no panic holds this lock"));
        let body = crate::web_competitions::admin_body(
            &all,
            &csrf_field(session),
            ui::game_wanted(&form_fields(query)),
        );
        HttpResponse::html(200, page("Competition reports", session, None, &body))
    }

    fn admin_end_match(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if let (Some(lobby), Some(room)) = (
            fields.get("lobby").and_then(|l| l.parse::<u16>().ok()),
            fields.get("room").and_then(|r| r.parse::<i32>().ok()),
        ) {
            if let Some(rt) = &self.runtime {
                rt.try_send(RuntimeMsg::Command(Command::AdminEndMatch {
                    lobby: LobbyId(lobby),
                    room: RoomId(room),
                }));
            }
            self.audit(
                session,
                "end-match",
                &format!("lobby {lobby} room {room}"),
                "no contest",
            );
        }
        HttpResponse::redirect("/admin/rooms")
    }

    /// Set a recorded match's score or delete it (`Command::AdminEditMatch`).
    fn admin_edit_match(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(storage) = &self.storage else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let Some(id) = fields.get("match").and_then(|m| m.parse::<u64>().ok()) else {
            return HttpResponse::text(400, "No match\n");
        };
        let match_id = pes_world::ids::MatchId(id);
        let edit = if fields.contains_key("delete") {
            pes_world::world::MatchEdit::Delete { match_id }
        } else {
            let goals = |k: &str| {
                fields
                    .get(k)
                    .and_then(|v| v.trim().parse::<u8>().ok())
                    .filter(|g| *g <= 99)
            };
            let (Some(home), Some(away)) = (goals("home"), goals("away")) else {
                return HttpResponse::text(400, "Scores from 0 to 99\n");
            };
            // Both regular-time boxes, or neither; a blank pair keeps the
            // whole score in the first half.
            let regular = match (goals("regular_home"), goals("regular_away")) {
                (Some(h), Some(a)) => Some((h, a)),
                _ => None,
            };
            pes_world::world::MatchEdit::Score {
                match_id,
                home,
                away,
                regular,
            }
        };
        let history = {
            let storage = storage.lock().expect("no panic holds this lock");
            let Some(record) = storage.match_record(id).ok().flatten() else {
                return HttpResponse::text(404, "No such match\n");
            };
            let players: Vec<i32> = record.participants().iter().map(|p| p.get()).collect();
            storage.matches_of(&players).unwrap_or_default()
        };
        if let Some(rt) = &self.runtime {
            rt.try_send(RuntimeMsg::Command(Command::AdminEditMatch {
                edit,
                history,
            }));
        }
        self.audit(
            session,
            "edit-match",
            &format!("match {id}"),
            if fields.contains_key("delete") {
                "deleted"
            } else {
                "score"
            },
        );
        HttpResponse::redirect("/admin/matches")
    }

    /// The game each profile was last played on, by profile id. A match
    /// record carries no title of its own (INFERRED: a profile id belongs to
    /// one title's account, and the title it was last played on is the
    /// closest the stored data gets), so a match is labelled by its home
    /// side's profile.
    fn match_game_labels(
        storage: &pes_storage_sqlite::SqliteStorage,
    ) -> HashMap<i32, (String, String)> {
        storage
            .profile_titles()
            .unwrap_or_default()
            .into_iter()
            .map(|(p, t)| {
                let label = pes_proto::Title::from_str(&t)
                    .map_or_else(|| t.clone(), |t| ui::short_title(t).to_string());
                (p, (t, label))
            })
            .collect()
    }

    fn admin_matches_page(&self, session: &Session, query: &str) -> HttpResponse {
        const PER_PAGE: usize = 50;
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(storage) = &self.storage else {
            return HttpResponse::html(
                200,
                page("Matches", session, None, "<p>No database configured.</p>"),
            );
        };
        let params = form_fields(query);
        let game = params.get("game").cloned().unwrap_or_default();
        let page_no = params
            .get("page")
            .and_then(|p| p.parse::<u32>().ok())
            .filter(|p| *p >= 1)
            .unwrap_or(1);
        let storage = storage.lock().expect("no panic holds this lock");
        let labels = Self::match_game_labels(&storage);
        let mut matches = storage.recent_matches(200).unwrap_or_default();
        drop(storage);
        matches.sort_by_key(|m| std::cmp::Reverse(m.date));
        let game_of = |m: &pes_world::records::MatchRecord| {
            labels
                .get(&m.home.profile.get())
                .cloned()
                .unwrap_or_else(|| (String::new(), "Unknown".to_string()))
        };
        let mut present: Vec<(String, String)> = Vec::new();
        for m in &matches {
            let g = game_of(m);
            if !present.contains(&g) {
                present.push(g);
            }
        }
        present.sort_by(|a, b| a.1.cmp(&b.1));
        let shown: Vec<&pes_world::records::MatchRecord> = matches
            .iter()
            .filter(|m| game.is_empty() || game_of(m).0 == game)
            .collect();
        let skip = (page_no as usize - 1) * PER_PAGE;
        let has_next = shown.len() > skip + PER_PAGE;
        let goals = |side: &pes_world::records::MatchSide| {
            side.goals.iter().map(|g| u32::from(*g)).sum::<u32>()
        };
        let rows: String = shown
            .iter()
            .skip(skip)
            .take(PER_PAGE)
            .map(|m| {
                let id = m.match_id.get();
                format!(
                    "<tr><td>{id}</td><td>{game}</td><td>{when}</td><td>{home}</td><td>{away}</td>\
                     <td>{hg}-{ag}</td><td>{reason:?}</td>\
                     <td><a class=\"btn\" style=\"margin-right:0.4rem\" href=\"/admin/matches/edit?match={id}\">Edit</a>\
                     <form method=\"post\" action=\"/admin/matches/edit\" \
                     onsubmit=\"return confirm('Delete this match?')\">{csrf}\
                     <input type=\"hidden\" name=\"match\" value=\"{id}\">\
                     <input type=\"hidden\" name=\"delete\" value=\"1\">\
                     <button type=\"submit\" class=\"btn-danger\">Delete</button></form></td></tr>",
                    game = esc(&game_of(m).1),
                    when = if m.date > 0 { utc_time(m.date) } else { String::new() },
                    home = esc(&m.home.name),
                    away = esc(&m.away.name),
                    hg = goals(&m.home),
                    ag = goals(&m.away),
                    reason = m.reason,
                    csrf = csrf_field(session),
                )
            })
            .collect();
        let options: String = present
            .iter()
            .map(|(key, label)| {
                format!(
                    "<option value=\"{}\"{}>{}</option>",
                    esc(key),
                    if *key == game { " selected" } else { "" },
                    esc(label)
                )
            })
            .collect();
        let base = if game.is_empty() {
            "/admin/matches".to_string()
        } else {
            format!("/admin/matches?game={}", esc(&game))
        };
        let table = if rows.is_empty() {
            "<p class=\"muted\">No matches recorded.</p>".to_string()
        } else {
            format!(
                "<table><tr><th>Match</th><th>Game</th><th>Played (UTC)</th><th>Home</th><th>Away</th>\
                 <th>Score</th><th>Result</th><th></th></tr>{rows}</table>"
            )
        };
        let body = format!(
            "<div class=\"card\"><h2>Recent matches</h2>\
             {games}<p class=\"muted\">The game is the one the home player's profile was last played on.</p>\
             <form class=\"filter\" method=\"get\" action=\"/admin/matches\">\
             <label>Game <select name=\"game\"><option value=\"\">All games</option>{options}</select></label>\
             <button type=\"submit\">Filter</button></form>{table}{pager}</div>\
             <p class=\"muted\">Setting a score or deleting a match recounts both players from their stored \
             matches this season; the rating moves by that match's changed step.</p>",
            games = ui::games_line("Every game"),
            pager = ui::pager(&base, "page", page_no, has_next),
        );
        HttpResponse::html(200, page("Matches", session, None, &body))
    }

    /// `GET /admin/matches/edit?match=ID`: the score form for one match.
    fn admin_match_edit_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(storage) = &self.storage else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let Some(id) = form_fields(query)
            .get("match")
            .and_then(|m| m.parse::<u64>().ok())
        else {
            return HttpResponse::text(400, "No match\n");
        };
        let storage = storage.lock().expect("no panic holds this lock");
        let Some(m) = storage.match_record(id).ok().flatten() else {
            return HttpResponse::text(404, "No such match\n");
        };
        let game = Self::match_game_labels(&storage)
            .get(&m.home.profile.get())
            .map_or_else(|| "Unknown".to_string(), |g| g.1.clone());
        drop(storage);
        let goals = |side: &pes_world::records::MatchSide| {
            side.goals.iter().map(|g| u32::from(*g)).sum::<u32>()
        };
        let regular = |home: bool| {
            m.extra.as_ref().map_or(String::new(), |e| {
                if home {
                    e.regular_time.0.to_string()
                } else {
                    e.regular_time.1.to_string()
                }
            })
        };
        let body = format!(
            "<div class=\"card\"><h2>Match {id}</h2>\
             <p class=\"muted\">{game}, {when}. {home} against {away}.</p>\
             <form method=\"post\" action=\"/admin/matches/edit\">{csrf}\
             <input type=\"hidden\" name=\"match\" value=\"{id}\">\
             <label>Home goals (final score)<input type=\"number\" name=\"home\" min=\"0\" max=\"99\" value=\"{hg}\" required></label>\
             <label>Away goals (final score)<input type=\"number\" name=\"away\" min=\"0\" max=\"99\" value=\"{ag}\" required></label>\
             <label>Home goals at the end of regular time<input type=\"number\" name=\"regular_home\" min=\"0\" max=\"99\" value=\"{rh}\"></label>\
             <label>Away goals at the end of regular time<input type=\"number\" name=\"regular_away\" min=\"0\" max=\"99\" value=\"{ra}\"></label>\
             <p class=\"muted\">The final score includes extra time; the difference from the regular-time \
             goals is extra time. Leave both regular-time boxes blank to put the whole score in the first half. \
             Saving recounts both players' records.</p>\
             <button type=\"submit\">Save score</button></form>\
             <p><a href=\"/admin/matches\">Back to matches</a></p></div>",
            game = esc(&game),
            when = if m.date > 0 { utc_time(m.date) } else { "no date".to_string() },
            home = esc(&m.home.name),
            away = esc(&m.away.name),
            csrf = csrf_field(session),
            hg = goals(&m.home),
            ag = goals(&m.away),
            rh = regular(true),
            ra = regular(false),
        );
        HttpResponse::html(200, page("Edit match", session, None, &body))
    }

    /// Each title's lobbies, editable, and the server's name.
    fn admin_lobbies_page(&self, session: &Session) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let board = self
            .lobbies
            .lock()
            .expect("no panic holds this lock")
            .clone();
        let mut titles: Vec<pes_proto::Title> = Vec::new();
        for l in &board {
            if !titles.contains(&l.title) {
                titles.push(l.title);
            }
        }
        let cards: String = titles
            .iter()
            .map(|title| {
                let rows: String = board
                    .iter()
                    .filter(|l| l.title == *title)
                    .enumerate()
                    .map(|(i, l)| {
                        format!(
                            "<tr><td><input type=\"hidden\" name=\"id_{i}\" value=\"{id}\">\
                             <input type=\"text\" name=\"name_{i}\" value=\"{name}\" required></td>\
                             <td><input type=\"number\" name=\"capacity_{i}\" min=\"1\" value=\"{cap}\"></td>\
                             <td><input type=\"number\" name=\"max_rooms_{i}\" min=\"1\" value=\"{rooms}\"></td>\
                             <td>{occ} players, {open} rooms</td>\
                             <td><label><input type=\"checkbox\" name=\"remove_{i}\" value=\"1\"> Remove</label></td></tr>",
                            id = l.id.get(),
                            name = esc(&l.name),
                            cap = l.capacity,
                            rooms = l.max_rooms,
                            occ = l.occupants,
                            open = l.rooms,
                        )
                    })
                    .collect();
                format!(
                    "<div class=\"card\"><h2>{title}</h2><form method=\"post\" action=\"/admin/lobbies\">{csrf}\
                     <input type=\"hidden\" name=\"title\" value=\"{key}\">\
                     <table><tr><th>Name</th><th>Players</th><th>Rooms</th><th>Now</th><th></th></tr>{rows}\
                     <tr><td><input type=\"text\" name=\"new_name\" placeholder=\"new lobby\"></td>\
                     <td><input type=\"number\" name=\"new_capacity\" min=\"1\" value=\"100\"></td>\
                     <td><input type=\"number\" name=\"new_max_rooms\" min=\"1\" value=\"40\"></td><td></td><td></td></tr>\
                     </table><button type=\"submit\">Save</button></form></div>",
                    title = esc(ui::short_title(*title)),
                    key = title.as_str(),
                    csrf = csrf_field(session),
                )
            })
            .collect();
        let name = self
            .access
            .as_ref()
            .map(|a| a.server_name())
            .unwrap_or_default();
        let body = format!(
            "<div class=\"card\"><h2>Server name</h2>\
             <p>The name the PES5/PES6 server list shows. Kept for the next start.</p>\
             <form method=\"post\" action=\"/admin/settings/server-name\">{csrf}\
             <input type=\"text\" name=\"name\" maxlength=\"32\" value=\"{name}\" required>\
             <button type=\"submit\">Save</button></form></div>\
             <p class=\"muted\">Lobby changes take effect at once and are kept for the next start. A lobby \
             with anyone in it, or a room, cannot be removed.</p>{cards}",
            csrf = csrf_field(session),
            name = esc(&name),
        );
        HttpResponse::html(200, page("Lobbies", session, None, &body))
    }

    fn admin_edit_lobbies(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(title) = fields
            .get("title")
            .and_then(|t| pes_proto::Title::from_str(t))
        else {
            return HttpResponse::text(400, "No such game\n");
        };
        let board = self
            .lobbies
            .lock()
            .expect("no panic holds this lock")
            .clone();
        let number = |k: &str, default: u64| {
            fields
                .get(k)
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(default)
        };
        let mut edits = Vec::new();
        for i in 0.. {
            let Some(id) = fields
                .get(&format!("id_{i}"))
                .and_then(|v| v.parse::<u16>().ok())
            else {
                break;
            };
            let current = board.iter().find(|l| l.id.get() == id && l.title == title);
            if fields.get(&format!("remove_{i}")).is_some() {
                if let Some(l) = current.filter(|l| l.occupants > 0 || l.rooms > 0) {
                    return HttpResponse::text(
                        400,
                        format!("Cannot remove {}: it is not empty\n", l.name),
                    );
                }
                continue;
            }
            let name = fields
                .get(&format!("name_{i}"))
                .map(|n| n.trim().to_string())
                .unwrap_or_default();
            if name.is_empty() {
                return HttpResponse::text(400, "A lobby needs a name\n");
            }
            edits.push(pes_world::world::LobbyEdit {
                id: Some(pes_world::ids::LobbyId(id)),
                name,
                capacity: number(&format!("capacity_{i}"), 100).clamp(1, u64::from(u16::MAX))
                    as u16,
                max_rooms: number(&format!("max_rooms_{i}"), 40).clamp(1, 1000) as usize,
                type_code: None,
                flags: current.map(|l| l.flags).unwrap_or_default(),
            });
        }
        if let Some(name) = fields
            .get("new_name")
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
        {
            edits.push(pes_world::world::LobbyEdit {
                id: None,
                name,
                capacity: number("new_capacity", 100).clamp(1, u64::from(u16::MAX)) as u16,
                max_rooms: number("new_max_rooms", 40).clamp(1, 1000) as usize,
                type_code: None,
                flags: Default::default(),
            });
        }
        if edits.is_empty() {
            return HttpResponse::text(400, "A game needs at least one lobby\n");
        }
        if let Some(rt) = &self.runtime {
            rt.try_send(RuntimeMsg::Command(Command::AdminEditLobbies {
                title,
                lobbies: edits,
            }));
        }
        self.audit(session, "lobbies", title.as_str(), "");
        HttpResponse::redirect("/admin/lobbies")
    }

    fn admin_set_server_name(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(name) = fields
            .get("name")
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty() && n.len() <= 32)
        else {
            return HttpResponse::text(400, "A name of 1 to 32 bytes\n");
        };
        if let Some(access) = &self.access {
            access.set_server_name(&name);
        }
        if let Some(rt) = &self.runtime {
            rt.try_send(RuntimeMsg::Command(Command::AdminSaveServerName {
                name: name.clone(),
            }));
        }
        self.audit(session, "server-name", &name, "");
        HttpResponse::redirect("/admin/lobbies")
    }

    /// The process, its log's last lines and the switches flipped at run
    /// time.
    fn admin_server_page(
        &self,
        session: &Session,
        query: &str,
        flash: Option<&str>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(view) = &self.ops_view else {
            return HttpResponse::html(
                200,
                page(
                    "Server",
                    session,
                    None,
                    "<p>Not available in this process.</p>",
                ),
            );
        };
        let lines = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == "lines")
            .and_then(|(_, v)| v.parse::<usize>().ok())
            .unwrap_or(crate::ops_view::LOG_TAIL_DEFAULT)
            .clamp(
                crate::ops_view::LOG_TAIL_MIN,
                crate::ops_view::LOG_LINES_KEPT,
            );
        let f = view.figures();
        let switch = |name: &str, label: &str, on: bool| {
            format!(
                "<form method=\"post\" action=\"/admin/server/switch\" style=\"display:inline\">{csrf}\
                 <input type=\"hidden\" name=\"{name}\" value=\"{next}\">\
                 <button type=\"submit\">{label}: {state}, turn {turn}</button></form> ",
                csrf = csrf_field(session),
                next = if on { "0" } else { "1" },
                state = if on { "on" } else { "off" },
                turn = if on { "off" } else { "on" },
            )
        };
        let log: String = view
            .log
            .tail(lines)
            .iter()
            .map(|l| format!("{}\n", esc(l)))
            .collect();
        let body = format!(
            "<div class=\"card\"><h2>Process</h2><table>\
             <tr><td>Process id</td><td>{pid}</td></tr><tr><td>Started</td><td>{started}</td></tr>\
             <tr><td>Up</td><td>{h}:{m:02}:{s:02}</td></tr><tr><td>CPU</td><td>{cpu:.1}%</td></tr>\
             <tr><td>Memory</td><td>{rss} KiB</td></tr><tr><td>Command line</td><td><code>{cmd}</code></td></tr>\
             </table></div>\
             <div class=\"card\"><h2>Address</h2><p>Handed out: {address}.</p>\
             <form method=\"post\" action=\"/admin/server/address\">{csrf}\
             <button type=\"submit\">Detect the public address again</button></form>\
             <p class=\"muted\">Asks <code>{url}</code>; a new address goes into the PES5/PES6 server list at once, \
             everything else at the next start.</p></div>\
             <div class=\"card\"><h2>Switches</h2><p>Until the next restart.</p>{debug}{store}{roster}</div>\
             <div class=\"card\"><h2>Log</h2><form method=\"get\" action=\"/admin/server\">\
             <label>Lines <input type=\"number\" name=\"lines\" min=\"10\" max=\"5000\" value=\"{lines}\"></label>\
             <button type=\"submit\">Show</button></form><pre>{log}</pre></div>",
            pid = f.pid,
            started = utc_time(f.started),
            h = f.uptime_secs / 3600,
            m = f.uptime_secs / 60 % 60,
            s = f.uptime_secs % 60,
            cpu = f.cpu_percent,
            rss = f.rss_kib,
            cmd = esc(&f.command_line),
            debug = switch("debug", "Debug logging", view.debug()),
            csrf = csrf_field(session),
            address = esc(&self.access.as_ref().and_then(|a| a.advertised()).unwrap_or_else(|| self.config.advertise_ip.clone())),
            url = esc(&self.config.advertise_ip_url),
            store = switch(
                "store_settings",
                "Stored game settings",
                view.store_settings.load(std::sync::atomic::Ordering::Relaxed)
            ),
            roster = switch(
                "compare_roster",
                "Roster hash comparison",
                view.compare_roster.load(std::sync::atomic::Ordering::Relaxed)
            ),
        );
        HttpResponse::html(200, page("Server", session, flash, &body))
    }

    /// Ask for the public address again (`advertise_ip = "auto"`'s URL), once.
    fn admin_requery_address(
        &self,
        session: &mut Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        session.flash = Some(match crate::address::fetch(&self.config.advertise_ip_url) {
            Ok(ip) => {
                if let Some(access) = &self.access {
                    access.set_advertised(&ip.to_string());
                }
                self.audit(session, "address", &ip.to_string(), "");
                format!("Address detected: {ip}")
            }
            Err(e) => format!("The address could not be detected: {e}"),
        });
        HttpResponse::redirect("/admin/server")
    }

    /// Flip debug logging, stored settings or the roster comparison:
    /// `0`/`false`/`no` or `1`/`true`/`yes`.
    fn admin_server_switch(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(view) = &self.ops_view else {
            return HttpResponse::redirect("/admin/server");
        };
        let value = |k: &str| fields.get(k).and_then(|v| crate::ops_view::parse_switch(v));
        if let Some(on) = value("debug") {
            view.set_debug(on);
            self.audit(session, "debug", if on { "on" } else { "off" }, "");
        }
        let (store, roster) = (value("store_settings"), value("compare_roster"));
        if let Some(on) = store {
            view.store_settings
                .store(on, std::sync::atomic::Ordering::Relaxed);
            self.audit(session, "store-settings", if on { "on" } else { "off" }, "");
        }
        if let Some(on) = roster {
            view.compare_roster
                .store(on, std::sync::atomic::Ordering::Relaxed);
            self.audit(session, "compare-roster", if on { "on" } else { "off" }, "");
        }
        if store.is_some() || roster.is_some() {
            if let Some(rt) = &self.runtime {
                rt.try_send(RuntimeMsg::Command(Command::AdminSetSwitches {
                    store_settings: store,
                    compare_roster: roster,
                }));
            }
        }
        HttpResponse::redirect("/admin/server")
    }

    /// Every login with its address, and the addresses more than one account
    /// logged in from in the last `days` (default 5), each with a ban button.
    fn admin_logins_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(storage) = &self.storage else {
            return HttpResponse::html(
                200,
                page("Logins", session, None, "<p>No database configured.</p>"),
            );
        };
        let days = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == "days")
            .and_then(|(_, v)| v.parse::<i64>().ok())
            .filter(|d| (1..=365).contains(d))
            .unwrap_or(5);
        let since = crate::ops::unix_now() - days * 86_400;
        let (log, shared) = {
            let storage = storage.lock().expect("no panic holds this lock");
            (
                storage.login_log(200).unwrap_or_default(),
                storage.shared_login_addresses(since).unwrap_or_default(),
            )
        };
        let name_of = |account: u32| {
            self.identity
                .lock()
                .expect("no panic holds this lock")
                .account_row(UserId(account))
                .ok()
                .flatten()
                .map(|r| r.username.unwrap_or(r.display_name))
                .unwrap_or_else(|| format!("#{account}"))
        };
        let shared_rows: String = shared
            .iter()
            .map(|(address, accounts)| {
                let who: Vec<String> = accounts
                    .iter()
                    .map(|a| format!("<a href=\"/admin/accounts/{a}\">{}</a>", esc(&name_of(*a))))
                    .collect();
                format!(
                    "<tr><td>{address}</td><td>{who}</td><td><form method=\"post\" action=\"/admin/ipbans/add\" \
                     style=\"margin:0\">{csrf}<input type=\"hidden\" name=\"address\" value=\"{address}\">\
                     <input type=\"hidden\" name=\"reason\" value=\"several accounts\">\
                     <button type=\"submit\" class=\" btn-danger\">Ban address</button></form></td></tr>",
                    address = esc(address),
                    who = who.join(", "),
                    csrf = csrf_field(session),
                )
            })
            .collect();
        let log_rows: String = log
            .iter()
            .map(|(account, address, title, at, kind)| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td><a href=\"/admin/accounts/{account}\">{}</a></td><td>{}</td><td>{}</td></tr>",
                    utc_time(*at),
                    if kind == "logout" { "Logout" } else { "Login" },
                    esc(&name_of(*account)),
                    esc(address),
                    esc(&ui::game_name(title)),
                )
            })
            .collect();
        let body = format!(
            "<div class=\"card\"><h2>Addresses with more than one account</h2>\
             <form method=\"get\" action=\"/admin/logins\"><label>Days \
             <input type=\"number\" name=\"days\" min=\"1\" max=\"365\" value=\"{days}\"></label>\
             <button type=\"submit\">Show</button></form>\
             <table><tr><th>Address</th><th>Accounts</th><th></th></tr>{shared_rows}</table></div>\
             <div class=\"card\"><h2>Latest logins and logouts</h2>\
             <table><tr><th>When</th><th>Event</th><th>Account</th><th>Address</th><th>Game</th></tr>{log_rows}</table></div>",
        );
        HttpResponse::html(200, page("Logins", session, None, &body))
    }

    fn admin_chat_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(storage) = &self.storage else {
            return HttpResponse::html(
                200,
                page("Chat log", session, None, "<p>No database configured.</p>"),
            );
        };
        let search = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| *k == "q")
            .map(|(_, v)| v);
        let decoded = search.map(|s| s.replace('+', " ")).unwrap_or_default();
        let wanted = ui::game_wanted(&form_fields(query));
        let (lines, present) = {
            let db = storage.lock().expect("no panic holds this lock");
            (
                db.chat_log_for(Some(&decoded), wanted.map(|t| t.as_str()), 500)
                    .unwrap_or_default(),
                db.chat_log_titles().unwrap_or_default(),
            )
        };
        let present = ui::games_present(present.iter().map(String::as_str));
        let rows: String = lines
            .iter()
            .map(|l| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    utc_time(l.at),
                    esc(&ui::game_name(&l.title)),
                    esc(&l.scope),
                    esc(&l.from_name),
                    esc(&l.text),
                )
            })
            .collect();
        let body = format!(
            "<div class=\"card\"><h2>Chat log</h2>\
             {filter}<table><tr><th>When</th><th>Game</th><th>Scope</th><th>From</th><th>Text</th></tr>{rows}</table></div>",
            filter = ui::game_search_filter(
                "/admin/chat",
                &present,
                wanted,
                &decoded,
                "Search sender or text",
                "Search"
            ),
        );
        HttpResponse::html(200, page("Chat log", session, None, &body))
    }

    fn admin_ipbans_page(&self, session: &Session) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(access) = &self.access else {
            return HttpResponse::html(
                200,
                page("IP bans", session, None, "<p>Not available.</p>"),
            );
        };
        let rows: String = access
            .banned_entries()
            .iter()
            .map(|ip| esc(ip))
            .map(|ip| {
                format!(
                    "<tr><td>{ip}</td><td><form method=\"post\" action=\"/admin/ipbans/remove\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"address\" value=\"{ip}\">\
                     <button type=\"submit\">Unban</button></form></td></tr>",
                    csrf = csrf_field(session),
                )
            })
            .collect();
        let pinned_rows: String = access
            .pinned_accounts()
            .iter()
            .map(|(account, ip)| {
                format!(
                    "<tr><td>{account}</td><td>{ip}</td><td>\
                     <form method=\"post\" action=\"/admin/ipbans/unpin\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"account\" value=\"{account}\">\
                     <button type=\"submit\">Unpin</button></form></td></tr>",
                    account = account.get(),
                    csrf = csrf_field(session),
                )
            })
            .collect();
        let body = format!(
            "<div class=\"card\"><h2>IP bans</h2>\
             <form method=\"post\" action=\"/admin/ipbans/add\">{csrf}\
             <label>Address, prefix (a.b.c) or CIDR block (a.b.c.0/24) <input type=\"text\" name=\"address\" required></label>\
             <label>Reason <input type=\"text\" name=\"reason\"></label>\
             <button type=\"submit\" class=\" btn-danger\">Ban</button></form>\
             <table><tr><th>Address</th><th></th></tr>{rows}</table></div>\
             <div class=\"card\"><h2>Pinned accounts</h2>\
             <p>An account pinned by <code>[access] pin_login_ip</code> to the first address it logged in from \
             this process's lifetime. Unpinning lets its next login from any address pin it there instead - use \
             this for a player whose own address changed. Pins are in memory only and a restart clears every one.</p>\
             <table><tr><th>Account</th><th>Pinned address</th><th></th></tr>{pinned_rows}</table></div>\
             <div class=\"card\"><h2>User cap</h2>\
             <p>PES5/PES6 logins past this many players online are refused; zero is no cap. \
             Changed here until the next restart, which goes back to <code>[access] max_users</code>.</p>\
             <form method=\"post\" action=\"/admin/settings/max-users\">{csrf}\
             <label>Players <input type=\"number\" name=\"max_users\" min=\"0\" max=\"{limit}\" value=\"{max}\"></label>\
             <button type=\"submit\">Save</button></form></div>\
             <div class=\"card\"><h2>Maintenance mode</h2>\
             <p>{maintenance_state} While it is on, the PES5/PES6 news says the server is in maintenance, every game \
             connection is closed as it arrives, no room is opened or entered, and a player is disconnected once \
             their match is recorded. Until the next restart.</p>\
             <form method=\"post\" action=\"/admin/settings/maintenance\">{csrf}\
             <input type=\"hidden\" name=\"on\" value=\"{maintenance_next}\">\
             <button type=\"submit\">{maintenance_button}</button></form></div>",
            csrf = csrf_field(session),
            limit = pes_era_fixedbinary::access::MAX_USERS_LIMIT,
            max = access.max_users(),
            maintenance_state = if access.in_maintenance() { "On." } else { "Off." },
            maintenance_next = if access.in_maintenance() { "0" } else { "1" },
            maintenance_button = if access.in_maintenance() { "Turn off" } else { "Turn on" },
        );
        HttpResponse::html(200, page("IP bans", session, None, &body))
    }

    fn admin_unpin(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if let Some(account) = fields
            .get("account")
            .and_then(|a| a.parse::<u32>().ok())
            .map(UserId)
        {
            if let Some(access) = &self.access {
                access.unpin(account);
            }
            self.audit(session, "unpin", &format!("account {}", account.get()), "");
        }
        HttpResponse::redirect("/admin/ipbans")
    }

    /// Mail a player from the server (`Command::AdminSendMail`).
    fn admin_mail(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let field = |k: &str| {
            fields
                .get(k)
                .map(|v| v.trim().to_string())
                .unwrap_or_default()
        };
        let (to, subject, body) = (field("to"), field("subject"), field("body"));
        if to.is_empty() || subject.is_empty() || subject.len() > 64 || body.len() > 512 {
            return HttpResponse::text(
                400,
                "A player, a subject of up to 64 bytes and a text of up to 512\n",
            );
        }
        // The World sends nothing to a name nobody plays under; say so here,
        // where the operator can see it.
        let online = self
            .online
            .lock()
            .expect("no panic holds this lock")
            .iter()
            .any(|p| p.name.eq_ignore_ascii_case(&to));
        let stored = self.storage.as_ref().is_none_or(|s| {
            crate::web_public::is_known_name(&s.lock().expect("no panic holds this lock"), &to)
        });
        if !online && !stored {
            return HttpResponse::text(400, format!("No player is called {to}\n"));
        }
        if let Some(rt) = &self.runtime {
            let sent_at = crate::ops::unix_now().max(0) as u64;
            rt.try_send(RuntimeMsg::Command(Command::AdminSendMail {
                to: to.clone(),
                subject,
                body,
                sent_at,
            }));
        }
        self.audit(session, "mail", &to, "");
        HttpResponse::redirect("/admin/rooms")
    }

    /// Email a subject and text to every active account with a verified
    /// address that opted in. Sent one message per recipient on a thread of
    /// its own, since a relay takes a second or more per message and the
    /// panel should not wait on hundreds of them. A permanent refusal of an
    /// address (a 5xx to `RCPT TO`) unverifies it, so it is not mailed again
    /// until its player confirms it; any other failure leaves it alone.
    fn admin_mass_email(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if !self.config.email.enabled || self.config.email.smtp_host.is_empty() {
            return HttpResponse::text(503, "No [email] relay is configured\n");
        }
        let field = |k: &str| {
            fields
                .get(k)
                .map(|v| v.trim().to_string())
                .unwrap_or_default()
        };
        let (subject, body) = (field("subject"), field("body"));
        if subject.is_empty() || subject.len() > 200 || body.is_empty() || body.len() > 20_000 {
            return HttpResponse::text(
                400,
                "A subject of up to 200 bytes and a text of up to 20000\n",
            );
        }
        let recipients = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .announcement_recipients()
            .unwrap_or_default();
        let count = recipients.len();
        self.audit(
            session,
            "mass-email",
            &format!("{count} recipients"),
            &subject,
        );
        let identity = self.identity.clone();
        let config = self.config.email.clone();
        let body = format!(
            "{body}\n\nYou get this because server announcements by email are on for your \
             account on {}. Turn them off on your account page: {}/account",
            self.config.server_name,
            self.config.web_public_url(),
        );
        std::thread::spawn(move || {
            let (mut sent, mut bounced) = (0usize, 0usize);
            for (account, email) in recipients {
                match crate::mail::send(&config, &email, &subject, &body) {
                    Ok(()) => sent += 1,
                    Err(crate::mail::MailError::Recipient(reason)) => {
                        bounced += 1;
                        tracing::info!(account = account.get(), reason, "announcement bounced");
                        let _ = identity
                            .lock()
                            .expect("no panic holds this lock")
                            .mark_email_bounced(account);
                    }
                    Err(e) => {
                        tracing::warn!(account = account.get(), error = %e, "announcement not sent")
                    }
                }
            }
            tracing::info!(sent, bounced, "announcement email done");
        });
        HttpResponse::text(200, format!("Sending to {count} players\n"))
    }

    /// Turn maintenance mode on or off (not persisted): the access policy for
    /// the gate and new connections, the World for rooms and matches.
    fn admin_set_maintenance(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let on = fields.get("on").is_some_and(|v| v.trim() == "1");
        if let Some(access) = &self.access {
            access.set_maintenance(on);
        }
        if let Some(rt) = &self.runtime {
            rt.try_send(RuntimeMsg::Command(Command::AdminSetMaintenance { on }));
        }
        self.audit(session, "maintenance", if on { "on" } else { "off" }, "");
        HttpResponse::redirect("/admin/ipbans")
    }

    /// Change the PES5/PES6 user cap at run time (not persisted).
    fn admin_set_max_users(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(max) = fields
            .get("max_users")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|n| *n <= pes_era_fixedbinary::access::MAX_USERS_LIMIT)
        else {
            return HttpResponse::text(400, "The user cap is a number from 0 to 1000\n");
        };
        if let Some(access) = &self.access {
            access.set_max_users(max);
        }
        self.audit(session, "max-users", &max.to_string(), "");
        HttpResponse::redirect("/admin/ipbans")
    }

    fn admin_ipban_add(&self, session: &Session, fields: &HashMap<String, String>) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if let Some(address) = fields
            .get("address")
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
        {
            if pes_era_fixedbinary::access::BanRule::parse(&address).is_none() {
                return HttpResponse::text(
                    400,
                    "Not an address, a prefix (a.b.c) or a CIDR block (a.b.c.0/24)\n",
                );
            }
            let reason = fields.get("reason").map(String::as_str).unwrap_or("");
            if let Some(access) = &self.access {
                access.ban_entry(&address);
                // The ban is checked at connect, so a player already online
                // from that address would otherwise stay until they leave.
                if let Some(rt) = &self.runtime {
                    let online = self.online.lock().unwrap_or_else(|e| e.into_inner());
                    for conn in connections_from_banned_addresses(&online, access) {
                        rt.try_send(RuntimeMsg::Command(Command::AdminKickConn { conn }));
                    }
                }
            }
            if let Some(storage) = &self.storage {
                let _ = storage
                    .lock()
                    .expect("no panic holds this lock")
                    .add_banned_ip(&address.to_string(), reason, self.now());
            }
            self.audit(session, "ip-ban", &address.to_string(), reason);
        }
        HttpResponse::redirect("/admin/ipbans")
    }

    fn admin_ipban_remove(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if let Some(address) = fields
            .get("address")
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
        {
            if let Some(access) = &self.access {
                access.unban_entry(&address);
            }
            if let Some(storage) = &self.storage {
                let _ = storage
                    .lock()
                    .expect("no panic holds this lock")
                    .remove_banned_ip(&address.to_string());
            }
            self.audit(session, "ip-unban", &address.to_string(), "");
        }
        HttpResponse::redirect("/admin/ipbans")
    }

    fn admin_errors_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some((errors, ends)) = &self.observe else {
            return HttpResponse::html(
                200,
                page(
                    "Client errors",
                    session,
                    None,
                    "<p>Not available in this process.</p>",
                ),
            );
        };
        let wanted = ui::game_wanted(&form_fields(query));
        let in_game = |title: &str| wanted.is_none_or(|w| w.as_str() == title);
        let recent = errors.recent();
        let snapshot = ends.snapshot();
        let present = ui::games_present(
            recent
                .iter()
                .map(|e| e.title.as_str())
                .chain(snapshot.counts.iter().map(|(t, _, _)| t.as_str()))
                .chain(snapshot.before_kickoff.iter().map(|e| e.title.as_str()))
                .chain(snapshot.after_kickoff.iter().map(|e| e.title.as_str())),
        );
        let error_rows: String = recent
            .iter()
            .filter(|e| in_game(&e.title))
            .map(|e| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    utc_time(e.at),
                    esc(&ui::game_name(&e.title)),
                    esc(&e.player),
                    e.account.map(|a| a.to_string()).unwrap_or_default(),
                    esc(&e.source),
                    esc(&e.code),
                    esc(&e.detail),
                )
            })
            .collect();
        let count_rows: String = snapshot
            .counts
            .iter()
            .filter(|(title, _, _)| in_game(title))
            .map(|(title, before, after)| {
                format!(
                    "<tr><td>{}</td><td>{before}</td><td>{after}</td></tr>",
                    esc(&ui::game_name(title))
                )
            })
            .collect();
        let list = |rows: &[crate::observe::EarlyEnd]| -> String {
            rows.iter()
                .filter(|e| in_game(&e.title))
                .map(|e| {
                    format!(
                        "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                        utc_time(e.at),
                        esc(&ui::game_name(&e.title)),
                        esc(&e.home),
                        esc(&e.away),
                    )
                })
                .collect()
        };
        let body = format!(
            "<div class=\"card\"><h2>Client errors</h2>{filter}\
             <p>What clients reported about themselves since the server started, newest first. \
             The player is named only while they are online.</p>\
             <table><tr><th>When</th><th>Game</th><th>Player</th><th>Account</th><th>Reported in</th><th>Code</th><th>Detail</th></tr>{error_rows}</table></div>\
             <div class=\"card\"><h2>Matches ended early</h2>\
             <table><tr><th>Game</th><th>Before kickoff</th><th>Interrupted after kickoff</th></tr>{count_rows}</table></div>\
             <div class=\"card\"><h2>Last ended before kickoff</h2>\
             <table><tr><th>When</th><th>Game</th><th>Home</th><th>Away</th></tr>{before}</table></div>\
             <div class=\"card\"><h2>Last interrupted after kickoff</h2>\
             <table><tr><th>When</th><th>Game</th><th>Home</th><th>Away</th></tr>{after}</table></div>",
            filter = ui::game_filter("/admin/errors", &present, wanted, &[]),
            before = list(&snapshot.before_kickoff),
            after = list(&snapshot.after_kickoff),
        );
        HttpResponse::html(200, page("Client errors", session, None, &body))
    }

    fn admin_audit_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let _ = query;
        let Some(storage) = &self.storage else {
            return HttpResponse::html(
                200,
                page("Audit log", session, None, "<p>No database configured.</p>"),
            );
        };
        let rows = storage
            .lock()
            .expect("no panic holds this lock")
            .audit_log_recent(500)
            .unwrap_or_default();
        let body_rows: String = rows
            .iter()
            .map(|r| {
                format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    utc_time(r.at),
                    esc(&r.admin),
                    esc(&r.action),
                    esc(&r.target),
                    esc(&r.detail),
                )
            })
            .collect();
        let body = format!(
            "<div class=\"card\"><h2>Audit log</h2>\
             <table><tr><th>When</th><th>Admin</th><th>Action</th><th>Target</th><th>Detail</th></tr>{body_rows}</table></div>"
        );
        HttpResponse::html(200, page("Audit log", session, None, &body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_admin_page_shows_who_is_online() {
        let board: OnlineBoard = Arc::new(Mutex::new(vec![pes_world::world::OnlinePlayer {
            profile: pes_world::ids::ProfileId(1),
            conn: pes_world::ids::ConnId(1),
            account: Some(UserId(1)),
            title: pes_proto::Title::Pes6,
            name: "player1".into(),
            lobby: Some("Lobby 1".into()),
            room: Some("Room player1".into()),
            playing: true,
            address: Some("198.51.100.7".parse().unwrap()),
        }]));
        let session = Session {
            account: Some(UserId(1)),
            admin: true,
            csrf: "x".into(),
            seen: std::time::Instant::now(),
            csrf_used: std::cell::Cell::new(true),
            signed_in_now: false,
            steam_openid: None,
            flash: None,
            started: 0,
            from: String::new(),
            register_link: true,
            nav: crate::web::nav::Ctx::default(),
        };
        let card = app().with_online(board).online_card(&session);
        assert!(
            card.contains("1 players online, 1 in rooms, 1 in matches, 1 rooms open"),
            "{card}"
        );
        assert!(card.contains("player1") && card.contains("Lobby 1"));
        assert!(
            card.contains("198.51.100.7") && card.contains("Ban address"),
            "the address and its ban button"
        );
    }

    fn app() -> WebApp {
        app_with(
            Config::default(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        )
    }

    fn app_with(
        mut config: Config,
        steam_verify: SteamVerifyMode,
        fetcher: crate::steam_verify::FakeSteamProfileFetcher,
    ) -> WebApp {
        if config.cd_keys.is_empty() {
            config.cd_keys = crate::config::shipped_cd_keys();
        }
        app_with_openid(
            config,
            steam_verify,
            fetcher,
            crate::steam_openid::FakeSteamOpenIdVerifier::default(),
        )
    }

    fn app_with_openid(
        config: Config,
        steam_verify: SteamVerifyMode,
        fetcher: crate::steam_verify::FakeSteamProfileFetcher,
        openid: crate::steam_openid::FakeSteamOpenIdVerifier,
    ) -> WebApp {
        let identity = Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap()));
        // A real `SmtpNotifier` over the same `[email]` these tests already
        // configure (`email_config`), so the verification and reset flows
        // exercise `crate::notify` exactly as `main.rs` wires it, rather than
        // the whole path being a silent no-op because nothing was attached.
        let smtp: Arc<dyn crate::notify::AccountNotifier> = Arc::new(
            crate::notify::SmtpNotifier::new(identity.clone(), config.email.clone()),
        );
        let notifier = crate::notify::NotifierChain::new(vec![smtp]);
        WebApp::new(
            identity,
            None,
            None,
            Arc::new(config),
            steam_verify,
            Arc::new(fetcher),
            Arc::new(openid),
            crate::web_content::AnnouncementsAdmin::in_memory(),
        )
        .with_notifier(notifier)
    }

    fn get(path: &str) -> HttpRequest {
        HttpRequest {
            method: "GET".into(),
            path: path.into(),
            query: String::new(),
            host: String::new(),
            user_agent: String::new(),
            cookie: String::new(),
            body: String::new(),
            peer: None,
            forwarded_for: None,
            forwarded_chain: Vec::new(),
        }
    }

    fn get_with_query(path: &str, query: &str) -> HttpRequest {
        HttpRequest {
            query: query.into(),
            ..get(path)
        }
    }

    fn cookie_from(response: &HttpResponse) -> String {
        response
            .headers
            .iter()
            .find(|(name, _)| name == "Set-Cookie")
            .map(|(_, v)| v.split(';').next().unwrap_or("").to_string())
            .expect("a session cookie")
    }

    fn form(path: &str, fields: &[(&str, &str)]) -> HttpRequest {
        let body = fields
            .iter()
            .map(|(k, v)| format!("{k}={}", v.replace('&', "%26")))
            .collect::<Vec<_>>()
            .join("&");
        HttpRequest {
            method: "POST".into(),
            body,
            ..get(path)
        }
    }

    /// A fresh visitor gets a session cookie, and the login page carries a
    /// CSRF token that round-trips into a login request.
    #[test]
    fn a_visitor_can_register_log_in_and_reach_the_account_page() {
        let app = app();
        let first = app.route(&get("/register"));
        assert_eq!(first.status, 200);
        let cookie = cookie_from(&first);
        let csrf = extract_csrf(&first);

        let mut request = form(
            "/register",
            &[
                ("username", "alice"),
                ("password", "correct horse"),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie.clone();
        let registered = app.route(&request);
        assert_eq!(registered.status, 302);
        assert_eq!(location(&registered), "/account");
        let signed_in = cookie_from(&registered);
        assert_ne!(signed_in, cookie, "signing in replaces the session token");

        let mut stale = get("/account");
        stale.cookie = cookie;
        assert_eq!(
            location(&app.route(&stale)),
            "/login",
            "the pre-login token no longer signs anyone in"
        );

        let mut account_request = get("/account");
        account_request.cookie = signed_in;
        let page = app.route(&account_request);
        assert_eq!(page.status, 200);
        let body = String::from_utf8(page.body).unwrap();
        assert!(body.contains("alice"), "{body}");
    }

    fn from(mut request: HttpRequest, last: u8) -> HttpRequest {
        request.peer = Some(IpAddr::from([192, 0, 2, last]));
        request
    }

    /// Behind a configured trusted proxy, the rate limiter follows
    /// `X-Forwarded-For` rather than the proxy's own address, so distinct
    /// browsers behind it are not all limited together.
    #[test]
    fn a_trusted_proxy_s_forwarded_address_is_what_gets_rate_limited() {
        let proxy = IpAddr::from([192, 0, 2, 1]);
        let mut config = Config::default();
        config.web.trusted_proxies = vec![proxy.to_string()];
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );

        let request_from = |client_last: u8| {
            let mut request = get("/register");
            request.method = "POST".into();
            request.peer = Some(proxy);
            request.forwarded_for = Some(IpAddr::from([203, 0, 113, client_last]));
            request
        };

        let statuses: Vec<u16> = (0..12)
            .map(|_| app.route(&request_from(1)).status)
            .collect();
        assert_eq!(
            statuses.last(),
            Some(&429),
            "the forwarded client's own burst runs out: {statuses:?}"
        );
        assert_ne!(
            app.route(&request_from(2)).status,
            429,
            "a different forwarded client is unaffected"
        );
    }

    /// Without `trusted_proxies` set, a client cannot pick its own rate-limit
    /// key by sending `X-Forwarded-For` directly: every request from the same
    /// TCP peer still shares one limiter regardless of what the header says.
    #[test]
    fn an_unconfigured_deployment_ignores_a_self_reported_forwarded_address() {
        let app = app();
        let request_claiming = |claimed_last: u8| {
            let mut request = get("/register");
            request.method = "POST".into();
            request.peer = Some(IpAddr::from([192, 0, 2, 50]));
            request.forwarded_for = Some(IpAddr::from([203, 0, 113, claimed_last]));
            request
        };
        for _ in 0..5 {
            app.route(&request_claiming(1));
        }
        let statuses: Vec<u16> = (0..8)
            .map(|i| app.route(&request_claiming(100 + i)).status)
            .collect();
        assert!(
            statuses.contains(&429),
            "a forged header must not reset the limit: {statuses:?}"
        );
    }

    /// Each limited route refuses one address past its burst with a 429,
    /// before any session or database work, and leaves other addresses alone.
    /// Routes sharing a limiter are each tried from their own address.
    #[test]
    fn limited_routes_refuse_an_address_past_its_burst() {
        let app = app();
        for (i, (method, path)) in [
            ("POST", "/login"),
            ("POST", "/register"),
            ("POST", "/account/credentials/steam"),
            ("GET", "/account/download/pes2013"),
            ("POST", "/account/steam/openid/start"),
            ("GET", "/account/steam/openid/callback"),
        ]
        .into_iter()
        .enumerate()
        {
            let address = 10 + 2 * i as u8;
            let request = HttpRequest {
                method: method.into(),
                ..get(path)
            };
            // Past the largest burst (downloads, 24).
            let statuses: Vec<u16> = (0..30)
                .map(|_| app.route(&from(request.clone(), address)).status)
                .collect();
            assert!(
                !statuses[..5].contains(&429),
                "{method} {path} refused within its burst: {statuses:?}"
            );
            assert_eq!(statuses.last(), Some(&429), "{method} {path}: {statuses:?}");
            assert_ne!(
                app.route(&from(request.clone(), address + 1)).status,
                429,
                "{method} {path} for another address"
            );
        }
    }

    /// Past the free failures a username is locked, even for the right
    /// password and from a fresh address, and a success clears it.
    #[test]
    fn panel_pages_forbid_framing_and_sniffing() {
        let app = app();
        let page = app.route(&get("/login"));
        let has =
            |name: &str, value: &str| page.headers.iter().any(|(n, v)| n == name && v == value);
        assert!(has("X-Frame-Options", "DENY"));
        assert!(has("X-Content-Type-Options", "nosniff"));
    }

    #[test]
    fn repeated_failed_logins_lock_the_username() {
        let app = app();
        register_and_login(&app, "carol", "correcthorse");
        let attempt = |password: &str, last: u8| {
            let page = app.route(&get("/login"));
            let mut request = form(
                "/login",
                &[
                    ("username", "carol"),
                    ("password", password),
                    ("csrf", &extract_csrf(&page)),
                ],
            );
            request.cookie = cookie_from(&page);
            app.route(&from(request, last))
        };
        for i in 0..=LoginLockout::FREE_FAILURES {
            let page = String::from_utf8(attempt("wrong", i as u8).body).unwrap();
            assert!(page.contains("Wrong username or password"), "{page}");
        }
        let locked = attempt("correcthorse", 100);
        assert_eq!(locked.status, 200, "locked, so the form again");
        assert!(String::from_utf8(locked.body)
            .unwrap()
            .contains("Too many failed logins"));
        app.limits.lockout.record_success("carol");
        assert_eq!(attempt("correcthorse", 101).status, 302);
    }

    fn register_attempt(app: &WebApp, username: &str, last: u8) -> String {
        let page = app.route(&get("/register"));
        let mut request = form(
            "/register",
            &[
                ("username", username),
                ("password", "correcthorse"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        request.cookie = cookie_from(&page);
        let response = app.route(&from(request, last));
        if response.status == 302 {
            return "registered".into();
        }
        String::from_utf8(response.body).unwrap()
    }

    #[test]
    fn registration_refuses_a_username_outside_the_rules() {
        let app = app();
        for bad in ["ab", "has space", "a%2Fb", &"x".repeat(33)] {
            let page = register_attempt(&app, bad, 1);
            assert!(page.contains("A username"), "{bad}: {page}");
        }
        assert_eq!(register_attempt(&app, "Fine_name-1.0", 1), "registered");
    }

    /// Twenty characters is well inside what the panel takes, for a username
    /// at registration and for a password at registration and on the account
    /// page. A title with a shorter in-game field cuts the name to its own
    /// field when it renders, so the stored one stays whole.
    /// A player deactivates from the account page and a web login turns the
    /// account back on.
    #[test]
    fn a_player_deactivates_and_a_login_reactivates() {
        let app = app();
        let (cookie, _) = register_and_login(&app, "leaver", "correct horse");
        let page = account_page_response(&app, &cookie);
        let csrf = extract_csrf(&page);
        let mut off = form("/account/deactivate", &[("csrf", &csrf)]);
        off.cookie = cookie;
        app.route(&off);
        let status = |app: &WebApp| {
            let id = app
                .identity
                .lock()
                .unwrap()
                .account_by_username("leaver")
                .unwrap()
                .unwrap()
                .id;
            app.identity
                .lock()
                .unwrap()
                .account_row(id)
                .unwrap()
                .unwrap()
                .status
        };
        assert_eq!(status(&app), "deactivated");
        relogin(&app, String::new(), "leaver", "correct horse");
        assert_eq!(status(&app), "active");
    }

    #[test]
    fn a_password_that_is_the_username_or_holds_1234_is_refused() {
        assert!(weak_password("Alice123", "alice123").is_some());
        assert!(weak_password("pass1234word", "bob").is_some());
        assert!(weak_password("correct horse", "bob").is_none());
    }

    #[test]
    fn a_username_and_password_of_twenty_characters_are_accepted() {
        let app = app();
        let username = "u".repeat(20);
        let (cookie, _) = register_and_login(&app, &username, &"p".repeat(20));
        let page = account_page_response(&app, &cookie);
        assert!(body(&page).contains(&username), "{}", body(&page));
        let csrf = extract_csrf(&page);
        let mut change = form(
            "/account/password",
            &[("password", &"q".repeat(20)), ("csrf", &csrf)],
        );
        change.cookie = cookie;
        let done = body(&app.route(&change));
        assert!(done.contains("Password updated"), "{done}");
        let (_, id) = relogin(&app, String::new(), &username, &"q".repeat(20));
        let again = app.identity.lock().unwrap().account_by_username(&username);
        assert_eq!(again.unwrap().unwrap().id, id);
    }

    /// Each address may create a few accounts an hour, and the server-wide
    /// cap, when set, holds across addresses.
    #[test]
    fn registration_is_capped_per_address_and_globally() {
        let mut app = app().with_account_creation(AccountCreation::new(7));
        // The attempt limiter's burst is the same size; widened so this sees
        // the account limit alone.
        app.limits.register = RateLimiter::new(100, 1.0);
        for i in 0..AccountCreation::PER_IP_PER_HOUR {
            assert_eq!(register_attempt(&app, &format!("user{i}"), 1), "registered");
        }
        assert!(register_attempt(&app, "onemore", 1).contains("Too many new accounts"));
        assert_eq!(register_attempt(&app, "other1", 2), "registered");
        assert_eq!(register_attempt(&app, "other2", 2), "registered");
        assert!(
            register_attempt(&app, "other3", 3).contains("Too many new accounts"),
            "seven in the hour"
        );
    }

    fn has_cookie(response: &HttpResponse) -> bool {
        response
            .headers
            .iter()
            .any(|(name, _)| name == "Set-Cookie")
    }

    /// A page with no form keeps no session for a cookieless visitor; one
    /// with a form does, since its CSRF token has to be checked later.
    #[test]
    fn only_a_page_with_a_form_keeps_a_session_for_a_new_visitor() {
        let app = app();
        for path in ["/", "/account", "/admin", "/nowhere"] {
            assert!(!has_cookie(&app.route(&get(path))), "{path}");
        }
        assert_eq!(app.session_count(), 0);
        assert!(has_cookie(&app.route(&get("/login"))));
        assert_eq!(app.session_count(), 1);
    }

    fn session_seen(account: Option<u32>, seconds_ago: u64) -> Session {
        let mut s = Session::anonymous();
        s.account = account.map(UserId);
        s.seen = std::time::Instant::now() - std::time::Duration::from_secs(seconds_ago);
        s
    }

    /// A full map makes room from anonymous sessions, never from signed-in
    /// ones for an anonymous newcomer.
    #[test]
    fn a_full_session_map_never_evicts_a_signed_in_session_for_an_anonymous_one() {
        let mut map = HashMap::new();
        assert!(admit(&mut map, "a1".into(), session_seen(Some(1), 30), 3));
        assert!(admit(&mut map, "anon".into(), session_seen(None, 5), 3));
        assert!(admit(&mut map, "a2".into(), session_seen(Some(2), 20), 3));
        assert!(
            admit(&mut map, "new-anon".into(), session_seen(None, 0), 3),
            "the anonymous one makes room"
        );
        assert!(!map.contains_key("anon") && map.contains_key("a1") && map.contains_key("a2"));
        assert!(admit(&mut map, "another".into(), session_seen(None, 0), 3));
        assert!(
            !map.contains_key("new-anon"),
            "anonymous sessions displace each other"
        );
        // Only signed-in sessions left: an anonymous newcomer is refused.
        map.retain(|_, s| s.account.is_some());
        assert!(admit(&mut map, "a3".into(), session_seen(Some(3), 10), 3));
        assert!(!admit(
            &mut map,
            "late-anon".into(),
            session_seen(None, 0),
            3
        ));
        assert_eq!(map.len(), 3);
        // A signed-in newcomer displaces the least recently used signed-in one.
        assert!(admit(&mut map, "a4".into(), session_seen(Some(4), 0), 3));
        assert!(
            !map.contains_key("a1"),
            "the oldest signed-in session made room"
        );
        // Expired sessions go before anything live.
        map.insert(
            "stale".into(),
            session_seen(None, ANONYMOUS_IDLE.as_secs() + 1),
        );
        map.remove("a2");
        assert!(admit(&mut map, "a5".into(), session_seen(Some(5), 0), 3));
        assert!(!map.contains_key("stale") && map.contains_key("a3"));
    }

    /// Revoking the flag in the database takes the admin panel away from a
    /// session that was already signed in with it.
    #[test]
    fn require_admin_rechecks_the_account_table() {
        let app = app();
        let (cookie, id) = register_and_login(&app, "boss", "bosspassword");
        app.identity.lock().unwrap().set_admin(id, true).unwrap();
        let admin_page = |cookie: &str| {
            let mut r = get("/admin");
            r.cookie = cookie.to_string();
            app.route(&r).status
        };
        assert_eq!(
            admin_page(&cookie),
            200,
            "granted in the table, so allowed without logging in again"
        );
        app.identity.lock().unwrap().set_admin(id, false).unwrap();
        assert_eq!(admin_page(&cookie), 403);
    }

    /// A ban ends the account's live sessions, and a banned account cannot
    /// log in again.
    #[test]
    fn a_banned_account_is_signed_out_and_cannot_log_in() {
        let app = app();
        let (admin_cookie, admin_id) = register_and_login(&app, "root", "adminpass1");
        app.identity
            .lock()
            .unwrap()
            .set_admin(admin_id, true)
            .unwrap();
        let (victim_cookie, victim_id) = register_and_login(&app, "victim", "victimpass1");

        let page = app.route(&{
            let mut r = get(&format!("/admin/accounts/{}", victim_id.get()));
            r.cookie = admin_cookie.clone();
            r
        });
        let mut ban = form(
            &format!("/admin/accounts/{}/ban", victim_id.get()),
            &[("reason", "cheating"), ("csrf", &extract_csrf(&page))],
        );
        ban.cookie = admin_cookie;
        assert_eq!(app.route(&ban).status, 302);

        let mut account = get("/account");
        account.cookie = victim_cookie;
        assert_eq!(
            location(&app.route(&account)),
            "/login",
            "the live session ended"
        );

        let login_page = app.route(&get("/login"));
        let mut login = form(
            "/login",
            &[
                ("username", "victim"),
                ("password", "victimpass1"),
                ("csrf", &extract_csrf(&login_page)),
            ],
        );
        login.cookie = cookie_from(&login_page);
        let refused = app.route(&login);
        assert_eq!(refused.status, 200);
        assert!(String::from_utf8(refused.body).unwrap().contains("banned"));
    }

    #[test]
    fn logout_needs_the_csrf_token() {
        let app = app();
        let (cookie, _) = register_and_login(&app, "leaver", "leaverpass");
        let mut forged = form("/logout", &[]);
        forged.cookie = cookie.clone();
        assert_eq!(app.route(&forged).status, 403);
        assert_eq!(
            account_page_response(&app, &cookie).status,
            200,
            "still signed in"
        );

        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut logout = form("/logout", &[("csrf", &csrf)]);
        logout.cookie = cookie.clone();
        assert_eq!(location(&app.route(&logout)), "/login");
        assert_eq!(
            account_page_response(&app, &cookie).status,
            302,
            "signed out"
        );
    }

    #[test]
    fn the_secure_cookie_flag_follows_the_configuration() {
        let set_cookie = |secure: bool| {
            let mut config = Config::default();
            config.web.secure_cookie = secure;
            let app = app_with(
                config,
                SteamVerifyMode::None,
                crate::steam_verify::FakeSteamProfileFetcher::default(),
            );
            let response = app.route(&get("/login"));
            response
                .headers
                .iter()
                .find(|(n, _)| n == "Set-Cookie")
                .unwrap()
                .1
                .clone()
        };
        assert!(
            set_cookie(true).ends_with("; Secure"),
            "{}",
            set_cookie(true)
        );
        assert!(!set_cookie(false).contains("Secure"));
    }

    /// One account's lookups are capped whichever address they come from;
    /// once it is out, no request reaches Steam and nothing is linked.
    #[test]
    fn steam_lookups_are_capped_per_account() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default();
        let requests = fetcher.requests.clone();
        let app = app_with(Config::default(), SteamVerifyMode::Exists, fetcher);
        let (cookie, account) = register_and_login(&app, "linker", "linkerpass");
        let attempt = |last: u8| {
            let csrf = extract_csrf(&account_page_response(&app, &cookie));
            let mut request = form(
                "/account/credentials/steam",
                &[("steamid", "someVanityName"), ("csrf", &csrf)],
            );
            request.cookie = cookie.clone();
            String::from_utf8(app.route(&from(request, last)).body).unwrap()
        };
        for i in 0..5 {
            assert!(
                !attempt(i).contains("too many Steam lookups"),
                "attempt {i}"
            );
        }
        assert!(
            attempt(50).contains("Too many Steam lookups"),
            "a new address does not reset the account"
        );
        assert_eq!(
            requests.load(std::sync::atomic::Ordering::Relaxed),
            5,
            "the refused attempt reached no one"
        );
        let creds = app
            .identity
            .lock()
            .unwrap()
            .credentials_of(account)
            .unwrap();
        assert!(!creds.iter().any(|(s, _)| s == "serial"));
    }

    /// Cookieless requests mint sessions; the map is capped and idle
    /// anonymous sessions expire, so a crawler cannot grow it without bound.
    #[test]
    fn sessions_are_capped_and_expire() {
        let app = app();
        for _ in 0..MAX_SESSIONS + 50 {
            app.route(&get("/login"));
        }
        assert!(
            app.session_count() <= MAX_SESSIONS,
            "{}",
            app.session_count()
        );
        let old = std::time::Instant::now() - ANONYMOUS_IDLE - std::time::Duration::from_secs(1);
        for s in app.sessions.lock().unwrap().values_mut() {
            s.seen = old;
        }
        app.route(&get("/login"));
        assert_eq!(
            app.session_count(),
            1,
            "only the new visitor's session is left"
        );
    }

    #[test]
    fn a_wrong_password_is_refused_without_saying_which_part_was_wrong() {
        let app = app();
        app.identity
            .lock()
            .unwrap()
            .register("bob", "correcthorse")
            .unwrap();
        let form_page = app.route(&get("/login"));
        let cookie = cookie_from(&form_page);
        let csrf = extract_csrf(&form_page);
        let mut request = form(
            "/login",
            &[("username", "bob"), ("password", "wrong"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let reply = app.route(&request);
        assert_eq!(reply.status, 200, "refused, not redirected");
        let body = String::from_utf8(reply.body).unwrap();
        assert!(body.contains("Wrong username or password"), "{body}");
    }

    #[test]
    fn a_form_without_the_right_csrf_token_is_refused() {
        let app = app();
        let page = app.route(&get("/register"));
        let cookie = cookie_from(&page);
        let mut request = form(
            "/register",
            &[
                ("username", "eve"),
                ("password", "whatever1"),
                ("csrf", "wrong"),
            ],
        );
        request.cookie = cookie;
        assert_eq!(app.route(&request).status, 403);
    }

    #[test]
    fn account_and_admin_pages_redirect_an_anonymous_visitor_to_log_in() {
        let app = app();
        assert_eq!(app.route(&get("/account")).status, 302);
        assert_eq!(location(&app.route(&get("/account"))), "/login");
        assert_eq!(app.route(&get("/admin")).status, 302);
    }

    #[test]
    fn a_non_admin_account_is_refused_the_admin_panel() {
        let app = app();
        let (cookie, _) = register_and_login(&app, "carol", "password123");
        let mut request = get("/admin");
        request.cookie = cookie;
        assert_eq!(app.route(&request).status, 403);
    }

    #[test]
    fn an_admin_account_reaches_the_admin_panel_and_can_ban_someone() {
        let app = app();
        let (admin_cookie, admin_id) = register_and_login(&app, "root", "adminpass1");
        app.identity
            .lock()
            .unwrap()
            .set_admin(admin_id, true)
            .unwrap();
        // Re-login so the session picks up the freshly granted flag.
        let (admin_cookie, _) = relogin(&app, admin_cookie, "root", "adminpass1");

        let (_, victim_id) = register_and_login(&app, "victim", "victimpass1");

        let page = app.route(&{
            let mut r = get(&format!("/admin/accounts/{}", victim_id.get()));
            r.cookie = admin_cookie.clone();
            r
        });
        assert_eq!(page.status, 200);
        let csrf = extract_csrf(&page);

        let mut ban = form(
            &format!("/admin/accounts/{}/ban", victim_id.get()),
            &[("reason", "cheating"), ("csrf", &csrf)],
        );
        ban.cookie = admin_cookie.clone();
        let reply = app.route(&ban);
        assert_eq!(reply.status, 302);

        let mut check = get(&format!("/admin/accounts/{}", victim_id.get()));
        check.cookie = admin_cookie;
        let body = String::from_utf8(app.route(&check).body).unwrap();
        assert!(body.contains("cheating"), "{body}");
    }

    #[test]
    fn linking_a_pes6_cd_key_stores_the_digest_derived_from_the_game_password() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "dave", "davepassword");
        let page = app.route(&{
            let mut r = get("/account");
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let mut request = form(
            "/account/credentials/pes6-cdkey",
            &[("cdkey", "PERK9NNFEKN47USWPMLN"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        let body = String::from_utf8(reply.body).unwrap();
        assert!(body.contains("PES6 linked"), "{body}");

        let game_password = app
            .identity
            .lock()
            .unwrap()
            .game_password(account)
            .unwrap()
            .unwrap();
        assert_ne!(
            game_password, "davepassword",
            "not derived from the website password"
        );
        let digest =
            pes_identity::pes6_login_digest("PERK9NNFEKN47USWPMLN", &game_password).unwrap();
        assert!(matches!(
            app.identity.lock().unwrap().resolve(&Credential::BearerToken(digest.to_vec())).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));
    }

    /// Mirrors `linking_a_pes6_cd_key_stores_the_digest_derived_from_the_game_password`
    /// for the PES5 route.
    #[test]
    fn linking_a_pes5_cd_key_stores_the_digest_derived_from_the_game_password() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "dave", "davepassword");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/pes5-cdkey",
            &[("cdkey", "5555595555555555JS7J"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        let body = String::from_utf8(reply.body).unwrap();
        assert!(body.contains("PES5 linked"), "{body}");

        let game_password = app
            .identity
            .lock()
            .unwrap()
            .game_password(account)
            .unwrap()
            .unwrap();
        let digest =
            pes_identity::pes6_login_digest("5555595555555555JS7J", &game_password).unwrap();
        assert!(matches!(
            app.identity.lock().unwrap().resolve(&Credential::BearerToken(digest.to_vec())).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));
    }

    /// PES 2015 and PES 2016 are Steam titles: the Steam card names them and a
    /// linked SteamID64 reaches the downloaded toml, with no registry section
    /// and no CD key row for either.
    #[test]
    fn pes_2015_and_2016_are_steam_only_rows_with_no_cd_key() {
        let config =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2017\"\n")
                .unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, _) = register_and_login(&app, "kira", "correcthorse");
        let page = account_page_body(&app, &cookie);
        assert!(page.contains("PES 2015, PES 2016"), "{page}");
        for game in ["pes2015", "pes2016"] {
            assert!(!page.contains(&format!("/account/credentials/{game}-cdkey")));
            let toml = crate::client_config::combined_dnshook_toml(
                &app.config,
                Some(76561198000000001),
                &[],
            );
            assert!(toml.contains("steam_id = \"76561198000000001\""));
            assert!(!toml.to_lowercase().contains(&format!("konami\\{game}")));
        }
    }

    /// The Steam card names every Steam title the deployment serves.
    #[test]
    fn the_steam_card_covers_every_steam_title_served() {
        let titles = [
            "pes2015", "pes2016", "pes2017", "pes2018", "pes2019", "pes2020", "pes2021",
        ];
        let toml: String = titles
            .iter()
            .map(|t| format!("[[titles]]\ntitle = \"{t}\"\n"))
            .collect();
        let config = Config::from_toml(&format!("advertise_ip = \"203.0.113.7\"\n{toml}")).unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, _) = register_and_login(&app, "ines", "correcthorse");
        let body = String::from_utf8(account_page_response(&app, &cookie).body).unwrap();
        for label in [
            "PES 2015", "PES 2016", "PES 2017", "PES 2018", "PES 2019", "PES 2020", "PES 2021",
        ] {
            assert!(body.contains(label), "{label}");
        }
        assert!(!body.contains("PES 2021, PES 2015"), "a title listed twice");
    }

    /// Every Konami ID title logs in with the panel username and game
    /// password, so the account page must show that card for each of them,
    /// whichever one a deployment serves alone.
    #[test]
    fn the_game_login_card_appears_for_every_konami_id_title() {
        for (title, label) in [
            ("pes2010", "PES 2010"),
            ("pes2011", "PES 2011"),
            ("pes2012", "PES 2012"),
            ("pes2013", "PES 2013"),
            ("pes2014", "PES 2014"),
        ] {
            let config = Config::from_toml(&format!(
                "advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"{title}\"\n"
            ))
            .unwrap();
            let app = app_with(
                config,
                SteamVerifyMode::None,
                crate::steam_verify::FakeSteamProfileFetcher::default(),
            );
            let (cookie, _) = register_and_login(&app, "ines", "correcthorse");
            let page = account_page_response(&app, &cookie);
            let body = String::from_utf8(page.body).unwrap();
            assert!(body.contains("Log in from the game"), "{title}: {body}");
            assert!(body.contains(label), "{title}");
        }
    }

    /// One registry-only and one fixed-format title per row of the serial
    /// table: the key typed on the panel becomes the `code` of the right
    /// registry section in the download, a bad format is refused, and
    /// another account's key never shows.
    #[test]
    fn every_serial_title_links_a_key_into_its_own_registry_section() {
        let titles: String = [
            "pes2008", "pes2009", "pes2010", "pes2011", "pes2012", "pes2013", "pes2014",
        ]
        .iter()
        .map(|t| format!("[[titles]]\ntitle = \"{t}\"\n"))
        .collect();
        let config =
            Config::from_toml(&format!("advertise_ip = \"203.0.113.7\"\n{titles}")).unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "ines", "correcthorse");
        let (other_cookie, _) = register_and_login(&app, "jules", "correcthorse");
        // (game, registry path, typed, stored)
        let cases = [
            (
                "pes2008",
                r"KONAMI\PES2008",
                "na9c-97an-hslc-46r5-jym9",
                "NA9C97ANHSLC46R5JYM9",
            ),
            (
                "pes2009",
                r"KONAMI\PES2009",
                "ABCDE12345FGHIJ67890",
                "ABCD-E123-45FG-HIJ6-7890",
            ),
            (
                "pes2010",
                r"KONAMI\PES2010",
                "ABCD-E123-45FG-HIJ6-7890",
                "ABCD-E123-45FG-HIJ6-7890",
            ),
            (
                "pes2011",
                r"KONAMI\PES2011",
                "ABCD-E123-45FG-HIJ6-7890",
                "ABCD-E123-45FG-HIJ6-7890",
            ),
            (
                "pes2012",
                r"KONAMI\PES2012",
                "ABCD-E123-45FG-HIJ6-7890",
                "ABCD-E123-45FG-HIJ6-7890",
            ),
            (
                "pes2013",
                r"KONAMI\PES2013",
                "ABCD-E123-45FG-HIJ6-7890",
                "ABCD-E123-45FG-HIJ6-7890",
            ),
            (
                "pes2014",
                r"KONAMI\PES2014",
                "jpl4cntsj5xssnmd3fv3",
                "JPL4-CNTS-J5XS-SNMD-3FV3",
            ),
        ];
        for (game, _, typed, _) in cases {
            let csrf = extract_csrf(&account_page_response(&app, &cookie));
            // Too short, and a character outside A-Z and 0-9: refused, nothing stored.
            for bad in ["ABCD-E123", "ABCD-E123-45FG-HIJ6-78!0"] {
                let mut request = form(
                    &format!("/account/credentials/{game}-cdkey"),
                    &[("cdkey", bad), ("csrf", &csrf)],
                );
                request.cookie = cookie.clone();
                let body = String::from_utf8(app.route(&request).body).unwrap();
                assert!(body.contains("20 letters and digits"), "{game}: {body}");
            }
            assert_eq!(
                app.identity.lock().unwrap().cd_key(account, game).unwrap(),
                None
            );
            let mut request = form(
                &format!("/account/credentials/{game}-cdkey"),
                &[("cdkey", typed), ("csrf", &csrf)],
            );
            request.cookie = cookie.clone();
            let body = String::from_utf8(app.route(&request).body).unwrap();
            assert!(body.contains("linked"), "{game}: {body}");
        }
        let keys = app.identity.lock().unwrap().cd_keys(account).unwrap();
        let toml = crate::client_config::combined_dnshook_toml(&app.config, None, &keys);
        for (game, path, _, stored) in cases {
            assert!(
                app.identity
                    .lock()
                    .unwrap()
                    .cd_key(account, game)
                    .unwrap()
                    .as_deref()
                    == Some(stored),
                "{game}"
            );
            let at = toml
                .find(&format!("key = 'HKEY_LOCAL_MACHINE\\SOFTWARE\\{path}'"))
                .unwrap_or_else(|| panic!("{game} section missing:\n{toml}"));
            // The section is live (not commented out) and carries this key.
            assert!(
                toml[..at].ends_with("[[registry]]\n"),
                "{game}: commented out"
            );
            assert!(
                toml[at..]
                    .lines()
                    .take(6)
                    .any(|l| l == format!("code = \"{stored}\"")),
                "{game}"
            );
        }
        let page = account_page_body(&app, &other_cookie);
        assert!(
            page.contains("PES 2014"),
            "registry-only title shows its row"
        );
        for (_, _, _, stored) in cases {
            assert!(!page.contains(stored), "another account's key is shown");
        }
    }

    /// PES5 and PES6 keys are separate: linking one must not disturb, nor be
    /// confused with, the other on the account page.
    #[test]
    fn a_pes_2013_key_is_stored_grouped_and_feeds_no_login_digest() {
        let config = Config::from_toml(
            "advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2013\"\nports = { gate = 15010 }\n",
        )
        .unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "hana", "correcthorse");
        let page = account_page_body(&app, &cookie);
        assert!(page.contains("<option value=\"pes2013\">"), "{page}");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/pes2013-cdkey",
            &[("cdkey", "ABCDE12345FGHIJ67890"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("PES 2013 linked"), "{body}");
        let identity = app.identity.lock().unwrap();
        assert_eq!(
            identity.cd_key(account, "pes2013").unwrap().as_deref(),
            Some("ABCD-E123-45FG-HIJ6-7890")
        );
        assert!(identity
            .credentials_of(account)
            .unwrap()
            .iter()
            .all(|(scheme, _)| scheme != "bearer"));
    }

    #[test]
    fn we2007_and_we9le_cd_keys_link_on_their_own_routes() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "wendy", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        for (path, key, flash) in [
            (
                "/account/credentials/we2007-cdkey",
                "WWWWW22222WWWWW22222",
                "WE2007 linked",
            ),
            (
                "/account/credentials/we9le-cdkey",
                "LLLLL33333LLLLL33333",
                "WE9 LE linked",
            ),
        ] {
            let mut request = form(path, &[("cdkey", key), ("csrf", &csrf)]);
            request.cookie = cookie.clone();
            let body = String::from_utf8(app.route(&request).body).unwrap();
            assert!(body.contains(flash), "{body}");
            assert!(body.contains(&mask_token(key)), "{body}");
        }
        let identity = app.identity.lock().unwrap();
        assert_eq!(
            identity.cd_key(account, "we2007").unwrap().as_deref(),
            Some("WWWWW22222WWWWW22222")
        );
        assert_eq!(
            identity.cd_key(account, "we9le").unwrap().as_deref(),
            Some("LLLLL33333LLLLL33333")
        );
        assert_eq!(identity.pes6_cdkey(account).unwrap(), None);
    }

    #[test]
    fn pes5_and_pes6_cd_keys_are_independent() {
        let app = app();
        let (cookie, _) = register_and_login(&app, "dave", "davepassword");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut pes6 = form(
            "/account/credentials/pes6-cdkey",
            &[("cdkey", "WK7NASNFMS2X6FN2JY6T"), ("csrf", &csrf)],
        );
        pes6.cookie = cookie.clone();
        app.route(&pes6);

        let mut pes5 = form(
            "/account/credentials/pes5-cdkey",
            &[("cdkey", "C222222222222222PJ6T"), ("csrf", &csrf)],
        );
        pes5.cookie = cookie.clone();
        app.route(&pes5);

        let body = account_page_body(&app, &cookie);
        assert!(body.contains(&mask_token("WK7NASNFMS2X6FN2JY6T")), "{body}");
        assert!(body.contains(&mask_token("C222222222222222PJ6T")), "{body}");
    }

    /// A PES5 code the client's own check refuses is not linked: the game
    /// would never offer Connect with it.
    #[test]
    fn a_pes5_code_the_client_refuses_is_not_linked() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "erin", "erinpassword");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut refused = form(
            "/account/credentials/pes5-cdkey",
            &[("cdkey", "BBBBB22222BBBBB22222"), ("csrf", &csrf)],
        );
        refused.cookie = cookie.clone();
        let body = String::from_utf8(app.route(&refused).body).unwrap();
        assert!(body.contains("not a PES 5 code the game accepts"), "{body}");
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .cd_key(account, "pes5")
                .unwrap(),
            None
        );
    }

    /// Changing the website password must not touch a linked PES6 credential
    /// at all - the whole point of separating the two.
    #[test]
    fn changing_the_website_password_leaves_the_linked_pes6_digest_alone() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "dave", "davepassword");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut link = form(
            "/account/credentials/pes6-cdkey",
            &[("cdkey", "PERK9NNFEKN47USWPMLN"), ("csrf", &csrf)],
        );
        link.cookie = cookie.clone();
        app.route(&link);
        let game_password = app
            .identity
            .lock()
            .unwrap()
            .game_password(account)
            .unwrap()
            .unwrap();

        let mut change = form(
            "/account/password",
            &[("password", "newpassword"), ("csrf", &csrf)],
        );
        change.cookie = cookie;
        app.route(&change);

        let digest =
            pes_identity::pes6_login_digest("PERK9NNFEKN47USWPMLN", &game_password).unwrap();
        assert!(matches!(
            app.identity.lock().unwrap().resolve(&Credential::BearerToken(digest.to_vec())).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));
    }

    /// Regenerating the game password recomputes a linked PES6 digest, since
    /// the digest embeds it.
    #[test]
    fn regenerating_the_game_password_recomputes_the_linked_pes6_digest() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "dave", "davepassword");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut link = form(
            "/account/credentials/pes6-cdkey",
            &[("cdkey", "PERK9NNFEKN47USWPMLN"), ("csrf", &csrf)],
        );
        link.cookie = cookie.clone();
        app.route(&link);
        let old_password = app
            .identity
            .lock()
            .unwrap()
            .game_password(account)
            .unwrap()
            .unwrap();
        let old_digest =
            pes_identity::pes6_login_digest("PERK9NNFEKN47USWPMLN", &old_password).unwrap();

        let mut regenerate = form("/account/game-password/regenerate", &[("csrf", &csrf)]);
        regenerate.cookie = cookie;
        let reply = app.route(&regenerate);
        assert!(String::from_utf8(reply.body)
            .unwrap()
            .contains("Game password regenerated"));

        let new_password = app
            .identity
            .lock()
            .unwrap()
            .game_password(account)
            .unwrap()
            .unwrap();
        assert_ne!(old_password, new_password);
        let new_digest =
            pes_identity::pes6_login_digest("PERK9NNFEKN47USWPMLN", &new_password).unwrap();

        let mut identity = app.identity.lock().unwrap();
        assert_eq!(
            identity
                .resolve(&Credential::BearerToken(old_digest.to_vec()))
                .unwrap(),
            pes_identity::Resolution::Unknown,
            "the stale digest no longer resolves",
        );
        assert!(matches!(
            identity.resolve(&Credential::BearerToken(new_digest.to_vec())).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));
    }

    // --- Steam ID linking --------------------------------------------------

    fn account_page_body(app: &WebApp, cookie: &str) -> String {
        let mut request = get("/account");
        request.cookie = cookie.to_string();
        String::from_utf8(app.route(&request).body).unwrap()
    }

    /// The CD keys card lists keys first, then offers the add form; a linked
    /// key can be removed.
    #[test]
    fn the_cd_keys_card_lists_keys_then_the_add_form() {
        let mut config = Config::from_toml(
            "advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2008\"\n[[titles]]\ntitle = \"pes6\"\n[[titles]]\ntitle = \"pes5\"\n",
        )
        .unwrap();
        config.cd_keys = crate::config::shipped_cd_keys();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "hana", "correcthorse");
        let _ = pes2008_toml(&app, &cookie);
        let _ = pes6_toml(&app, &cookie);
        app.identity
            .lock()
            .unwrap()
            .link_cd_key(account, "pes5", "ABCDE12345ABCDE12345", true)
            .unwrap();
        let page = account_page_body(&app, &cookie);
        if let Ok(dir) = std::env::var("PANEL_RENDER_DIR") {
            std::fs::write(format!("{dir}/account.html"), &page).unwrap();
        }
        let list = page.find("class=\"key-list\"").expect("the key list");
        let add = page
            .find("<legend>Add a new key</legend>")
            .expect("the add form");
        assert!(list < add, "{page}");
        assert!(
            page.contains("Issued by the server") && page.contains("Your key"),
            "{page}"
        );
        assert!(
            page.contains("/account/credentials/pes5-cdkey/unlink"),
            "{page}"
        );
        assert!(
            !page.contains("ABCDE12345ABCDE12345"),
            "the full key never shows"
        );

        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut r = form("/account/credentials/pes5-cdkey/unlink", &[("csrf", &csrf)]);
        r.cookie = cookie.clone();
        assert!(String::from_utf8(app.route(&r).body)
            .unwrap()
            .contains("key removed"));
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .cd_key(account, "pes5")
                .unwrap(),
            None
        );
    }

    #[test]
    fn a_valid_steamid64_links_in_unverified_mode() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&app.route(&{
            let mut r = get("/account");
            r.cookie = cookie.clone();
            r
        }));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000042"), ("csrf", &csrf)],
        );
        request.cookie = cookie.clone();
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        assert!(String::from_utf8(reply.body)
            .unwrap()
            .contains("Steam ID linked"));

        let creds = app
            .identity
            .lock()
            .unwrap()
            .credentials_of(account)
            .unwrap();
        assert!(creds.contains(&("serial".to_string(), "76561198000000042".to_string())));
    }

    /// Download buttons run oldest first under one short label each, in three
    /// era rows, and the numbered steps are only the two setup steps.
    #[test]
    fn download_buttons_are_ordered_labelled_and_the_steps_are_only_setup() {
        let mut config = Config::from_toml(
            "advertise_ip = \"203.0.113.7\"\n\
             [[titles]]\ntitle = \"pes2021\"\n[[titles]]\ntitle = \"pes2013\"\n\
             [[titles]]\ntitle = \"pes6\"\n[[titles]]\ntitle = \"pes2017\"\n\
             [[titles]]\ntitle = \"we9\"\n",
        )
        .unwrap();
        config.pes4.enabled = true;
        config.pes4.port = 15739;
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, _) = register_and_login(&app, "gus", "correcthorse");
        let page = account_page_body(&app, &cookie);
        let labels: Vec<&str> = page
            .split("<div class=\"dl-item\">")
            .skip(1)
            .map(|item| {
                let inner = &item[..item.find("</a>").unwrap()];
                &inner[inner.rfind('>').unwrap() + 1..]
            })
            .collect();
        assert_eq!(
            labels,
            ["PES 4", "WE9", "PES 6", "PES 2013", "PES 2017", "PES 2021"]
        );
        for era in ["2004 - 2007", "2008 - 2014", "2015 - 2021"] {
            assert!(page.contains(era), "{era}");
        }
        let steps = page.matches("<section class=\"step\">").count();
        assert_eq!(steps, 2, "{page}");
        assert!(page.contains("<h2>Link your games</h2>"));
        assert!(page.contains("<h2 id=\"downloads\">Download your game's files</h2>"));
        assert!(!page.contains("Play PES4") && !page.contains("PES4 matches"));
        assert!(
            !page.contains("<footer>"),
            "one Report a problem link, in the Account sub-nav"
        );
        assert!(page.contains("href=\"/account/report\""));
        assert!(page.contains("href=\"/play\""), "nav link");
    }

    fn download_state(page: &str, id: &str) -> &'static str {
        if page.contains(&format!(
            "<a class=\"button\" href=\"/account/download/{id}\">"
        )) {
            "enabled"
        } else if page.contains(&format!("data-game=\"{id}\"")) {
            "disabled"
        } else {
            "absent"
        }
    }

    fn mixed_downloads_app() -> WebApp {
        let config = Config::from_toml(
            "advertise_ip = \"203.0.113.7\"\n\
             [[titles]]\ntitle = \"pes2013\"\n[[titles]]\ntitle = \"pes5\"\n\
             [[titles]]\ntitle = \"pes2017\"\n[[titles]]\ntitle = \"pes2021\"\n",
        )
        .unwrap();
        app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        )
    }

    #[test]
    fn downloads_are_disabled_until_the_key_or_steam_they_need_is_linked() {
        let app = mixed_downloads_app();
        let (cookie, account) = register_and_login(&app, "ivy", "correcthorse");
        let page = account_page_body(&app, &cookie);
        for id in ["pes5", "pes2013", "pes2017", "pes2021"] {
            assert_eq!(download_state(&page, id), "disabled", "{id}");
        }
        assert!(
            page.contains("Add your CD key for PES 5 first") && page.contains("Link Steam first")
        );
        // The server refuses what the page greys out.
        for id in ["pes5", "pes2013", "pes2017"] {
            let mut r = get(&format!("/account/download/{id}"));
            r.cookie = cookie.clone();
            assert_eq!(app.route(&r).status, 403, "{id}");
        }

        // A key for one title enables that title only.
        app.identity
            .lock()
            .unwrap()
            .link_cd_key(account, "pes2013", "AAAA-BBBB-CCCC-DDDD-EEEE", false)
            .unwrap();
        let page = account_page_body(&app, &cookie);
        assert_eq!(download_state(&page, "pes2013"), "enabled");
        assert_eq!(download_state(&page, "pes5"), "disabled");
        assert_eq!(download_state(&page, "pes2017"), "disabled");
        let mut r = get("/account/download/pes2013");
        r.cookie = cookie.clone();
        assert_eq!(app.route(&r).status, 200);
        let mut r = get("/account/download/pes5");
        r.cookie = cookie.clone();
        assert_eq!(app.route(&r).status, 403);

        // Steam enables every Steam-era title and nothing else.
        app.identity
            .lock()
            .unwrap()
            .add_credential(
                account,
                &pes_identity::Credential::Serial("76561198000000042".into()),
            )
            .unwrap();
        let page = account_page_body(&app, &cookie);
        for id in ["pes2013", "pes2017", "pes2021"] {
            assert_eq!(download_state(&page, id), "enabled", "{id}");
        }
        assert_eq!(download_state(&page, "pes5"), "disabled");
        let mut r = get("/account/download/pes2021");
        r.cookie = cookie.clone();
        assert_eq!(app.route(&r).status, 200);
    }

    #[test]
    fn the_fl27_download_follows_pes_2021_and_needs_its_dll_configured() {
        let app = mixed_downloads_app();
        let (cookie, _) = register_and_login(&app, "fern", "correcthorse");
        assert_eq!(
            download_state(&account_page_body(&app, &cookie), "fl27"),
            "absent"
        );

        let dir = tempfile::tempdir().unwrap();
        let dll = dir.path().join("fl27-online.dll");
        std::fs::write(&dll, b"fl27").unwrap();
        let mut config = Config::from_toml("[[titles]]\ntitle = \"pes2021\"\n").unwrap();
        config.web.fl27_dll = dll.to_string_lossy().into_owned();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "fern", "correcthorse");
        assert_eq!(
            download_state(&account_page_body(&app, &cookie), "fl27"),
            "disabled"
        );
        let mut r = get("/account/download/fl27");
        r.cookie = cookie.clone();
        assert_eq!(app.route(&r).status, 403, "Steam is not linked yet");

        app.identity
            .lock()
            .unwrap()
            .add_credential(
                account,
                &pes_identity::Credential::Serial("76561198000000042".into()),
            )
            .unwrap();
        assert_eq!(
            download_state(&account_page_body(&app, &cookie), "fl27"),
            "enabled"
        );
        let response = app.route(&r);
        assert_eq!(response.status, 200);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(response.body)).unwrap();
        assert!(archive.by_name("fl27-online.dll").is_ok());
        let mut toml = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("pes-dnshook.toml").unwrap(), &mut toml)
            .unwrap();
        assert!(toml.contains("steam_id = \"76561198000000042\""), "{toml}");
    }

    #[test]
    fn the_cd_key_card_holds_the_case_note_and_the_registry_table() {
        let app = mixed_downloads_app();
        let (cookie, _) = register_and_login(&app, "joan", "correcthorse");
        let page = account_page_body(&app, &cookie);
        // The grid carries no inline reason text and no per-button popups.
        assert!(!page.contains("dl-reason") && !page.contains("class=\"info\""));
        assert!(page.contains("title=\"Add your CD key for PES 2013 first\""));
        assert!(page.contains("data-tip=\"Add your CD key for PES 5 first\""));
        assert!(page.contains("title=\"Link Steam first\""));
        assert!(page.contains("href=\"#cdkeys\" data-game=\"pes5\""));
        assert!(page.contains("href=\"#steam\" data-game=\"pes2017\""));
        assert!(page.contains("Locked games need a"));
        assert_eq!(page.matches("id=\"cdkey-help\"").count(), 1);
        let card = &page[page.find("id=\"cdkeys\"").unwrap()..];
        let help = &card[card.find("<details id=\"cdkey-help\">").unwrap()..];
        let help = help[..help.find("</details>").unwrap()].replace("<wbr>", "");
        assert!(card.find("<form").unwrap() < card.find("cdkey-help").unwrap());
        assert!(help.contains("Where do I find my CD key?"));
        assert!(
            help.contains("CD or DVD case") && help.contains("sticker"),
            "{help}"
        );
        assert!(help.contains("<th>Game</th><th>Registry key</th><th>Value</th>"));
        assert!(
            help.contains("HKEY_LOCAL_MACHINE\\SOFTWARE\\KONAMI\\PES2013"),
            "{help}"
        );
        assert!(help.contains("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\KONAMI\\PES2013"));
        assert!(help.contains("<code>code</code>"));
        assert!(page.contains("cursor: not-allowed"));
    }

    #[test]
    fn play_shows_setup_and_downloads_and_pes4_only_when_enabled() {
        let app = mixed_downloads_app();
        let (cookie, _) = register_and_login(&app, "kira", "correcthorse");
        let mut r = get("/play");
        r.cookie = cookie.clone();
        let reply = app.route(&r);
        assert_eq!(reply.status, 200);
        let page = String::from_utf8(reply.body).unwrap();
        assert!(page.contains("Get playing") && page.contains("href=\"/account#downloads\""));
        assert!(page.contains(
            "PES 2015 to PES 2021: you are signed in through your linked Steam account."
        ));
        assert!(page.contains("PES 4 to PES 2014: sign in with your username and <a href=\"/account\">game password</a>."));
        assert!(!page.contains("play-games") && !page.contains("2008 - 2014"));
        assert!(
            !page.contains("/account/download/"),
            "no direct zip links on Play"
        );
        assert!(!page.contains("PES 4 matches"));
        assert!(page.contains("href=\"/play\""), "Play is always in the nav");

        let mut config =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes6\"\n")
                .unwrap();
        config.pes4.enabled = true;
        config.pes4.port = 15739;
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, _) = register_and_login(&app, "lena", "correcthorse");
        let mut r = get("/play");
        r.cookie = cookie;
        let page = String::from_utf8(app.route(&r).body).unwrap();
        assert!(
            page.contains("<details id=\"pes4\"><summary>PES 4 matches</summary>"),
            "{page}"
        );
        assert!(page.contains("Host a match"));
    }

    #[test]
    fn navigation_links_are_not_recolored_when_visited() {
        assert!(!super::ui::CSS.contains("a:visited { color: var(--link)"));
        assert!(!super::ui::CSS.contains("a, a:visited"));
        let page = String::from_utf8(app().route(&get("/login")).body).unwrap();
        assert!(page.contains("header .brand:visited"));
        assert!(page.contains("details > summary::after"));
    }

    fn steam_title_app() -> WebApp {
        let config =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2017\"\n")
                .unwrap();
        app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        )
    }

    fn downloaded_toml(app: &WebApp, cookie: &str) -> String {
        let mut request = get("/account/download/pes2017");
        request.cookie = cookie.to_string();
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(reply.body)).unwrap();
        let mut toml = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("pes-dnshook.toml").unwrap(), &mut toml)
            .unwrap();
        toml
    }

    /// The zip carries the linked Steam id and the account's secret, and the
    /// same secret on every download until it is reset.
    #[test]
    fn the_downloaded_toml_carries_the_linked_steam_id_and_secret() {
        let app = steam_title_app();
        let (cookie, account) = register_and_login(&app, "dave", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .add_credential(
                account,
                &pes_identity::Credential::Serial("76561198000000042".into()),
            )
            .unwrap();
        let toml = downloaded_toml(&app, &cookie);
        let secret = app
            .identity
            .lock()
            .unwrap()
            .game_files_secret(account)
            .unwrap()
            .expect("made on download");
        assert!(toml.contains("steam_id = \"76561198000000042\""), "{toml}");
        assert!(
            toml.contains(&format!("steam_secret = \"{secret}\"")),
            "{toml}"
        );
        assert_eq!(downloaded_toml(&app, &cookie), toml);
        let page = account_page_body(&app, &cookie);
        assert!(!page.contains("Non-Steam copy"));
        assert!(!page.contains("Issue an identity"));
        assert!(page.contains("Reset game files secret"));
        assert!(!page.contains(&secret));
    }

    /// Without a Steam link there is no identity in the zip and the page asks
    /// for the link.
    #[test]
    fn without_a_steam_link_the_zip_has_no_identity_and_the_page_asks_for_one() {
        let app = steam_title_app();
        let (cookie, account) = register_and_login(&app, "erin", "correcthorse");
        let mut request = get("/account/download/pes2017");
        request.cookie = cookie.clone();
        let refused = app.route(&request);
        assert_eq!(refused.status, 403);
        assert!(String::from_utf8(refused.body)
            .unwrap()
            .contains("Link Steam first"));
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .game_files_secret(account)
                .unwrap(),
            None
        );
        let page = account_page_body(&app, &cookie);
        assert!(page.contains("Link your Steam account first"), "{page}");
        assert!(!page.contains("Reset game files secret"));
    }

    fn pes2008_toml(app: &WebApp, cookie: &str) -> String {
        let mut request = get("/account/download/pes2008");
        request.cookie = cookie.to_string();
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(reply.body)).unwrap();
        let mut toml = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("pes-dnshook.toml").unwrap(), &mut toml)
            .unwrap();
        toml
    }

    /// The PES 2008 zip carries the account's token where a CD key would go,
    /// needs no linked key, and a reset retires the token an old zip holds.
    #[test]
    fn the_pes2008_download_carries_a_token_that_a_reset_retires() {
        let mut config =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2008\"\n")
                .unwrap();
        config.cd_keys = crate::config::shipped_cd_keys();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "gina", "correcthorse");
        let toml = pes2008_toml(&app, &cookie);
        let token = app
            .identity
            .lock()
            .unwrap()
            .pes2008_token(account)
            .unwrap()
            .expect("made on download");
        assert_eq!(token.len(), 20);
        assert!(
            pes_identity::pes2008_code_accepted(&token),
            "the game's own check must pass the issued token"
        );
        assert!(toml.contains(&format!("code = \"{token}\"")), "{toml}");
        assert_eq!(pes2008_toml(&app, &cookie), toml);
        let credential = pes_identity::pes2008_key_credential(&token).unwrap();
        assert!(matches!(
            app.identity.lock().unwrap().resolve(&credential).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));
        let page = account_page_body(&app, &cookie);
        assert!(page.contains("Issued by the server"), "{page}");
        assert!(page.contains(&mask_token(&token)), "{page}");
        assert!(!page.contains(&token), "the full token never shows");
        let card = &page[page.find("id=\"cdkeys\"").unwrap()..];
        assert!(card.contains("/account/pes2008-token/reset"));
        assert!(
            card.contains("<option value=\"pes2008\">"),
            "a player with an original key can add it"
        );

        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut bad = form("/account/pes2008-token/reset", &[("csrf", "wrong")]);
        bad.cookie = cookie.clone();
        assert_eq!(app.route(&bad).status, 403);
        let mut good = form("/account/pes2008-token/reset", &[("csrf", &csrf)]);
        good.cookie = cookie.clone();
        let reply = String::from_utf8(app.route(&good).body).unwrap();
        assert!(
            reply.contains("earlier downloads no longer work"),
            "{reply}"
        );
        let fresh = app
            .identity
            .lock()
            .unwrap()
            .pes2008_token(account)
            .unwrap()
            .unwrap();
        assert_ne!(fresh, token);
        assert!(!matches!(
            app.identity.lock().unwrap().resolve(&credential).unwrap(),
            pes_identity::Resolution::Ok(_)
        ));
    }

    fn pes6_toml(app: &WebApp, cookie: &str) -> String {
        let mut request = get("/account/download/pes6");
        request.cookie = cookie.to_string();
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(reply.body)).unwrap();
        let mut toml = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("pes-dnshook.toml").unwrap(), &mut toml)
            .unwrap();
        toml
    }

    /// The PES6 zip carries an issued key where a CD key would go, needs no
    /// linked key, logs in by the digest of that key and the game password, a
    /// reset retires it, and a key the player linked wins.
    #[test]
    fn the_pes6_download_carries_an_issued_key_a_reset_retires() {
        let mut config =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes6\"\n")
                .unwrap();
        config.cd_keys = crate::config::shipped_cd_keys();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "hana", "correcthorse");
        let page = account_page_body(&app, &cookie);
        assert!(!page.contains("Locked games"), "{page}");
        let toml = pes6_toml(&app, &cookie);
        let key = app
            .identity
            .lock()
            .unwrap()
            .pes6_issued_key(account)
            .unwrap()
            .expect("made on download");
        assert!(pes_identity::pes6_code_accepted(&key));
        assert!(toml.contains(&format!("code = \"{key}\"")), "{toml}");
        assert_eq!(pes6_toml(&app, &cookie), toml);
        let login = |app: &WebApp, key: &str| {
            let mut identity = app.identity.lock().unwrap();
            let password = identity.game_password(account).unwrap().unwrap();
            let digest = pes_identity::pes6_login_digest(key, &password).unwrap();
            identity
                .resolve(&pes_identity::Credential::BearerToken(digest.to_vec()))
                .unwrap()
        };
        assert!(matches!(login(&app, &key), pes_identity::Resolution::Ok(a) if a.id == account));
        let page = account_page_body(&app, &cookie);
        assert!(page.contains("Issued by the server"), "{page}");
        assert!(page.contains(&mask_token(&key)), "{page}");
        assert!(!page.contains(&key), "the full key never shows");
        assert!(page.contains("/account/pes6-key/reset"));

        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut bad = form("/account/pes6-key/reset", &[("csrf", "wrong")]);
        bad.cookie = cookie.clone();
        assert_eq!(app.route(&bad).status, 403);
        let mut good = form("/account/pes6-key/reset", &[("csrf", &csrf)]);
        good.cookie = cookie.clone();
        let reply = String::from_utf8(app.route(&good).body).unwrap();
        assert!(
            reply.contains("earlier downloads no longer work"),
            "{reply}"
        );
        assert!(!matches!(
            login(&app, &key),
            pes_identity::Resolution::Ok(_)
        ));

        // A key the game refuses is not linked; one it accepts is, and then
        // goes into the zip in place of the issued key.
        let mut refused = form(
            "/account/credentials/pes6-cdkey",
            &[("cdkey", "ABCDE12345ABCDE12345"), ("csrf", &csrf)],
        );
        refused.cookie = cookie.clone();
        let body = String::from_utf8(app.route(&refused).body).unwrap();
        assert!(body.contains("not a PES6 key the game accepts"), "{body}");
        let mut own = form(
            "/account/credentials/pes6-cdkey",
            &[("cdkey", "PERK9NNFEKN47USWPMLN"), ("csrf", &csrf)],
        );
        own.cookie = cookie.clone();
        app.route(&own);
        let toml = pes6_toml(&app, &cookie);
        assert!(toml.contains("code = \"PERK9NNFEKN47USWPMLN\""), "{toml}");
    }

    /// A player's original PES 2008 key is validated by the game's own check,
    /// goes into the zip in place of the token, stays unique across accounts,
    /// and unlinking returns the download to the token.
    #[test]
    fn a_real_pes2008_key_is_validated_used_in_the_zip_and_unique() {
        const KEY: &str = "NA9C97ANHSLC46R5JYM9";
        let mut config =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2008\"\n")
                .unwrap();
        config.cd_keys = crate::config::shipped_cd_keys();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "hana", "correcthorse");
        let (other, _) = register_and_login(&app, "ivo", "correcthorse");
        let link = |cookie: &str, typed: &str| {
            let csrf = extract_csrf(&account_page_response(&app, cookie));
            let mut r = form(
                "/account/credentials/cdkey",
                &[("game", "pes2008"), ("cdkey", typed), ("csrf", &csrf)],
            );
            r.cookie = cookie.to_string();
            String::from_utf8(app.route(&r).body).unwrap()
        };
        let linked = |cookie: &str| {
            let mut r = get("/account");
            r.cookie = cookie.to_string();
            let _ = r;
            app.identity
                .lock()
                .unwrap()
                .cd_key(account, "pes2008")
                .unwrap()
        };

        // Refused: right shape, fails the game's check.
        let reply = link(&cookie, "NA9C-97AN-HSLC-46R5-JYM8");
        assert!(
            reply.contains("not a PES 2008 key the game accepts"),
            "{reply}"
        );
        assert_eq!(linked(&cookie), None);
        // No real key: the token is used.
        let toml = pes2008_toml(&app, &cookie);
        let token = app
            .identity
            .lock()
            .unwrap()
            .pes2008_token(account)
            .unwrap()
            .unwrap();
        assert!(toml.contains(&format!("code = \"{token}\"")), "{toml}");

        // Accepted: used in the zip, shown masked with Unlink.
        let reply = link(&cookie, "na9c-97an-hslc-46r5-jym9");
        assert!(reply.contains("PES 2008 linked"), "{reply}");
        assert_eq!(linked(&cookie).as_deref(), Some(KEY));
        let toml = pes2008_toml(&app, &cookie);
        assert!(toml.contains(&format!("code = \"{KEY}\"")), "{toml}");
        assert!(!toml.contains(&token), "{toml}");
        let page = account_page_body(&app, &cookie);
        assert!(page.contains(&mask_token(KEY)), "{page}");
        assert!(!page.contains(KEY), "the full key never shows");
        assert!(page.contains("/account/credentials/pes2008-cdkey/unlink"));
        let credential = pes_identity::pes2008_key_credential(KEY).unwrap();
        assert!(matches!(
            app.identity.lock().unwrap().resolve(&credential).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));

        // Another account cannot take the same key.
        let reply = link(&other, KEY);
        assert!(!reply.contains("PES 2008 linked"), "{reply}");
        assert!(matches!(
            app.identity.lock().unwrap().resolve(&credential).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));

        // Unlink: back to the token.
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut r = form(
            "/account/credentials/pes2008-cdkey/unlink",
            &[("csrf", &csrf)],
        );
        r.cookie = cookie.clone();
        let _ = app.route(&r);
        assert_eq!(linked(&cookie), None);
        let toml = pes2008_toml(&app, &cookie);
        assert!(toml.contains(&format!("code = \"{token}\"")), "{toml}");
    }

    /// The PES 2008 token is a `serial` credential too, but it is not a Steam
    /// link: the Steam card must not list it or offer to unlink it.
    #[test]
    fn the_pes2008_token_is_not_shown_as_a_steam_link() {
        let mut config = Config::from_toml(
            "advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2008\"\n[[titles]]\ntitle = \"pes2017\"\n",
        )
        .unwrap();
        config.cd_keys = crate::config::shipped_cd_keys();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "hana", "correcthorse");
        let _ = pes2008_toml(&app, &cookie);
        let token = app
            .identity
            .lock()
            .unwrap()
            .pes2008_token(account)
            .unwrap()
            .unwrap();
        let page = account_page_body(&app, &cookie);
        let steam = &page[page.find("id=\"steam\"").unwrap()..page.find("id=\"cdkeys\"").unwrap()];
        assert!(!steam.contains("Linked"), "{steam}");
        assert!(!steam.contains("unverified"), "{steam}");
        assert!(
            !steam.contains("/account/credentials/steam/unlink"),
            "{steam}"
        );
        assert!(!steam.contains("pes2008"), "{steam}");
        assert!(page.contains(&mask_token(&token)));
        assert!(!page.contains(&token));
        assert_eq!(linked_steamid(&app, account), None);
        // Unlinking Steam must not delete the token either.
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut unlink = form("/account/credentials/steam/unlink", &[("csrf", &csrf)]);
        unlink.cookie = cookie.clone();
        let _ = app.route(&unlink);
        assert_eq!(
            app.identity.lock().unwrap().pes2008_token(account).unwrap(),
            Some(token.clone())
        );
        let credential = pes_identity::pes2008_key_credential(&token).unwrap();
        assert!(matches!(
            app.identity.lock().unwrap().resolve(&credential).unwrap(),
            pes_identity::Resolution::Ok(a) if a.id == account
        ));
    }

    #[test]
    fn mask_token_keeps_four_at_each_end() {
        assert_eq!(mask_token("ABCDEFGHIJKLMNOPQRST"), "ABCD************QRST");
        assert_eq!(mask_token("ABC"), "***");
    }

    /// Reset needs the CSRF token, replaces the secret, and says what it does.
    #[test]
    fn resetting_the_game_files_secret_replaces_it() {
        let app = steam_title_app();
        let (cookie, account) = register_and_login(&app, "finn", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .add_credential(
                account,
                &pes_identity::Credential::Serial("76561198000000043".into()),
            )
            .unwrap();
        downloaded_toml(&app, &cookie);
        let held = || {
            app.identity
                .lock()
                .unwrap()
                .game_files_secret(account)
                .unwrap()
                .unwrap()
        };
        let before = held();
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut bad = form("/account/game-files-secret/reset", &[("csrf", "wrong")]);
        bad.cookie = cookie.clone();
        assert_eq!(app.route(&bad).status, 403);
        assert_eq!(held(), before);
        let mut good = form("/account/game-files-secret/reset", &[("csrf", &csrf)]);
        good.cookie = cookie.clone();
        let reply = String::from_utf8(app.route(&good).body).unwrap();
        assert!(
            reply.contains("earlier downloads no longer work"),
            "{reply}"
        );
        assert_ne!(held(), before);
        assert!(downloaded_toml(&app, &cookie).contains(&held()));
    }

    #[test]
    fn a_profile_url_is_accepted_the_same_as_a_bare_id() {
        let app = app();
        let (cookie, _) = register_and_login(&app, "bob", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[
                (
                    "steamid",
                    "https://steamcommunity.com/profiles/76561198000000043/",
                ),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        let reply = app.route(&request);
        assert!(String::from_utf8(reply.body)
            .unwrap()
            .contains("Steam ID linked"));
    }

    #[test]
    fn an_unresolvable_vanity_name_is_refused_without_linking_anything() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "carol", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        for bad in [
            "not-an-id",
            "12345",
            "https://steamcommunity.com/id/somevanityname",
        ] {
            let mut request = form(
                "/account/credentials/steam",
                &[("steamid", bad), ("csrf", &csrf)],
            );
            request.cookie = cookie.clone();
            let body = String::from_utf8(app.route(&request).body).unwrap();
            assert!(body.contains("No Steam profile exists"), "{bad}: {body}");
        }
        assert!(app
            .identity
            .lock()
            .unwrap()
            .credentials_of(account)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_malformed_profiles_link_is_rejected_without_a_network_call() {
        let app = app();
        let (cookie, _) = register_and_login(&app, "carolyn", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[
                (
                    "steamid",
                    "https://steamcommunity.com/profiles/not-17-digits",
                ),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("SteamID64"), "{body}");
    }

    #[test]
    fn a_vanity_url_resolves_and_links_the_id64_it_names() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default().with_vanity(
            "somebody",
            "76561198000000051",
            "Somebody",
        );
        let app = app_with(Config::default(), SteamVerifyMode::None, fetcher);
        let (cookie, account) = register_and_login(&app, "mallory", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[
                ("steamid", "https://steamcommunity.com/id/somebody"),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("Steam ID linked"), "{body}");
        let creds = app
            .identity
            .lock()
            .unwrap()
            .credentials_of(account)
            .unwrap();
        assert!(creds.contains(&("serial".to_string(), "76561198000000051".to_string())));
    }

    #[test]
    fn a_bare_vanity_name_resolves_the_same_way_as_its_url() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default().with_vanity(
            "bareName",
            "76561198000000052",
            "Bare",
        );
        let app = app_with(Config::default(), SteamVerifyMode::None, fetcher);
        let (cookie, account) = register_and_login(&app, "oscar", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "barename"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("Steam ID linked"), "{body}");
        let creds = app
            .identity
            .lock()
            .unwrap()
            .credentials_of(account)
            .unwrap();
        assert!(creds.contains(&("serial".to_string(), "76561198000000052".to_string())));
    }

    #[test]
    fn a_steamid_already_linked_to_another_account_is_refused() {
        let app = app();
        let (owner_cookie, owner) = register_and_login(&app, "owner", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &owner_cookie));
        let mut link = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000044"), ("csrf", &csrf)],
        );
        link.cookie = owner_cookie;
        app.route(&link);

        let (claimant_cookie, _) = register_and_login(&app, "claimant", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &claimant_cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000044"), ("csrf", &csrf)],
        );
        request.cookie = claimant_cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(
            body.contains("already linked to a different account"),
            "{body}"
        );

        let creds = app.identity.lock().unwrap().credentials_of(owner).unwrap();
        assert!(
            creds.contains(&("serial".to_string(), "76561198000000044".to_string())),
            "ownership unchanged"
        );
    }

    fn account_page_response(app: &WebApp, cookie: &str) -> HttpResponse {
        let mut r = get("/account");
        r.cookie = cookie.to_string();
        app.route(&r)
    }

    #[test]
    fn exists_mode_refuses_a_profile_that_does_not_exist() {
        let app = app_with(
            Config::default(),
            SteamVerifyMode::Exists,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, _) = register_and_login(&app, "dana", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000045"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("No Steam profile exists"), "{body}");
    }

    #[test]
    fn exists_mode_stores_the_persona_name_of_a_profile_that_does_exist() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default().with_profile(
            "76561198000000046",
            SteamProfile::Found {
                persona_name: "Some Player".into(),
                summary: String::new(),
            },
        );
        let app = app_with(Config::default(), SteamVerifyMode::Exists, fetcher);
        let (cookie, account) = register_and_login(&app, "erin", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000046"), ("csrf", &csrf)],
        );
        request.cookie = cookie.clone();
        app.route(&request);

        let (persona, verified) = app.identity.lock().unwrap().steam_profile(account).unwrap();
        assert_eq!(persona.as_deref(), Some("Some Player"));
        assert!(verified);
        assert!(account_page_body(&app, &cookie).contains("Some Player"));
    }

    /// A persona name is Steam's own free text and must never be trusted as
    /// HTML on this page.
    #[test]
    fn a_persona_name_with_markup_is_escaped_on_the_account_page() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default().with_profile(
            "76561198000000047",
            SteamProfile::Found {
                persona_name: "<script>alert(1)</script>".into(),
                summary: String::new(),
            },
        );
        let app = app_with(Config::default(), SteamVerifyMode::Exists, fetcher);
        let (cookie, _) = register_and_login(&app, "frank", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000047"), ("csrf", &csrf)],
        );
        request.cookie = cookie.clone();
        app.route(&request);

        let body = account_page_body(&app, &cookie);
        assert!(!body.contains("<script>alert(1)</script>"), "{body}");
        assert!(body.contains("&lt;script&gt;"), "{body}");
    }

    /// A key outside the PES5/PES6 family is only ever checked for length,
    /// never for content, so it must go through `esc` like any other stored
    /// value. (A PES5/PES6 key with markup in it is refused outright; see
    /// `normalise_cd_key`.)
    #[test]
    fn a_cd_key_with_markup_is_escaped_on_the_account_page() {
        let app = app();
        let (cookie, account) = register_and_login(&app, "grace", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let key = "<script>alert(1)</a>";
        assert_eq!(key.len(), 20);
        let mut refused = form(
            "/account/credentials/pes6-cdkey",
            &[("cdkey", key), ("csrf", &csrf)],
        );
        refused.cookie = cookie.clone();
        assert!(
            String::from_utf8_lossy(&app.route(&refused).body).contains("20 letters and digits")
        );
        // A grouped title refuses markup too, so a stored value of that shape
        // can only come from a deployment whose entry names no format.
        app.identity
            .lock()
            .unwrap()
            .link_cd_key(account, "pes2009", key, false)
            .unwrap();

        let body = account_page_body(&app, &cookie);
        assert!(!body.contains("<script>alert(1)</a>"), "{body}");
        assert!(body.contains("&lt;scr"), "{body}");
    }

    #[test]
    fn profile_code_mode_links_once_the_code_is_found_on_the_profile() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default().with_profile(
            "76561198000000048",
            SteamProfile::Found {
                persona_name: "me [TESTCODE]".into(),
                summary: String::new(),
            },
        );
        let app = app_with(Config::default(), SteamVerifyMode::ProfileCode, fetcher);
        let (cookie, account) = register_and_login(&app, "henry", "correcthorse");
        // Loading the page issues a code as a side effect; overwrite it with
        // the one this test's fake profile actually carries, rather than
        // reading a randomly generated one back out just to echo it.
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        app.steam_codes
            .lock()
            .unwrap()
            .insert(account, ("TESTCODE".to_string(), std::time::Instant::now()));

        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000048"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("Steam ID linked"), "{body}");
    }

    #[test]
    fn profile_code_mode_refuses_when_the_code_is_not_on_the_profile() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default().with_profile(
            "76561198000000049",
            SteamProfile::Found {
                persona_name: "no code here".into(),
                summary: String::new(),
            },
        );
        let app = app_with(Config::default(), SteamVerifyMode::ProfileCode, fetcher);
        let (cookie, _) = register_and_login(&app, "iris", "correcthorse");
        account_page_body(&app, &cookie);
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000049"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("Code not found"), "{body}");
    }

    #[test]
    fn profile_code_mode_reissues_an_expired_code() {
        let app = app_with(
            Config::default(),
            SteamVerifyMode::ProfileCode,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "jack", "correcthorse");
        // Extracted before the code is expired: reading the page again to
        // fetch a fresh csrf would itself notice the expiry and reissue the
        // code, which would defeat the point of this test.
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        {
            let mut codes = app.steam_codes.lock().unwrap();
            let (code, _) = codes.get(&account).unwrap().clone();
            codes.insert(
                account,
                (
                    code,
                    std::time::Instant::now() - STEAM_CODE_TTL - std::time::Duration::from_secs(1),
                ),
            );
        }
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000050"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        let body = String::from_utf8(app.route(&request).body).unwrap();
        assert!(body.contains("expired"), "{body}");
    }

    // --- Sign in through Steam ------------------------------------------------

    use crate::steam_openid::{FakeSteamOpenIdVerifier, STEAM_OPENID_ENDPOINT};

    const PUBLIC: &str = "https://pes.example.com";

    fn openid_app(verifier: FakeSteamOpenIdVerifier) -> WebApp {
        openid_app_with(
            verifier,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        )
    }

    fn openid_app_with(
        verifier: FakeSteamOpenIdVerifier,
        fetcher: crate::steam_verify::FakeSteamProfileFetcher,
    ) -> WebApp {
        let config = Config::from_toml(&format!(
            "[[titles]]\ntitle = \"pes2021\"\n[web]\nport = 8080\npublic_url = \"{PUBLIC}/\"\n"
        ))
        .unwrap();
        app_with_openid(config, SteamVerifyMode::OpenId, fetcher, verifier)
    }

    /// Start a sign-in from `path` and return the parameters of the URL it
    /// sends the browser to.
    fn start_openid(app: &WebApp, cookie: &str, csrf: &str, path: &str) -> HashMap<String, String> {
        let mut request = form(path, &[("csrf", csrf)]);
        request.cookie = cookie.to_string();
        let reply = app.route(&request);
        assert_eq!(reply.status, 302);
        let url = location(&reply);
        let (endpoint, query) = url.split_once('?').expect("a query");
        assert_eq!(endpoint, STEAM_OPENID_ENDPOINT);
        form_fields(query)
    }

    fn state_of(redirect: &HashMap<String, String>) -> String {
        redirect["openid.return_to"]
            .rsplit_once("state=")
            .unwrap()
            .1
            .to_string()
    }

    /// What Steam would send back for `steamid`, in the shape its OpenID
    /// provider documents. Nothing here is signed: the fake verifier stands
    /// in for Steam's check of that.
    fn assertion(return_to: &str, steamid: &str) -> Vec<(String, String)> {
        let claimed = format!("https://steamcommunity.com/openid/id/{steamid}");
        [
            ("openid.ns", "http://specs.openid.net/auth/2.0"),
            ("openid.mode", "id_res"),
            ("openid.op_endpoint", STEAM_OPENID_ENDPOINT),
            ("openid.claimed_id", claimed.as_str()),
            ("openid.identity", claimed.as_str()),
            ("openid.return_to", return_to),
            ("openid.response_nonce", "2026-09-28T12:00:00Zc0ffee"),
            ("openid.assoc_handle", "1234567890"),
            (
                "openid.signed",
                "signed,op_endpoint,claimed_id,identity,return_to,response_nonce,assoc_handle",
            ),
            ("openid.sig", "c2lnbmF0dXJl+/="),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn callback(cookie: &str, state: &str, fields: &[(String, String)]) -> HttpRequest {
        let mut query = format!("state={state}");
        for (k, v) in fields {
            query += &format!("&{k}={}", steam_openid::percent_encode(v));
        }
        HttpRequest {
            query,
            cookie: cookie.to_string(),
            ..get(OPENID_CALLBACK_PATH)
        }
    }

    fn with_field(
        mut fields: Vec<(String, String)>,
        key: &str,
        value: &str,
    ) -> Vec<(String, String)> {
        fields.iter_mut().find(|(k, _)| k == key).unwrap().1 = value.to_string();
        fields
    }

    fn linked_steamid(app: &WebApp, account: UserId) -> Option<String> {
        let creds = app
            .identity
            .lock()
            .unwrap()
            .credentials_of(account)
            .unwrap();
        steam_serial(&creds).map(str::to_string)
    }

    #[test]
    fn linking_starts_with_a_redirect_to_steam_carrying_this_servers_own_urls() {
        let app = openid_app(FakeSteamOpenIdVerifier::default());
        let (cookie, _) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        let state = state_of(&params);
        assert_eq!(state.len(), 32);
        assert!(state.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(params["openid.ns"], "http://specs.openid.net/auth/2.0");
        assert_eq!(params["openid.mode"], "checkid_setup");
        assert_eq!(
            params["openid.return_to"],
            format!("{PUBLIC}/account/steam/openid/callback?state={state}")
        );
        assert_eq!(params["openid.realm"], PUBLIC);
        assert_eq!(
            params["openid.identity"],
            "http://specs.openid.net/auth/2.0/identifier_select"
        );
        assert_eq!(
            params["openid.claimed_id"],
            "http://specs.openid.net/auth/2.0/identifier_select"
        );
        assert_eq!(params.len(), 6);
    }

    #[test]
    fn starting_needs_the_csrf_token() {
        let app = openid_app(FakeSteamOpenIdVerifier::default());
        let (cookie, _) = register_and_login(&app, "alice", "correcthorse");
        let mut request = form("/account/steam/openid/start", &[("csrf", "wrong")]);
        request.cookie = cookie;
        assert_eq!(app.route(&request).status, 403);
    }

    #[test]
    fn a_confirmed_assertion_links_the_steamid_as_verified() {
        let verifier = FakeSteamOpenIdVerifier::answering(true);
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default().with_profile(
            "76561198000000042",
            SteamProfile::Found {
                persona_name: "Some Player".into(),
                summary: String::new(),
            },
        );
        let app = openid_app_with(verifier.clone(), fetcher);
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        let fields = assertion(&params["openid.return_to"], "76561198000000042");

        let reply = app.route(&callback(&cookie, &state_of(&params), &fields));
        assert_eq!(location(&reply), "/account");
        assert_eq!(
            linked_steamid(&app, account).as_deref(),
            Some("76561198000000042")
        );
        assert_eq!(
            app.identity.lock().unwrap().steam_profile(account).unwrap(),
            (Some("Some Player".to_string()), true)
        );
        assert!(account_page_body(&app, &cookie).contains("Steam account linked"));

        // Every openid.* field went back to Steam, the mode swapped, and
        // nothing of this server's own.
        let sent = verifier.requests.lock().unwrap()[0].clone();
        let mut expected = with_field(fields, "openid.mode", "check_authentication");
        expected.sort();
        assert_eq!(sent, expected);
    }

    #[test]
    fn a_failed_persona_fetch_leaves_the_link_in_place() {
        let fetcher = crate::steam_verify::FakeSteamProfileFetcher::default()
            .with_network_failure("76561198000000042");
        let app = openid_app_with(FakeSteamOpenIdVerifier::answering(true), fetcher);
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        let fields = assertion(&params["openid.return_to"], "76561198000000042");
        app.route(&callback(&cookie, &state_of(&params), &fields));
        assert_eq!(
            linked_steamid(&app, account).as_deref(),
            Some("76561198000000042")
        );
        assert_eq!(
            app.identity.lock().unwrap().steam_profile(account).unwrap(),
            (None, true)
        );
    }

    #[test]
    fn steam_answering_is_valid_false_links_nothing() {
        let verifier = FakeSteamOpenIdVerifier::answering(false);
        let app = openid_app(verifier.clone());
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        let fields = assertion(&params["openid.return_to"], "76561198000000042");
        let reply = app.route(&callback(&cookie, &state_of(&params), &fields));
        assert_eq!(location(&reply), "/account");
        assert_eq!(verifier.request_count(), 1);
        assert_eq!(linked_steamid(&app, account), None);
        assert!(account_page_body(&app, &cookie).contains("Steam sign-in failed"));
    }

    #[test]
    fn an_unreachable_steam_links_nothing() {
        let app = openid_app(FakeSteamOpenIdVerifier::failing());
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        let fields = assertion(&params["openid.return_to"], "76561198000000042");
        app.route(&callback(&cookie, &state_of(&params), &fields));
        assert_eq!(linked_steamid(&app, account), None);
        assert!(account_page_body(&app, &cookie).contains("Could not reach Steam"));
    }

    /// Each of these is caught before Steam is asked anything.
    #[test]
    fn a_callback_that_fails_a_local_check_is_refused_without_asking_steam() {
        let verifier = FakeSteamOpenIdVerifier::answering(true);
        let app = openid_app(verifier.clone());
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        type Tamper = fn(String, Vec<(String, String)>) -> (String, Vec<(String, String)>);
        let cases: [(&str, Tamper); 8] = [
            ("a bad state", |_, f| ("0".repeat(32), f)),
            ("no state", |_, f| (String::new(), f)),
            ("a wrong op_endpoint", |s, f| {
                (
                    s,
                    with_field(f, "openid.op_endpoint", "https://evil.example/openid/login"),
                )
            }),
            ("a mismatched return_to", |s, f| {
                let other = format!(
                    "{PUBLIC}/account/steam/openid/callback?state={}",
                    "1".repeat(32)
                );
                (s, with_field(f, "openid.return_to", &other))
            }),
            ("a return_to on another host", |s, f| {
                let other = format!("https://evil.example/account/steam/openid/callback?state={s}");
                (s, with_field(f, "openid.return_to", &other))
            }),
            ("a malformed claimed_id", |s, f| {
                let bad = "https://steamcommunity.com/openid/id/1234";
                (
                    s,
                    with_field(
                        with_field(f, "openid.claimed_id", bad),
                        "openid.identity",
                        bad,
                    ),
                )
            }),
            ("an identity unlike the claimed_id", |s, f| {
                (
                    s,
                    with_field(
                        f,
                        "openid.identity",
                        "https://steamcommunity.com/openid/id/76561198000000099",
                    ),
                )
            }),
            ("a mode other than id_res", |s, f| {
                (s, with_field(f, "openid.mode", "cancel"))
            }),
        ];
        for (what, tamper) in cases {
            let csrf = extract_csrf(&account_page_response(&app, &cookie));
            let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
            let (state, fields) = tamper(
                state_of(&params),
                assertion(&params["openid.return_to"], "76561198000000042"),
            );
            let reply = app.route(&callback(&cookie, &state, &fields));
            assert_eq!(location(&reply), "/account", "{what}");
            assert!(
                account_page_body(&app, &cookie).contains("Steam sign-in failed"),
                "{what}"
            );
            assert_eq!(verifier.request_count(), 0, "{what} reached Steam");
            assert_eq!(linked_steamid(&app, account), None, "{what}");
        }
    }

    #[test]
    fn a_state_is_good_for_one_callback() {
        let verifier = FakeSteamOpenIdVerifier::answering(true);
        let app = openid_app(verifier.clone());
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        let fields = assertion(&params["openid.return_to"], "76561198000000042");
        app.route(&callback(&cookie, &state_of(&params), &fields));
        assert_eq!(
            linked_steamid(&app, account).as_deref(),
            Some("76561198000000042")
        );
        account_page_body(&app, &cookie);

        app.route(&callback(&cookie, &state_of(&params), &fields));
        assert_eq!(
            verifier.request_count(),
            1,
            "the replay never reached Steam"
        );
        assert!(account_page_body(&app, &cookie).contains("Steam sign-in failed"));
    }

    #[test]
    fn an_expired_state_is_refused_without_asking_steam() {
        let verifier = FakeSteamOpenIdVerifier::answering(true);
        let app = openid_app(verifier.clone());
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        for session in app.sessions.lock().unwrap().values_mut() {
            if let Some(pending) = session.steam_openid.as_mut() {
                pending.issued -= OPENID_TTL;
            }
        }
        let fields = assertion(&params["openid.return_to"], "76561198000000042");
        app.route(&callback(&cookie, &state_of(&params), &fields));
        assert_eq!(verifier.request_count(), 0);
        assert_eq!(linked_steamid(&app, account), None);
    }

    #[test]
    fn a_steamid_linked_to_another_account_is_refused_through_steam_too() {
        let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
        let (_, owner) = register_and_login(&app, "owner", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .add_credential(owner, &Credential::Serial("76561198000000044".into()))
            .unwrap();

        let (cookie, claimant) = register_and_login(&app, "claimant", "correcthorse");
        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let params = start_openid(&app, &cookie, &csrf, "/account/steam/openid/start");
        let fields = assertion(&params["openid.return_to"], "76561198000000044");
        app.route(&callback(&cookie, &state_of(&params), &fields));
        assert!(account_page_body(&app, &cookie).contains("already linked to a different account"));
        assert_eq!(linked_steamid(&app, claimant), None);
        assert_eq!(
            linked_steamid(&app, owner).as_deref(),
            Some("76561198000000044")
        );
    }

    /// A callback arriving from Steam carries no `SameSite=Strict` cookie; it
    /// gets a page that reloads from this site, and sets no cookie itself.
    #[test]
    fn a_cookieless_callback_is_reloaded_once_from_this_site() {
        let app = openid_app(FakeSteamOpenIdVerifier::answering(true));
        let request = HttpRequest {
            query: "state=ab&openid.mode=id_res".into(),
            ..get(OPENID_CALLBACK_PATH)
        };
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        assert!(!has_cookie(&reply));
        let body = String::from_utf8(reply.body).unwrap();
        assert!(
            body.contains(
                "url=/account/steam/openid/callback?state=ab&amp;openid.mode=id_res&amp;bounce=1"
            ),
            "{body}"
        );

        let again = HttpRequest {
            query: "state=ab&openid.mode=id_res&bounce=1".into(),
            ..get(OPENID_CALLBACK_PATH)
        };
        let body = String::from_utf8(app.route(&again).body).unwrap();
        assert!(
            body.contains("Steam sign-in failed"),
            "no second reload: {body}"
        );
    }

    #[test]
    fn openid_mode_offers_only_the_steam_button_and_refuses_the_text_box() {
        let app = openid_app(FakeSteamOpenIdVerifier::default());
        let (cookie, account) = register_and_login(&app, "alice", "correcthorse");
        let body = account_page_body(&app, &cookie);
        assert!(
            body.contains("action=\"/account/steam/openid/start\""),
            "{body}"
        );
        assert!(!body.contains("name=\"steamid\""), "{body}");

        let csrf = extract_csrf(&account_page_response(&app, &cookie));
        let mut request = form(
            "/account/credentials/steam",
            &[("steamid", "76561198000000042"), ("csrf", &csrf)],
        );
        request.cookie = cookie;
        assert!(String::from_utf8(app.route(&request).body)
            .unwrap()
            .contains("Use Sign in through Steam"));
        assert_eq!(linked_steamid(&app, account), None);
    }

    // --- Game files and server configuration downloads -----------------------

    #[test]
    fn a_configured_deployment_offers_and_serves_a_zip_per_game() {
        let config = Config::from_toml(
            "advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2013\"\nports = { gate = 15010 }\n",
        )
        .unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "kate", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .link_cd_key(account, "pes2013", "AAAA-BBBB-CCCC-DDDD-EEEE", false)
            .unwrap();
        let page = account_page_body(&app, &cookie);
        assert!(
            page.contains("href=\"/account/download/pes2013\">PES 2013</a>")
                && !page.contains("Download game files"),
            "{page}"
        );

        let mut request = get("/account/download/pes2013");
        request.cookie = cookie.clone();
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        assert!(reply
            .headers
            .iter()
            .any(|(n, v)| n == "Content-Disposition" && v.contains("pes2013-files.zip")));
        assert!(!reply.body.is_empty());

        for other in ["pes2021", "nonsense"] {
            let mut request = get(&format!("/account/download/{other}"));
            request.cookie = cookie.clone();
            assert_eq!(app.route(&request).status, 404, "{other}");
        }
    }

    #[test]
    fn an_anonymous_visitor_is_sent_to_login_instead_of_a_download() {
        let config = Config::from_toml("[[titles]]\ntitle = \"pes2013\"\n").unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        for path in ["/account/download/pes2013", "/account/download/nonsense"] {
            let reply = app.route(&get(path));
            assert_eq!(reply.status, 302, "{path}");
            assert!(
                reply
                    .headers
                    .iter()
                    .any(|(n, v)| n == "Location" && v == "/login"),
                "{path}"
            );
            assert!(!reply.body.starts_with(b"PK"), "{path}");
        }
    }

    #[test]
    fn the_account_page_has_a_collapsed_hosts_file_alternative() {
        let config =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[[titles]]\ntitle = \"pes2013\"\n")
                .unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, _) = register_and_login(&app, "mia", "correcthorse");
        let page = account_page_body(&app, &cookie);
        assert!(
            page.contains("<details><summary>Alternative: hosts file (unsupported)</summary>")
                && !page.contains("<details open")
                && page.contains("203.0.113.7 pes13-pc-gate.winning-eleven.net")
                && page.contains("DLL needed anyway")
                && !page.contains("setup.bat"),
            "{page}"
        );
    }

    #[test]
    fn a_deployment_with_no_titles_at_all_offers_no_download_button() {
        let app = app_with(
            Config {
                titles: Vec::new(),
                ..Config::default()
            },
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, _) = register_and_login(&app, "leo", "correcthorse");
        assert!(!account_page_body(&app, &cookie).contains("/account/download/"));
    }

    #[test]
    fn the_admin_page_offers_the_redacted_server_configuration_for_download() {
        let config = Config::from_toml("[auth]\nsteam_api_key = \"top-secret\"\n").unwrap();
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, id) = register_and_login(&app, "root", "correcthorse");
        app.identity.lock().unwrap().set_admin(id, true).unwrap();
        let (cookie, _) = relogin(&app, cookie, "root", "correcthorse");

        let mut request = get("/admin/config");
        request.cookie = cookie;
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);
        let body = String::from_utf8(reply.body).unwrap();
        assert!(!body.contains("top-secret"), "{body}");
        assert!(body.contains("<set>"), "{body}");
    }

    fn extract_csrf(response: &HttpResponse) -> String {
        let body = String::from_utf8(response.body.clone()).unwrap();
        let marker = "name=\"csrf\" value=\"";
        let start = body.find(marker).expect("a csrf field") + marker.len();
        body[start..].split('"').next().unwrap().to_string()
    }

    fn location(response: &HttpResponse) -> String {
        response
            .headers
            .iter()
            .find(|(n, _)| n == "Location")
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    }

    fn register_and_login(app: &WebApp, username: &str, password: &str) -> (String, UserId) {
        let page = app.route(&get("/register"));
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut request = form(
            "/register",
            &[
                ("username", username),
                ("password", password),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        let cookie = cookie_from(&app.route(&request));
        let account = app
            .identity
            .lock()
            .unwrap()
            .account_by_username(username)
            .unwrap()
            .unwrap()
            .id;
        (cookie, account)
    }

    /// A fresh cookie and a fresh login, for a session that has to see a
    /// change (like a newly granted admin flag) made after it first logged in.
    fn relogin(
        app: &WebApp,
        _old_cookie: String,
        username: &str,
        password: &str,
    ) -> (String, UserId) {
        let page = app.route(&get("/login"));
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut request = form(
            "/login",
            &[
                ("username", username),
                ("password", password),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        let cookie = cookie_from(&app.route(&request));
        let account = app
            .identity
            .lock()
            .unwrap()
            .account_by_username(username)
            .unwrap()
            .unwrap()
            .id;
        (cookie, account)
    }

    /// An admin app with a real (in-memory) database behind it, for the
    /// pages that read or write it: the audit log, the chat log, the runtime
    /// IP ban list. Returns the logged-in admin's cookie alongside.
    fn admin_app_with_storage() -> (WebApp, String) {
        let mut config = Config::default();
        if config.cd_keys.is_empty() {
            config.cd_keys = crate::config::shipped_cd_keys();
        }
        let storage = Arc::new(Mutex::new(
            pes_storage_sqlite::SqliteStorage::in_memory().unwrap(),
        ));
        let app = WebApp::new(
            Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
            Some(storage),
            None,
            Arc::new(config),
            SteamVerifyMode::None,
            Arc::new(crate::steam_verify::FakeSteamProfileFetcher::default()),
            Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
            crate::web_content::AnnouncementsAdmin::in_memory(),
        )
        .with_access(Arc::new(
            pes_era_fixedbinary::access::AccessPolicy::default(),
        ));
        let (cookie, admin_id) = register_and_login(&app, "root", "adminpass1");
        app.identity
            .lock()
            .unwrap()
            .set_admin(admin_id, true)
            .unwrap();
        let (cookie, _) = relogin(&app, cookie, "root", "adminpass1");
        (app, cookie)
    }

    /// [`admin_app_with_storage`], with a [`pes_era_keyvalue::konami_login::KonamiLogins`]
    /// wired in too, returned alongside so a test can check what a ban did to it.
    fn admin_app_with_storage_and_konami(
    ) -> (WebApp, String, pes_era_keyvalue::konami_login::KonamiLogins) {
        let mut config = Config::default();
        if config.cd_keys.is_empty() {
            config.cd_keys = crate::config::shipped_cd_keys();
        }
        let storage = Arc::new(Mutex::new(
            pes_storage_sqlite::SqliteStorage::in_memory().unwrap(),
        ));
        let konami = pes_era_keyvalue::konami_login::KonamiLogins::new(
            pes_era_keyvalue::konami_login::Unbound::Refuse,
        );
        let app = WebApp::new(
            Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
            Some(storage),
            None,
            Arc::new(config),
            SteamVerifyMode::None,
            Arc::new(crate::steam_verify::FakeSteamProfileFetcher::default()),
            Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
            crate::web_content::AnnouncementsAdmin::in_memory(),
        )
        .with_access(Arc::new(
            pes_era_fixedbinary::access::AccessPolicy::default(),
        ))
        .with_konami_logins(konami.clone());
        let (cookie, admin_id) = register_and_login(&app, "root", "adminpass1");
        app.identity
            .lock()
            .unwrap()
            .set_admin(admin_id, true)
            .unwrap();
        let (cookie, _) = relogin(&app, cookie, "root", "adminpass1");
        (app, cookie, konami)
    }

    #[test]
    fn banning_an_account_revokes_its_konami_id_login_cache() {
        let (app, cookie, konami) = admin_app_with_storage_and_konami();
        // `register` sets `username` to the name given, which is what
        // `konami_login` keys its cache on (PES 2013's `loginid`/`uname`).
        let account = app
            .identity
            .lock()
            .unwrap()
            .register("player1", "whatever8")
            .unwrap();
        konami.record("player1", "secret");
        assert!(
            konami.admits_password("player1", Some("secret")),
            "issued before the ban"
        );

        let page = app.route(&{
            let mut r = get(&format!("/admin/accounts/{}", account.get()));
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let mut ban = form(
            &format!("/admin/accounts/{}/ban", account.get()),
            &[("reason", "cheating"), ("csrf", &csrf)],
        );
        ban.cookie = cookie;
        assert_eq!(app.route(&ban).status, 302);

        assert!(
            !konami.admits_password("player1", Some("secret")),
            "the ban revoked the cached login"
        );
    }

    #[test]
    fn the_lobby_editor_refuses_removing_a_lobby_in_use_and_renames_the_server() {
        let (app, cookie) = admin_app_with_storage();
        let board: LobbyBoard = Arc::new(Mutex::new(vec![pes_world::world::LobbyRow {
            title: pes_proto::Title::Pes6,
            id: pes_world::ids::LobbyId(1),
            name: "England".into(),
            capacity: 100,
            max_rooms: 40,
            type_code: 0x5f,
            flags: Default::default(),
            occupants: 2,
            rooms: 0,
        }]));
        let app = app.with_lobbies(board);
        let page = app.route(&{
            let mut r = get("/admin/lobbies");
            r.cookie = cookie.clone();
            r
        });
        let body = String::from_utf8_lossy(&page.body).into_owned();
        assert!(
            body.contains("England") && body.contains("Server name"),
            "{body}"
        );
        let csrf = extract_csrf(&page);
        let mut remove = form(
            "/admin/lobbies",
            &[
                ("title", "pes6"),
                ("id_0", "1"),
                ("name_0", "England"),
                ("remove_0", "1"),
                ("csrf", &csrf),
            ],
        );
        remove.cookie = cookie.clone();
        let refused = app.route(&remove);
        assert_eq!(refused.status, 400);
        assert!(String::from_utf8_lossy(&refused.body).contains("not empty"));
        let mut rename = form(
            "/admin/settings/server-name",
            &[("name", "Sixty"), ("csrf", &csrf)],
        );
        rename.cookie = cookie;
        assert_eq!(app.route(&rename).status, 302);
        assert_eq!(app.access.as_ref().unwrap().server_name(), "Sixty");
    }

    #[test]
    fn the_mail_form_takes_a_subject_of_up_to_64_bytes() {
        use pes_storage::Storage as _;
        let (app, cookie) = admin_app_with_storage();
        let p1 = Event::ProfileCreated {
            profile: ProfileId(70),
            user: UserId(1),
            name: "p1".into(),
            slot: 0,
        };
        app.storage
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .apply(1, &[p1])
            .unwrap();
        let page = app.route(&{
            let mut r = get("/admin/rooms");
            r.cookie = cookie.clone();
            r
        });
        assert!(String::from_utf8_lossy(&page.body).contains("Mail a player"));
        let csrf = extract_csrf(&page);
        let long = "s".repeat(65);
        let mut bad = form(
            "/admin/mail",
            &[
                ("to", "p1"),
                ("subject", &long),
                ("body", "x"),
                ("csrf", &csrf),
            ],
        );
        bad.cookie = cookie.clone();
        assert_eq!(app.route(&bad).status, 400);
        let mut ok = form(
            "/admin/mail",
            &[
                ("to", "p1"),
                ("subject", "Hello"),
                ("body", "x"),
                ("csrf", &csrf),
            ],
        );
        ok.cookie = cookie;
        assert_eq!(app.route(&ok).status, 302);
    }

    #[test]
    fn with_signup_approval_a_new_account_waits_for_an_admin() {
        let mut config = Config::default();
        config.web.signup_approval = true;
        let app = WebApp::new(
            Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
            None,
            None,
            Arc::new(config),
            SteamVerifyMode::None,
            Arc::new(crate::steam_verify::FakeSteamProfileFetcher::default()),
            Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
            crate::web_content::AnnouncementsAdmin::in_memory(),
        );
        let page = app.route(&get("/register"));
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut request = form(
            "/register",
            &[
                ("username", "newcomer"),
                ("password", "whatever8"),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        let answer = app.route(&request);
        assert!(String::from_utf8_lossy(&answer.body).contains("waits for an administrator"));
        let account = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("newcomer")
            .unwrap()
            .unwrap()
            .id;
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .account_row(account)
                .unwrap()
                .unwrap()
                .status,
            "pending"
        );
        app.identity
            .lock()
            .unwrap()
            .set_pending(account, false)
            .unwrap();
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .account_row(account)
                .unwrap()
                .unwrap()
                .status,
            "active"
        );
    }

    #[test]
    fn a_deleted_account_cannot_log_in_until_it_is_restored() {
        use pes_identity::{AuthMode, Credential, LoginBackend, Resolution};
        let (app, cookie) = admin_app_with_storage();
        let account = app
            .identity
            .lock()
            .unwrap()
            .register("player1", "whatever8")
            .unwrap();
        app.identity
            .lock()
            .unwrap()
            .add_credential(account, &Credential::Serial("SERIAL1".into()))
            .unwrap();
        let path = format!("/admin/accounts/{}", account.get());
        let page = app.route(&{
            let mut r = get(&path);
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let post = |action: &str| {
            let mut r = form(&format!("{path}/{action}"), &[("csrf", &csrf)]);
            r.cookie = cookie.clone();
            assert_eq!(app.route(&r).status, 302, "{action}");
        };
        let login = || {
            app.identity
                .lock()
                .unwrap()
                .login(&Credential::Serial("SERIAL1".into()), AuthMode::Open, "x")
                .unwrap()
        };
        post("delete-account");
        assert!(
            matches!(login(), Resolution::Refused(_)),
            "refused, never provisioned afresh"
        );
        assert!(app
            .identity
            .lock()
            .unwrap()
            .verify_login("player1", "whatever8")
            .unwrap()
            .is_none());
        post("restore-account");
        assert!(matches!(login(), Resolution::Ok(_)));
        assert!(app
            .identity
            .lock()
            .unwrap()
            .verify_login("player1", "whatever8")
            .unwrap()
            .is_some());
    }

    #[test]
    fn the_server_page_shows_the_process_and_flips_its_switches() {
        let (app, cookie) = admin_app_with_storage();
        let view = crate::ops_view::OpsView::detached();
        let app = app.with_ops_view(view.clone());
        let page = app.route(&{
            let mut r = get("/admin/server");
            r.cookie = cookie.clone();
            r
        });
        let body = String::from_utf8_lossy(&page.body).into_owned();
        assert!(
            body.contains("Process id") && body.contains(&std::process::id().to_string()),
            "{body}"
        );
        let csrf = extract_csrf(&page);
        for (field, value) in [
            ("debug", "yes"),
            ("store_settings", "1"),
            ("compare_roster", "true"),
        ] {
            let mut r = form("/admin/server/switch", &[(field, value), ("csrf", &csrf)]);
            r.cookie = cookie.clone();
            assert_eq!(app.route(&r).status, 302);
        }
        assert!(view.debug());
        assert!(view
            .store_settings
            .load(std::sync::atomic::Ordering::Relaxed));
        assert!(view
            .compare_roster
            .load(std::sync::atomic::Ordering::Relaxed));
    }

    #[test]
    fn the_errors_page_lists_client_errors_and_early_ends() {
        let (app, cookie) = admin_app_with_storage();
        let errors = crate::observe::ClientErrorRing::new(5);
        let ends = crate::observe::EarlyEnds::new(5);
        errors.record(
            1_700_000_000,
            "CMD_SEND_ABNORMALEND",
            "SYNC_<FAILED>",
            0,
            0,
            "",
        );
        ends.observe(&[pes_world::Event::MatchEndedEarly {
            room: pes_world::ids::RoomId(1),
            title: "pes2021".into(),
            home: "alice".into(),
            away: "bob".into(),
            kicked_off: false,
        }]);
        let app = app.with_observe(errors, ends);
        let page = app.route(&{
            let mut r = get("/admin/errors");
            r.cookie = cookie.clone();
            r
        });
        let body = String::from_utf8_lossy(&page.body).into_owned();
        assert!(body.contains("SYNC_&lt;FAILED&gt;"), "{body}");
        assert!(body.contains("alice") && body.contains("bob"), "{body}");
        assert!(
            body.contains("<td>PES 2021</td><td>1</td><td>0</td>"),
            "{body}"
        );
    }

    #[test]
    fn the_logins_page_lists_an_address_two_accounts_used() {
        use pes_storage::storage::Storage;
        let (app, cookie) = admin_app_with_storage();
        let a = app
            .identity
            .lock()
            .unwrap()
            .register("alpha", "whatever8")
            .unwrap();
        let b = app
            .identity
            .lock()
            .unwrap()
            .register("bravo", "whatever8")
            .unwrap();
        let now = crate::ops::unix_now();
        let login = |account: UserId, address: &str| pes_world::Event::LoginRecorded {
            account,
            address: address.into(),
            title: "pes6".into(),
            at: now,
        };
        app.storage
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .apply(
                1,
                &[
                    login(a, "198.51.100.9"),
                    login(b, "198.51.100.9"),
                    login(a, "203.0.113.1"),
                ],
            )
            .unwrap();
        let page = app.route(&{
            let mut r = get("/admin/logins");
            r.cookie = cookie;
            r
        });
        let body = String::from_utf8_lossy(&page.body).into_owned();
        let shared = &body[..body.find("Latest logins").unwrap()];
        assert!(
            shared.contains("198.51.100.9") && shared.contains("alpha") && shared.contains("bravo"),
            "{body}"
        );
        assert!(!shared.contains("203.0.113.1"), "one account there");
        assert!(shared.contains("Ban address"));
    }

    #[test]
    fn a_ban_with_days_and_a_warning_are_kept_in_the_accounts_sanctions() {
        let (app, cookie) = admin_app_with_storage();
        let account = app
            .identity
            .lock()
            .unwrap()
            .register("player1", "whatever8")
            .unwrap();
        let path = format!("/admin/accounts/{}", account.get());
        let page = app.route(&{
            let mut r = get(&path);
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let post = |action: &str, fields: &[(&str, &str)]| {
            let mut f = fields.to_vec();
            f.push(("csrf", &csrf));
            let mut r = form(&format!("{path}/{action}"), &f);
            r.cookie = cookie.clone();
            assert_eq!(app.route(&r).status, 302, "{action}");
        };
        post("warn", &[("reason", "late kickoffs"), ("days", "7")]);
        post("ban", &[("reason", "cheating"), ("days", "3")]);
        let sanctions = app.identity.lock().unwrap().sanctions(account).unwrap();
        assert_eq!(sanctions.len(), 2);
        assert_eq!(sanctions[0].kind, pes_storage_sqlite::SanctionKind::Ban);
        assert!(sanctions[0].expires > sanctions[0].created + 3 * 86_400 - 5);
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .account_row(account)
                .unwrap()
                .unwrap()
                .status,
            "banned"
        );
        let page = app.route(&{
            let mut r = get(&path);
            r.cookie = cookie.clone();
            r
        });
        let body = String::from_utf8_lossy(&page.body).into_owned();
        assert!(
            body.contains("Sanctions") && body.contains("late kickoffs"),
            "{body}"
        );
        post("unban", &[]);
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .account_row(account)
                .unwrap()
                .unwrap()
                .status,
            "active"
        );
    }

    #[test]
    fn an_admin_can_see_and_clear_an_accounts_ip_pin() {
        let mut config = Config::default();
        if config.cd_keys.is_empty() {
            config.cd_keys = crate::config::shipped_cd_keys();
        }
        let storage = Arc::new(Mutex::new(
            pes_storage_sqlite::SqliteStorage::in_memory().unwrap(),
        ));
        let access = Arc::new(
            pes_era_fixedbinary::access::AccessPolicy::new(vec![], 0, false, false)
                .with_ip_pinning(true),
        );
        let app = WebApp::new(
            Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
            Some(storage),
            None,
            Arc::new(config),
            SteamVerifyMode::None,
            Arc::new(crate::steam_verify::FakeSteamProfileFetcher::default()),
            Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
            crate::web_content::AnnouncementsAdmin::in_memory(),
        )
        .with_access(access);
        let (cookie, admin_id) = register_and_login(&app, "root", "adminpass1");
        app.identity
            .lock()
            .unwrap()
            .set_admin(admin_id, true)
            .unwrap();
        let (cookie, _) = relogin(&app, cookie, "root", "adminpass1");

        let account = UserId(42);
        let ip: IpAddr = "203.0.113.5".parse().unwrap();
        app.access
            .as_ref()
            .unwrap()
            .check_login_ip(account, Some(ip));
        assert_eq!(
            app.access.as_ref().unwrap().pinned_accounts(),
            vec![(account, ip)]
        );

        let page = app.route(&{
            let mut r = get("/admin/ipbans");
            r.cookie = cookie.clone();
            r
        });
        assert!(String::from_utf8(page.body.clone())
            .unwrap()
            .contains("203.0.113.5"));
        let csrf = extract_csrf(&page);

        let mut unpin = form("/admin/ipbans/unpin", &[("account", "42"), ("csrf", &csrf)]);
        unpin.cookie = cookie;
        assert_eq!(app.route(&unpin).status, 302);
        assert!(app.access.as_ref().unwrap().pinned_accounts().is_empty());
    }

    #[test]
    fn a_runtime_ip_ban_is_added_and_removed_and_takes_effect_immediately() {
        let (app, cookie) = admin_app_with_storage();
        let page = app.route(&{
            let mut r = get("/admin/ipbans");
            r.cookie = cookie.clone();
            r
        });
        assert_eq!(page.status, 200);
        let csrf = extract_csrf(&page);

        let mut add = form(
            "/admin/ipbans/add",
            &[
                ("address", "203.0.113.9"),
                ("reason", "abuse"),
                ("csrf", &csrf),
            ],
        );
        add.cookie = cookie.clone();
        assert_eq!(app.route(&add).status, 302);

        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        assert!(
            app.access.as_ref().unwrap().is_banned(ip),
            "the ban applies to the live AccessPolicy at once"
        );

        let page = app.route(&{
            let mut r = get("/admin/ipbans");
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let mut remove = form(
            "/admin/ipbans/remove",
            &[("address", "203.0.113.9"), ("csrf", &csrf)],
        );
        remove.cookie = cookie;
        assert_eq!(app.route(&remove).status, 302);
        assert!(!app.access.as_ref().unwrap().is_banned(ip));
    }

    #[test]
    fn an_ip_ban_picks_out_the_players_already_online_from_it() {
        let access = pes_era_fixedbinary::access::AccessPolicy::default();
        access.ban_entry("203.0.113.0/24");
        let player = |conn: u64, ip: Option<&str>| pes_world::world::OnlinePlayer {
            profile: pes_world::ProfileId(conn as i32),
            conn: ConnId(conn),
            account: None,
            title: pes_proto::Title::Pes2013,
            name: format!("p{conn}"),
            lobby: None,
            room: None,
            playing: false,
            address: ip.map(|i| i.parse().unwrap()),
        };
        let online = [
            player(1, Some("203.0.113.9")),
            player(2, Some("198.51.100.4")),
            player(3, None),
            player(4, Some("203.0.113.200")),
        ];
        assert_eq!(
            connections_from_banned_addresses(&online, &access),
            vec![ConnId(1), ConnId(4)]
        );
    }

    #[test]
    fn the_user_cap_is_changed_from_the_panel_at_once() {
        let (app, cookie) = admin_app_with_storage();
        let page = app.route(&{
            let mut r = get("/admin/ipbans");
            r.cookie = cookie.clone();
            r
        });
        assert!(String::from_utf8_lossy(&page.body).contains("User cap"));
        let csrf = extract_csrf(&page);
        let mut set = form(
            "/admin/settings/max-users",
            &[("max_users", "40"), ("csrf", &csrf)],
        );
        set.cookie = cookie.clone();
        assert_eq!(app.route(&set).status, 302);
        assert_eq!(app.access.as_ref().unwrap().max_users(), 40);
        let mut bad = form(
            "/admin/settings/max-users",
            &[("max_users", "1001"), ("csrf", &csrf)],
        );
        bad.cookie = cookie;
        assert_eq!(app.route(&bad).status, 400);
        assert_eq!(app.access.as_ref().unwrap().max_users(), 40);
    }

    #[test]
    fn maintenance_mode_is_turned_on_and_off_from_the_panel() {
        let (app, cookie) = admin_app_with_storage();
        let page = app.route(&{
            let mut r = get("/admin/ipbans");
            r.cookie = cookie.clone();
            r
        });
        assert!(String::from_utf8_lossy(&page.body).contains("Maintenance mode"));
        let csrf = extract_csrf(&page);
        let mut on = form(
            "/admin/settings/maintenance",
            &[("on", "1"), ("csrf", &csrf)],
        );
        on.cookie = cookie.clone();
        assert_eq!(app.route(&on).status, 302);
        assert!(app.access.as_ref().unwrap().in_maintenance());
        let mut off = form(
            "/admin/settings/maintenance",
            &[("on", "0"), ("csrf", &csrf)],
        );
        off.cookie = cookie;
        assert_eq!(app.route(&off).status, 302);
        assert!(!app.access.as_ref().unwrap().in_maintenance());
    }

    #[test]
    fn a_prefix_ban_covers_its_block_and_stops_registration_from_it() {
        let (app, cookie) = admin_app_with_storage();
        let page = app.route(&{
            let mut r = get("/admin/ipbans");
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let mut add = form(
            "/admin/ipbans/add",
            &[("address", "192.0.2."), ("csrf", &csrf)],
        );
        add.cookie = cookie.clone();
        assert_eq!(app.route(&add).status, 302);
        let access = app.access.as_ref().unwrap();
        assert!(access.is_banned("192.0.2.200".parse().unwrap()));
        assert!(!access.is_banned("192.0.3.1".parse().unwrap()));
        assert_eq!(access.banned_entries(), vec!["192.0.2.".to_string()]);
        assert!(register_attempt(&app, "mallory", 9).contains("Cannot register: your IP is banned"));

        let mut bad = form(
            "/admin/ipbans/add",
            &[("address", "not an address"), ("csrf", &csrf)],
        );
        bad.cookie = cookie.clone();
        assert_eq!(app.route(&bad).status, 400);

        let mut remove = form(
            "/admin/ipbans/remove",
            &[("address", "192.0.2."), ("csrf", &csrf)],
        );
        remove.cookie = cookie;
        assert_eq!(app.route(&remove).status, 302);
        assert!(!access.is_banned("192.0.2.200".parse().unwrap()));
    }

    #[test]
    fn a_cd_key_is_normalised_to_the_twenty_characters_the_game_holds() {
        assert_eq!(
            normalise_cd_key(" abcd-efgh-1234-ijkl-5678 ").as_deref(),
            Some("ABCDEFGH1234IJKL5678")
        );
        assert_eq!(
            normalise_cd_key("ABCDEFGH1234IJKL5678").as_deref(),
            Some("ABCDEFGH1234IJKL5678")
        );
        assert_eq!(
            normalise_cd_key("ABCDEFGH1234IJKL567"),
            None,
            "19 characters"
        );
        assert_eq!(normalise_cd_key("ABCDEFGH1234IJKL567!"), None);
        assert_eq!(normalise_cd_key("ÄBCDEFGH1234IJKL5678"), None);
        // The same key typed two ways gives the same stored login digest.
        let a = pes_identity::credential::pes6_login_digest(
            &normalise_cd_key("abcd-efgh-1234-ijkl-5678").unwrap(),
            "pw",
        );
        let b = pes_identity::credential::pes6_login_digest(
            &normalise_cd_key("ABCDEFGH1234IJKL5678").unwrap(),
            "pw",
        );
        assert_eq!(a, b);
    }

    /// A storage-backed app with the public stats service on, and the events
    /// of a PES5 match two players played and recorded, applied to its
    /// storage and its public board.
    fn public_stats_app(on: bool) -> WebApp {
        public_stats_app_and_storage(on).0
    }

    fn public_stats_app_and_storage(
        on: bool,
    ) -> (WebApp, Arc<Mutex<pes_storage_sqlite::SqliteStorage>>) {
        use pes_storage::Storage as _;
        use pes_world::command::ReadyState;
        let mut config = Config::default();
        config.web.public_stats = on;
        let storage = Arc::new(Mutex::new(
            pes_storage_sqlite::SqliteStorage::in_memory().unwrap(),
        ));
        let board: crate::web_public::PublicBoard = Arc::new(Mutex::new(Vec::new()));
        let app = WebApp::new(
            Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
            Some(storage.clone()),
            None,
            Arc::new(config),
            SteamVerifyMode::None,
            Arc::new(crate::steam_verify::FakeSteamProfileFetcher::default()),
            Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
            crate::web_content::AnnouncementsAdmin::in_memory(),
        )
        .with_public_board(board.clone());
        let mut world = pes_world::World::new([pes_world::LobbyConfig {
            id: LobbyId(1),
            name: "Open".into(),
            capacity: 100,
            max_rooms: 8,
            type_code: pes_world::world::LOBBY_TYPE_DEFAULT,
            title: Title::Pes5,
        }]);
        world.set_now(1_700_000_000);
        let mut events = Vec::new();
        let mut run =
            |world: &mut pes_world::World, c: Command| events.extend(world.apply(c).events);
        for n in [1u32, 2] {
            let conn = ConnId(u64::from(n));
            run(
                &mut world,
                Command::Connected {
                    conn,
                    title: Title::Pes5,
                },
            );
            run(
                &mut world,
                Command::Authenticated {
                    conn,
                    account: pes_world::model::Account {
                        id: UserId(n),
                        display_name: pes_world::model::Name::new(format!("user{n}")),
                        external_id: None,
                        relay: pes_world::model::RelayPolicy::Direct,
                    },
                    profiles: vec![],
                },
            );
            run(
                &mut world,
                Command::CreateProfile {
                    conn,
                    slot: 0,
                    name: format!("Player{n}"),
                },
            );
            run(&mut world, Command::SelectProfileSlot { conn, slot: 0 });
            run(
                &mut world,
                Command::JoinLobby {
                    conn,
                    lobby: LobbyId(1),
                },
            );
        }
        let (owner, guest) = (ConnId(1), ConnId(2));
        run(
            &mut world,
            Command::CreateRoom {
                conn: owner,
                name: "Final".into(),
                password: None,
                capacity: None,
            },
        );
        run(
            &mut world,
            Command::JoinRoom {
                conn: guest,
                room: RoomId(1),
                password: None,
            },
        );
        run(
            &mut world,
            Command::SelectTeam {
                conn: owner,
                team: 10,
            },
        );
        run(
            &mut world,
            Command::SelectTeam {
                conn: guest,
                team: 20,
            },
        );
        run(
            &mut world,
            Command::SetReady {
                conn: guest,
                state: ReadyState::from_code(1),
            },
        );
        run(
            &mut world,
            Command::SetReady {
                conn: owner,
                state: ReadyState::from_code(1),
            },
        );
        run(
            &mut world,
            Command::ReportGoal {
                conn: owner,
                side: pes_world::model::Side::Home,
            },
        );
        // The board while the match is under way.
        *board.lock().unwrap() = world.public_board();
        run(
            &mut world,
            Command::ReportMatchExit {
                conn: owner,
                abnormal: false,
            },
        );
        run(
            &mut world,
            Command::ReportMatchExit {
                conn: guest,
                abnormal: false,
            },
        );
        storage.lock().unwrap().apply(1, &events).unwrap();
        (app, storage)
    }

    /// A stored match between two profiles of a key-value title, as storage
    /// counts it: names from the record only, no `profiles` row.
    fn store_keyvalue_match(
        storage: &Mutex<pes_storage_sqlite::SqliteStorage>,
        id: u64,
        title: &str,
        home: (i32, &str),
        away: (i32, &str),
        score: (u8, u8),
    ) {
        use pes_storage::Storage as _;
        let side = |(p, n): (i32, &str), g: u8| serde_json::json!({ "profile": p, "name": n, "team": 101, "goals": [g, 0, 0, 0, 0] });
        let winner = match score.0.cmp(&score.1) {
            std::cmp::Ordering::Greater => serde_json::json!("Home"),
            std::cmp::Ordering::Less => serde_json::json!("Away"),
            std::cmp::Ordering::Equal => serde_json::Value::Null,
        };
        let record: pes_world::records::MatchRecord = serde_json::from_value(serde_json::json!({
            "match_id": id, "date": 1_700_000_100, "home": side(home, score.0), "away": side(away, score.1),
            "winner": winner, "reason": "Normal", "abandoned_by": null, "last_period": "SecondHalf",
        }))
        .unwrap();
        let events = vec![
            pes_world::command::Event::ProfileTitled {
                profile: ProfileId(home.0),
                title: title.into(),
            },
            pes_world::command::Event::ProfileTitled {
                profile: ProfileId(away.0),
                title: title.into(),
            },
            pes_world::command::Event::MatchCompleted {
                match_id: pes_world::MatchId(id),
                home: ProfileId(home.0),
                away: ProfileId(away.0),
                score,
                record: Some(Box::new(record)),
            },
        ];
        storage.lock().unwrap().apply(id, &events).unwrap();
    }

    #[test]
    fn every_public_page_ranks_and_lists_each_title_on_its_own() {
        let (app, storage) = public_stats_app_and_storage(true);
        // A PES 2021 pair whose record beats the PES5 winner's on any scale,
        // and one with no name anywhere.
        store_keyvalue_match(
            &storage,
            900,
            "pes2021",
            (5000, "kvwinner"),
            (5001, "kvloser"),
            (3, 0),
        );
        store_keyvalue_match(
            &storage,
            901,
            "pes2021",
            (5000, "kvwinner"),
            (5002, ""),
            (2, 0),
        );
        let pes5_id = json_of(&app.route(&get("/profiles/Player1")))["id"]
            .as_i64()
            .unwrap();

        // Each title is first in its own ranking.
        let winner = json_of(&app.route(&get(&format!("/profiles/{pes5_id}"))));
        assert_eq!(winner["rank"], 1);
        assert_eq!(winner["title"], "pes5");
        let kv = json_of(&app.route(&get("/profiles/5000")));
        assert_eq!(
            kv["name"], "kvwinner",
            "a key-value profile is named from its matches"
        );
        assert_eq!(kv["rank"], 1);
        assert_eq!(kv["title"], "pes2021");
        assert_eq!(kv["points"], 6, "league points on a key-value title");
        assert!(kv["division"].is_null());
        assert_eq!(
            json_of(&app.route(&get("/profiles/5002")))["name"],
            "Profile 5002"
        );

        let standings = String::from_utf8(app.route(&get("/standings")).body).unwrap();
        assert!(
            standings.contains("<h2>PES 5 / WE9</h2>") && standings.contains("<h2>PES 2021</h2>"),
            "{standings}"
        );
        assert!(
            !standings.contains("<a href=\"/player/5002\"></a>"),
            "no empty name: {standings}"
        );
        assert!(
            standings.contains(&format!(
                "<td>1</td><td><a href=\"/player/{pes5_id}\">Player1</a>"
            )),
            "{standings}"
        );
        assert!(
            standings.contains("<a href=\"/player/5000\">kvwinner</a>"),
            "{standings}"
        );
        let only = String::from_utf8(
            app.route(&get_with_query("/standings", "title=pes2021"))
                .body,
        )
        .unwrap();
        assert!(
            only.contains("kvwinner") && !only.contains("Player1"),
            "{only}"
        );
        let player =
            String::from_utf8(app.route(&get(&format!("/player/{pes5_id}"))).body).unwrap();
        assert!(
            player.contains("<th>Rank</th><td>1</td>")
                && player.contains("<th>Title</th><td>PES 5 / WE9</td>"),
            "{player}"
        );

        let list = json_of(&app.route(&get_with_query("/profiles", "title=pes2021")));
        assert_eq!(list["total"], 3);
        let pes5 = json_of(&app.route(&get_with_query("/profiles", "title=we9")));
        assert_eq!(pes5["total"], 2, "WE9 is ranked with PES5");
        let history = json_of(&app.route(&get_with_query("/matches/history", "title=pes5")));
        assert_eq!(history["matches"].as_array().unwrap().len(), 1);
        assert_eq!(history["matches"][0]["title"], "pes5");
        let all = json_of(&app.route(&get("/matches/history")));
        assert_eq!(all["matches"].as_array().unwrap().len(), 3);
        assert_eq!(all["matches"][0]["awayPlayer"], "Profile 5002");
        let matches =
            String::from_utf8(app.route(&get_with_query("/matches", "title=pes2021")).body)
                .unwrap();
        assert!(
            matches.contains("kvwinner") && !matches.contains("Player1"),
            "{matches}"
        );

        let stats = json_of(&app.route(&get_with_query("/stats", "title=pes2021")));
        assert_eq!(stats["playerCount"], 0);
        assert_eq!(json_of(&app.route(&get("/stats")))["titles"]["pes5"], 2);
        assert_eq!(
            json_of(&app.route(&get_with_query("/users/online", "title=pes6")))["count"],
            0
        );
        let live =
            String::from_utf8(app.route(&get_with_query("/live", "title=pes2021")).body).unwrap();
        assert!(!live.contains("Final"), "{live}");
        let seasons = json_of(&app.route(&get_with_query("/seasons", "title=pes6")));
        assert_eq!(seasons["seasons"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn the_events_page_lists_windows_and_orders_the_leaderboard_by_rating() {
        use pes_era_keyvalue::competitions as comp;
        let settings = pes_era_keyvalue::player_settings::PlayerSettings::default();
        let rated = |name: &str, rating: u32, won: i64| comp::EventRating {
            name: name.into(),
            rating,
            won,
            ..Default::default()
        };
        settings.save(
            1,
            &comp::event_rating_key(7),
            rated("Low <b>", 480, 1).to_fields(),
        );
        settings.save(
            2,
            &comp::event_rating_key(7),
            rated("High", 560, 4).to_fields(),
        );
        settings.save(
            3,
            &comp::event_rating_key(7),
            rated("Mid", 510, 2).to_fields(),
        );
        settings.save(
            4,
            &comp::event_rating_key(8),
            rated("Elsewhere", 900, 9).to_fields(),
        );
        let now = 1_791_763_200 + 3 * 86_400; // Thursday 2026-10-15 00:00 UTC
        let view = crate::web_events::EventsView {
            schedule: comp::SharedSchedule::new(comp::Schedule {
                events: vec![
                    comp::Event {
                        id: 7,
                        mode: "EVENT".into(),
                        name: "Weekend <Cup>".into(),
                        start: now - 86_400,
                        end: now + 30 * 86_400,
                        windows: vec![comp::Window {
                            days: comp::DAYS_WEEKEND,
                            start_minute: 18 * 60,
                            minutes: 240,
                        }],
                        invite: vec![1],
                        ..Default::default()
                    },
                    comp::Event {
                        id: 8,
                        mode: "EVENT".into(),
                        name: "Open House".into(),
                        start: now - 86_400,
                        end: now + 86_400,
                        ..Default::default()
                    },
                    comp::Event {
                        id: 9,
                        mode: "COM".into(),
                        name: "Against The Machine".into(),
                        start: now - 86_400,
                        end: now + 86_400,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }),
            settings,
        };
        let page = crate::web_events::body(&view, now);
        assert!(page.contains("Weekend &lt;Cup&gt;"), "{page}");
        assert!(
            page.contains("weekends from 18:00 UTC for 240 min"),
            "{page}"
        );
        assert!(
            page.contains("Matchmaking opens 2026-10-17 18:00"),
            "{page}"
        );
        assert!(page.contains("Invitation only"), "{page}");
        assert!(
            page.contains("Open House") && page.contains("Matchmaking open."),
            "{page}"
        );
        assert!(
            !page.contains("Against The Machine"),
            "a COM event is not a tournament"
        );
        let high = page.find("High").unwrap();
        let mid = page.find("Mid").unwrap();
        let low = page.find("Low &lt;b&gt;").unwrap();
        assert!(high < mid && mid < low, "{page}");
        assert!(
            page.contains("Elsewhere"),
            "the other event has its own board"
        );

        view.settings.tag_title(1, "pes2021");
        view.settings.tag_title(2, "pes2021");
        view.settings.tag_title(3, "pes2020");
        let split = crate::web_events::body(&view, now);
        let b21 = split.find("Leaderboard, PES 2021").expect(&split);
        let b20 = split.find("Leaderboard, PES 2020").expect(&split);
        assert!(b20 < b21, "{split}");
        let mid = split.find("<td>Mid</td>").unwrap();
        let high = split.find("<td>High</td>").unwrap();
        assert!(
            b20 < mid && mid < b21 && b21 < high,
            "PES 2020's player sits on its own board: {split}"
        );

        let app = public_stats_app(true).with_tournaments(view.clone());
        let served = app.route(&get("/events"));
        assert_eq!(served.status, 200);
        assert!(String::from_utf8(served.body)
            .unwrap()
            .contains("Leaderboard"));
        let off = public_stats_app(false).with_tournaments(view);
        assert_ne!(off.route(&get("/events")).status, 200);
        assert_ne!(public_stats_app(true).route(&get("/events")).status, 200);
    }

    fn json_of(response: &HttpResponse) -> serde_json::Value {
        assert_eq!(
            response.content_type,
            "application/json; charset=utf-8",
            "{}",
            String::from_utf8_lossy(&response.body)
        );
        serde_json::from_slice(&response.body).unwrap()
    }

    #[test]
    fn the_public_stats_service_shows_lobbies_rooms_and_live_matches() {
        let app = public_stats_app(true);
        let response = app.route(&get("/stats"));
        assert!(
            response.headers.iter().all(|(n, _)| n != "Set-Cookie"),
            "no session for a public request"
        );
        let v = json_of(&response);
        assert_eq!(v["playerCount"], 2);
        let lobby = &v["lobbies"][0];
        assert_eq!(lobby["name"], "Open");
        assert_eq!(lobby["type"], "open");
        assert_eq!(lobby["roomCount"], 1);
        assert_eq!(lobby["matchesInProgress"], 1);
        assert_eq!(lobby["rooms"][0]["owner"], "Player1");
        let game = &lobby["matches"][0];
        assert_eq!(game["roomName"], "Final");
        assert_eq!(game["score"], "1:0");
        assert_eq!(game["homeTeam"][0], "Player1");
        assert_eq!(game["awayTeam"][0], "Player2");
        assert!(!String::from_utf8_lossy(&response.body).contains("127.0.0.1"));
        let online = json_of(&app.route(&get("/users/online")));
        assert_eq!(online["count"], 2);
    }

    #[test]
    fn the_public_stats_service_lists_profiles_records_and_history() {
        let app = public_stats_app(true);
        let list = json_of(&app.route(&get_with_query("/profiles", "offset=1&limit=1")));
        assert_eq!(list["total"], 2);
        assert_eq!(list["profiles"][0]["name"], "Player2");
        let winner = json_of(&app.route(&get("/profiles/player1")));
        assert_eq!(winner["wins"], 1);
        assert_eq!(winner["games"], 1);
        assert_eq!(winner["rank"], 1);
        assert_eq!(winner["winningPct"], "100.0%");
        assert_eq!(winner["goalsScoredAverage"], "1.00");
        let id = winner["id"].as_i64().unwrap();
        assert_eq!(
            json_of(&app.route(&get(&format!("/profiles/{id}"))))["name"],
            "Player1"
        );
        assert_eq!(app.route(&get("/profiles/nobody")).status, 404);
        let history = json_of(&app.route(&get("/matches/history")));
        assert_eq!(history["matches"][0]["homePlayer"], "Player1");
        assert_eq!(history["matches"][0]["scoreHome"], 1);
        assert_eq!(history["matches"][0]["homeTeamId"], 10);
    }

    #[test]
    fn the_public_pages_show_live_rooms_standings_and_a_player() {
        let app = public_stats_app(true);
        let live = String::from_utf8(app.route(&get("/live")).body).unwrap();
        assert!(live.contains("Final") && live.contains("1-0"), "{live}");
        let standings = String::from_utf8(app.route(&get("/standings")).body).unwrap();
        // Pos, Player, Points, W/D/L, DC, % = W/(W+D+L+DC).
        assert!(
            standings.contains("<td>1</td><td><a href=\"/player/"),
            "{standings}"
        );
        assert!(
            standings.contains("<td>1/0/0</td><td>0</td><td>100.0%</td>"),
            "{standings}"
        );
        assert!(
            standings.contains("<td>0/0/1</td><td>0</td><td>0.0%</td>"),
            "{standings}"
        );
        let matches = String::from_utf8(app.route(&get("/matches")).body).unwrap();
        assert!(
            matches.contains("Player1") && matches.contains("1-0"),
            "{matches}"
        );
        let id = json_of(&app.route(&get("/profiles/Player1")))["id"]
            .as_i64()
            .unwrap();
        let player = String::from_utf8(app.route(&get(&format!("/player/{id}"))).body).unwrap();
        assert!(player.contains("<th>Wins</th><td>1</td>"), "{player}");
    }

    #[test]
    fn the_account_page_shows_the_fuller_record() {
        let app = public_stats_app(true);
        // The first account registered is account 1, whose profile played.
        let (cookie, id) = register_and_login(&app, "alice", "correcthorse");
        assert_eq!(id, UserId(1));
        let body = account_page_body(&app, &cookie);
        assert!(
            body.contains("<th>Drawn</th>")
                && body.contains("<th>Rank</th>")
                && body.contains("<th>Win %</th>"),
            "{body}"
        );
        assert!(
            body.contains("<td>Player1</td><td>1</td><td>1</td><td>0</td><td>0</td>"),
            "{body}"
        );
        assert!(
            body.contains("<td>100%</td><td>1-0</td><td>1.00</td>"),
            "{body}"
        );
    }

    #[test]
    fn the_newest_news_item_is_the_public_pages_banner() {
        let app = public_stats_app(true);
        app.announcements
            .db
            .lock()
            .unwrap()
            .add_news("[urgent] Restart at 20:00", "Back in five minutes", 0)
            .unwrap();
        let live = String::from_utf8(app.route(&get("/live")).body).unwrap();
        assert!(
            live.contains("<div class=\"banner urgent\"><strong>Restart at 20:00</strong>"),
            "{live}"
        );
    }

    fn online_player(profile: i32, name: &str, title: Title) -> pes_world::world::OnlinePlayer {
        pes_world::world::OnlinePlayer {
            profile: ProfileId(profile),
            conn: ConnId(u64::try_from(profile).unwrap()),
            account: None,
            title,
            name: name.into(),
            lobby: None,
            room: None,
            playing: false,
            address: None,
        }
    }

    #[test]
    fn the_live_page_shows_matches_in_play_the_queue_relays_and_the_feed() {
        let mut app = public_stats_app(true);
        app.team_names = crate::live_centre::TeamNames::new(
            [(
                "pes5",
                [(10u16, "Harbour".to_string())].into_iter().collect(),
            )]
            .into_iter()
            .collect(),
        );
        let board = app.public_board.lock().unwrap().clone();
        app.live_feed
            .observe_board(&board, &app.team_names, 1_700_000_050);
        let id = json_of(&app.route(&get("/profiles/Player1")))["id"]
            .as_i64()
            .unwrap();
        app.live_feed.observe_queue(
            &[id],
            &[online_player(id as i32, "Player1", Title::Pes5)],
            1_700_000_060,
        );
        app.live_feed.add_relay_probe(Arc::new(|| {
            vec![("UDP relay, ports 30000-30100".into(), "3 pairs live".into())]
        }));
        let live = String::from_utf8(app.route(&get("/live")).body).unwrap();
        // Both sides, the team name, the score, and the time since kick-off.
        assert!(
            live.contains("<td>Player1 (Harbour)</td><td>1-0</td><td>Player2 (Team 20)</td>"),
            "{live}"
        );
        assert!(live.contains("Searching for a match: 1"), "{live}");
        assert!(
            live.contains("UDP relay, ports 30000-30100") && live.contains("3 pairs live"),
            "{live}"
        );
        assert!(
            live.contains("Kick-off: Player1 (Harbour) vs Player2 (Team 20)"),
            "{live}"
        );
        assert!(live.contains("Player1 is searching for a match"), "{live}");
        // The polling endpoint returns the same lines, then nothing newer.
        let all = json_of(&app.route(&get("/live/events")));
        let kinds: Vec<&str> = all["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["kickoff", "goal", "searching"]);
        let last = all["last"].as_u64().unwrap();
        let none = json_of(&app.route(&get_with_query("/live/events", &format!("since={last}"))));
        assert_eq!(none["events"].as_array().unwrap().len(), 0);
        let other = json_of(&app.route(&get_with_query("/live/events", "title=pes2013")));
        assert_eq!(other["events"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn a_saved_result_and_a_new_goal_reach_the_feed_with_team_names() {
        let app = public_stats_app(true);
        let teams = crate::live_centre::TeamNames::new(
            [(
                "pes2021",
                [(101u16, "Harbour".to_string())].into_iter().collect(),
            )]
            .into_iter()
            .collect(),
        );
        app.live_feed
            .note_players(&[online_player(5000, "kvwinner", Title::Pes2021)]);
        let record: pes_world::records::MatchRecord = serde_json::from_value(serde_json::json!({
            "match_id": 9, "date": 1_700_000_100,
            "home": { "profile": 5000, "name": "kvwinner", "team": 101, "goals": [2, 1, 0, 0, 0] },
            "away": { "profile": 5001, "name": "kvloser", "team": 7, "goals": [0, 0, 0, 0, 0] },
            "winner": "Home", "reason": "Normal", "abandoned_by": null, "last_period": "SecondHalf",
            "extras": [[5002, "Home"]],
        }))
        .unwrap();
        app.live_feed.observe_events(
            &[pes_world::command::Event::MatchCompleted {
                match_id: pes_world::MatchId(9),
                home: ProfileId(5000),
                away: ProfileId(5001),
                score: (3, 0),
                record: Some(Box::new(record)),
            }],
            &teams,
            1_700_000_100,
        );
        let (items, _) = app.live_feed.since(0, Some("pes2021"));
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].text,
            "Result: kvwinner + Profile 5002 (Harbour) 3-0 kvloser (Team 7)"
        );
        assert_eq!(items[0].kind, "result");
    }

    #[test]
    fn an_avatar_is_served_as_a_png_and_drawn_beside_the_player() {
        use pes_storage::Storage as _;
        use pes_world::command::Event;
        let (app, storage) = public_stats_app_and_storage(true);
        let raw = vec![0u8; 64 * 64 * 3];
        let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        storage
            .lock()
            .unwrap()
            .apply(
                9_000,
                &[
                    Event::ProfileTitled {
                        profile: ProfileId(7100),
                        title: "pes2013".into(),
                    },
                    Event::ProfileDataSaved {
                        profile: ProfileId(7100),
                        key: "pes2013.avatar".into(),
                        fields: vec![
                            ("avatar_data_size".into(), raw.len().to_string()),
                            ("avatar_data".into(), hex),
                        ],
                    },
                ],
            )
            .unwrap();
        let png = app.route(&get("/avatar/pes2013/7100.png"));
        assert_eq!(png.status, 200);
        assert_eq!(png.content_type, "image/png");
        assert_eq!(&png.body[..4], b"\x89PNG");
        assert!(png.headers.iter().any(|(n, _)| n == "Cache-Control"));
        for missing in [
            "/avatar/pes2013/7101.png",
            "/avatar/pes2021/7100.png",
            "/avatar/pes5/7100.png",
            "/avatar/pes2013/x.png",
        ] {
            assert_eq!(app.route(&get(missing)).status, 404, "{missing}");
        }
        let page = String::from_utf8(app.route(&get("/player/7100")).body).unwrap();
        assert!(page.contains("/avatar/pes2013/7100.png"), "{page}");
        let off = public_stats_app(false);
        assert_ne!(off.route(&get("/avatar/pes2013/7100.png")).status, 200);
    }

    #[test]
    fn latest_matches_show_team_names_both_pairs_the_kickoff_and_the_platform() {
        let (mut app, storage) = public_stats_app_and_storage(true);
        app.team_names = crate::live_centre::TeamNames::new(
            [(
                "pes2021",
                [(101u16, "Harbour".to_string())].into_iter().collect(),
            )]
            .into_iter()
            .collect(),
        );
        use pes_storage::Storage as _;
        let record: pes_world::records::MatchRecord = serde_json::from_value(serde_json::json!({
            "match_id": 950, "date": 1_700_000_100, "started_at": 1_700_000_000,
            "home": { "profile": 6000, "name": "duoone", "team": 101, "goals": [1, 1, 0, 0, 0] },
            "away": { "profile": 6001, "name": "duotwo", "team": 9, "goals": [0, 0, 0, 0, 0] },
            "winner": "Home", "reason": "Normal", "abandoned_by": null, "last_period": "SecondHalf",
            "extras": [[6002, "Home"], [6003, "Away"]],
        }))
        .unwrap();
        let mut events: Vec<pes_world::command::Event> = (6000..6004)
            .map(|p| pes_world::command::Event::ProfileTitled {
                profile: ProfileId(p),
                title: "pes2021".into(),
            })
            .collect();
        events.push(pes_world::command::Event::MatchCompleted {
            match_id: pes_world::MatchId(950),
            home: ProfileId(6000),
            away: ProfileId(6001),
            score: (2, 0),
            record: Some(Box::new(record)),
        });
        storage.lock().unwrap().apply(950, &events).unwrap();
        let v = json_of(&app.route(&get_with_query("/matches/history", "title=pes2021")));
        let m = &v["matches"][0];
        assert_eq!(m["homeTeam"], "Harbour");
        assert_eq!(m["awayTeam"], "Team 9");
        assert_eq!(m["platform"], "PC");
        assert_eq!(m["homeMembers"].as_array().unwrap().len(), 2);
        assert_eq!(m["awayMembers"].as_array().unwrap().len(), 2);
        assert_eq!(m["kickoff"], crate::web::utc_time(1_700_000_000));
        let page = String::from_utf8(app.route(&get_with_query("/matches", "title=pes2021")).body)
            .unwrap();
        assert!(
            page.contains("(Harbour)") && page.contains("<td>PC</td>"),
            "{page}"
        );
        assert!(page.contains("duoone + Profile 6002 (Harbour)"), "{page}");
    }

    #[test]
    fn the_real_kickoff_of_a_match_is_on_its_stored_record() {
        let app = public_stats_app(true);
        let v = json_of(&app.route(&get("/matches/history")));
        assert_eq!(
            v["matches"][0]["kickoff"],
            crate::web::utc_time(1_700_000_000)
        );
    }

    #[test]
    fn standings_of_a_points_scale_title_are_grouped_by_division() {
        let (app, storage) = public_stats_app_and_storage(true);
        store_keyvalue_match(
            &storage,
            960,
            "pes2021",
            (5000, "kvwinner"),
            (5001, "kvloser"),
            (1, 0),
        );
        let page = String::from_utf8(app.route(&get("/standings")).body).unwrap();
        let section = |h2: &str| -> String {
            let rest = page.split(h2).nth(1).unwrap_or("");
            rest.split("<h2>").next().unwrap_or("").to_string()
        };
        let pes5 = section("<h2>PES 5 / WE9</h2>");
        assert!(pes5.contains("<h3>Division "), "{page}");
        let pes2021 = section("<h2>PES 2021</h2>");
        assert!(!pes2021.contains("<h3>Division"), "{page}");
    }

    #[test]
    fn rules_and_faq_come_from_tagged_news() {
        let app = public_stats_app(true);
        let empty = String::from_utf8(app.route(&get("/rules")).body).unwrap();
        assert!(empty.contains("Nothing here yet"), "{empty}");
        {
            let db = app.announcements.db.lock().unwrap();
            db.add_news("[urgent] Restart at 20:00", "Back soon", 0)
                .unwrap();
            db.add_news(
                "[faq] How do I join?",
                "Use the account page.\nThen the hook.",
                1,
            )
            .unwrap();
        }
        let rules = String::from_utf8(app.route(&get("/rules")).body).unwrap();
        assert!(
            rules.contains("<h2>How do I join?</h2>")
                && rules.contains("Use the account page.<br>Then the hook."),
            "{rules}"
        );
        assert!(!rules.contains("Restart at 20:00</h2>"), "{rules}");
        // The FAQ entry never becomes the banner, whatever its date.
        let live = String::from_utf8(app.route(&get("/live")).body).unwrap();
        assert!(!live.contains("How do I join?"), "{live}");
    }

    #[test]
    fn the_public_stats_service_is_off_by_default() {
        let app = public_stats_app(false);
        let response = app.route(&get("/stats"));
        assert_ne!(response.content_type, "application/json; charset=utf-8");
    }

    #[test]
    fn the_cups_page_lists_a_stored_cup_and_needs_a_world_to_act() {
        use pes_storage::Storage as _;
        let (app, cookie) = admin_app_with_storage();
        let mut cup =
            pes_world::cup::Cup::new(3, "Spring <Cup>", pes_world::cup::CupKind::Competition);
        cup.enter(ProfileId(1), "alpha").unwrap();
        app.storage
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .apply(1, &[Event::CupSaved { cup: Box::new(cup) }])
            .unwrap();
        let page = app.route(&{
            let mut r = get("/admin/cups");
            r.cookie = cookie.clone();
            r
        });
        let body = String::from_utf8_lossy(&page.body).to_string();
        assert!(
            body.contains("Spring &lt;Cup&gt; (competition, Open)"),
            "{body}"
        );
        assert!(
            body.contains("alpha") && body.contains("Activate"),
            "{body}"
        );
        let csrf = extract_csrf(&page);
        let mut create = form(
            "/admin/cups/create",
            &[("name", "Next"), ("kind", "winnerscup"), ("csrf", &csrf)],
        );
        create.cookie = cookie.clone();
        assert_eq!(app.route(&create).status, 503, "no World behind this panel");
        let mut bad = form(
            "/admin/cups/create",
            &[("name", "Next"), ("kind", "league"), ("csrf", &csrf)],
        );
        bad.cookie = cookie;
        assert_eq!(app.route(&bad).status, 400);
    }

    #[test]
    fn a_pes5_profile_is_renamed_within_its_own_name_width() {
        use pes_storage::Storage as _;
        let (app, cookie) = admin_app_with_storage();
        let events = [
            Event::ProfileCreated {
                profile: ProfileId(60),
                user: UserId(1),
                name: "five".into(),
                slot: 0,
            },
            Event::ProfileTitled {
                profile: ProfileId(60),
                title: "we9".into(),
            },
            Event::ProfileCreated {
                profile: ProfileId(61),
                user: UserId(1),
                name: "six".into(),
                slot: 1,
            },
            Event::ProfileTitled {
                profile: ProfileId(61),
                title: "pes6".into(),
            },
        ];
        app.storage
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .apply(1, &events)
            .unwrap();
        let page = app.route(&{
            let mut r = get("/admin/accounts/1");
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let rename = |slot: &str, name: &str| {
            let mut r = form(
                "/admin/accounts/1/rename-profile",
                &[("slot", slot), ("name", name), ("csrf", &csrf)],
            );
            r.cookie = cookie.clone();
            app.route(&r).status
        };
        assert_eq!(
            rename("0", "seventeen-letters"),
            400,
            "a WE9 profile takes PES5's 16 bytes"
        );
        assert_eq!(rename("0", "sixteen-letters!"), 302);
        assert_eq!(
            rename("1", "seventeen-letters"),
            302,
            "PES6's field is 48 bytes"
        );
        let mut mail = form(
            "/admin/mail",
            &[
                ("to", "SIX"),
                ("subject", "s"),
                ("body", "b"),
                ("csrf", &csrf),
            ],
        );
        mail.cookie = cookie.clone();
        assert_eq!(
            app.route(&mail).status,
            302,
            "a stored profile, case ignored"
        );
    }

    #[test]
    fn a_cup_takes_only_stored_players_of_one_fixed_binary_title() {
        use pes_storage::Storage as _;
        let (app, cookie) = admin_app_with_storage();
        let mut events = Vec::new();
        for (id, name, title) in [
            (1, "alpha", "pes6"),
            (2, "bravo", "pes5"),
            (3, "charlie", "pes2013"),
            (4, "delta", "we2007"),
        ] {
            events.push(Event::ProfileCreated {
                profile: ProfileId(id),
                user: UserId(id as u32),
                name: name.into(),
                slot: 0,
            });
            events.push(Event::ProfileTitled {
                profile: ProfileId(id),
                title: title.into(),
            });
        }
        let mut cup = pes_world::cup::Cup::new(3, "Spring", pes_world::cup::CupKind::Competition);
        cup.enter(ProfileId(1), "alpha").unwrap();
        events.push(Event::CupSaved { cup: Box::new(cup) });
        app.storage
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .apply(1, &events)
            .unwrap();
        let page = app.route(&{
            let mut r = get("/admin/cups");
            r.cookie = cookie.clone();
            r
        });
        assert!(String::from_utf8_lossy(&page.body).contains("Delete cup"));
        let csrf = extract_csrf(&page);
        let enter = |player: &str| {
            let mut r = form(
                "/admin/cups/enter",
                &[("cup", "3"), ("player", player), ("csrf", &csrf)],
            );
            r.cookie = cookie.clone();
            let response = app.route(&r);
            (
                response.status,
                String::from_utf8_lossy(&response.body).to_string(),
            )
        };
        let (status, why) = enter("bravo");
        assert_eq!(status, 400);
        assert!(
            why.contains("plays PES 5 / WE9, and this cup's players play PES 6 / WE 2007"),
            "{why}"
        );
        assert_eq!(enter("charlie").0, 400, "a PES 2013 player");
        assert_eq!(enter("999").0, 400, "nobody");
        // WE2007 is ranked with PES6, so it passes, and only the missing World stops it.
        assert_eq!(enter("4").0, 503);
        let mut delete = form("/admin/cups/delete", &[("cup", "3"), ("csrf", &csrf)]);
        delete.cookie = cookie;
        assert_eq!(app.route(&delete).status, 503, "no World behind this panel");
    }

    #[test]
    fn a_shutdown_is_scheduled_and_cancelled_from_the_rooms_page() {
        let (app, cookie) = admin_app_with_storage();
        let schedule = crate::ops::ShutdownSchedule::default();
        let app = app.with_shutdown_schedule(schedule.clone());
        let page = app.route(&{
            let mut r = get("/admin/rooms");
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let post = |path: &str, fields: &[(&str, &str)]| {
            let mut r = form(path, fields);
            r.cookie = cookie.clone();
            app.route(&r)
        };
        assert_eq!(
            post("/admin/shutdown", &[("at", "nonsense"), ("csrf", &csrf)]).status,
            400
        );
        assert_eq!(
            post("/admin/shutdown", &[("at", "23:30"), ("csrf", &csrf)]).status,
            302
        );
        let at = schedule.get().expect("scheduled");
        assert_eq!(crate::ops::hh_mm(at), "23:30");
        assert!(at > crate::ops::unix_now());
        assert_eq!(
            post("/admin/shutdown/cancel", &[("csrf", &csrf)]).status,
            302
        );
        assert_eq!(schedule.get(), None);
        assert_eq!(
            post("/admin/broadcast", &[("text", "hello"), ("csrf", &csrf)]).status,
            503,
            "no World behind this panel"
        );
        assert_eq!(
            post("/admin/broadcast", &[("text", " "), ("csrf", &csrf)]).status,
            400
        );
        let nobody = post(
            "/admin/mail",
            &[
                ("to", "nobody"),
                ("subject", "s"),
                ("body", "b"),
                ("csrf", &csrf),
            ],
        );
        assert_eq!(nobody.status, 400);
        assert_eq!(
            String::from_utf8_lossy(&nobody.body),
            "No player is called nobody\n"
        );
    }

    #[test]
    fn an_ip_ban_without_the_right_csrf_token_is_refused() {
        let (app, cookie) = admin_app_with_storage();
        let mut add = form(
            "/admin/ipbans/add",
            &[("address", "203.0.113.9"), ("csrf", "wrong")],
        );
        add.cookie = cookie;
        assert_eq!(app.route(&add).status, 403);
        assert!(!app
            .access
            .as_ref()
            .unwrap()
            .is_banned("203.0.113.9".parse().unwrap()));
    }

    #[test]
    fn admin_pages_are_refused_to_a_non_admin_session() {
        let (app, _) = admin_app_with_storage();
        let (cookie, _) = register_and_login(&app, "player", "playerpass1");
        for path in [
            "/admin/rooms",
            "/admin/matches",
            "/admin/competition-reports",
            "/admin/chat",
            "/admin/ipbans",
            "/admin/audit",
        ] {
            let mut r = get(path);
            r.cookie = cookie.clone();
            assert_eq!(app.route(&r).status, 403, "{path}");
        }
    }

    fn seed_matches(app: &WebApp) {
        let storage = app.storage.as_ref().unwrap();
        store_keyvalue_match(storage, 1, "pes2013", (11, "Alpha"), (12, "Bravo"), (2, 1));
        store_keyvalue_match(
            storage,
            2,
            "pes2017",
            (21, "Charlie"),
            (22, "Delta"),
            (0, 0),
        );
        store_keyvalue_match(storage, 3, "pes2013", (11, "Alpha"), (12, "Bravo"), (3, 3));
    }

    #[test]
    fn the_matches_page_names_each_game_and_filters_by_it() {
        let (app, cookie) = admin_app_with_storage();
        seed_matches(&app);
        let mut r = get("/admin/matches");
        r.cookie = cookie.clone();
        let all = String::from_utf8(app.route(&r).body).unwrap();
        assert!(
            all.contains("<th>Game</th>") && all.contains("PES 2013") && all.contains("PES 2017")
        );
        assert!(all.contains("2023-11-14 22:15:00 UTC") || all.contains("UTC"));
        assert!(all.contains("<option value=\"pes2017\">PES 2017</option>"));
        assert!(all.contains("/admin/matches/edit?match=2"));
        r.query = "game=pes2017".into();
        let only = String::from_utf8(app.route(&r).body).unwrap();
        assert!(only.contains("Charlie") && !only.contains("Alpha"));
        assert!(only.contains("selected"));
    }

    #[test]
    fn the_match_edit_form_is_labelled_and_posts_to_the_edit_endpoint() {
        let (app, cookie) = admin_app_with_storage();
        seed_matches(&app);
        let mut r = get("/admin/matches/edit");
        r.cookie = cookie.clone();
        r.query = "match=1".into();
        let resp = app.route(&r);
        assert_eq!(resp.status, 200);
        let html = String::from_utf8(resp.body).unwrap();
        assert!(html.contains("Home goals (final score)") && html.contains("regular time"));
        assert!(html.contains("name=\"csrf\"") || html.contains("csrf"));
        r.query = "match=999".into();
        assert_eq!(app.route(&r).status, 404);
        let mut r = get("/admin/matches/edit");
        r.query = "match=1".into();
        assert_ne!(app.route(&r).status, 200);
    }

    #[test]
    fn banning_an_account_is_recorded_in_the_audit_log() {
        let (app, cookie) = admin_app_with_storage();
        let (_, victim_id) = register_and_login(&app, "victim", "victimpass1");

        let page = app.route(&{
            let mut r = get(&format!("/admin/accounts/{}", victim_id.get()));
            r.cookie = cookie.clone();
            r
        });
        let csrf = extract_csrf(&page);
        let mut ban = form(
            &format!("/admin/accounts/{}/ban", victim_id.get()),
            &[("reason", "cheating"), ("csrf", &csrf)],
        );
        ban.cookie = cookie.clone();
        assert_eq!(app.route(&ban).status, 302);

        let mut audit = get("/admin/audit");
        audit.cookie = cookie;
        let body = String::from_utf8(app.route(&audit).body).unwrap();
        assert!(
            body.contains("ban") && body.contains(&victim_id.get().to_string()),
            "{body}"
        );
    }

    #[test]
    fn log_times_are_shown_as_utc_dates() {
        assert_eq!(utc_time(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc_time(1_790_707_629), "2026-09-29 18:47:09 UTC");
        assert_eq!(utc_time(951_782_400), "2000-02-29 00:00:00 UTC");
    }

    #[test]
    fn the_chat_log_page_is_reachable_and_searchable_with_no_lines_yet() {
        let (app, cookie) = admin_app_with_storage();
        let mut r = get("/admin/chat");
        r.query = "q=hello".into();
        r.cookie = cookie;
        let response = app.route(&r);
        assert_eq!(response.status, 200);
    }

    /// The in-game browser presents no cookie jar. A `Set-Cookie` on this
    /// response would be unread on every request, and a page that always
    /// needs one has nowhere to keep it, so the route answers without the
    /// session machinery that would add one.
    #[test]
    fn a_ranking_page_sets_no_session_cookie() {
        let (app, _) = admin_app_with_storage();
        let response = app.route(&get("/ranking/we10getrank.html"));
        assert_eq!(response.status, 200);
        assert!(
            !response
                .headers
                .iter()
                .any(|(name, _)| name == "Set-Cookie"),
            "a ranking page should carry no session cookie: {:?}",
            response.headers
        );
    }

    /// PES5 asks under `/pes5ec/` (READ, `pes5.exe`), and the path a
    /// request line's absolute URL leaves is that one.
    #[test]
    fn pes5s_ranking_page_is_served_under_its_own_prefix() {
        let (app, _) = admin_app_with_storage();
        let mut r = get("/pes5ec/ranking/we9getrank.html");
        r.method = "POST".into();
        r.body = "type=0&division=5&from=0&records=100&pid=1\r\n".into();
        let response = app.route(&r);
        assert_eq!(response.status, 200);
    }

    /// PES5's player page, one record of 27 fields (READ, `0x840110`).
    #[test]
    fn pes5s_player_page_is_served() {
        let (app, _) = admin_app_with_storage();
        let mut r = get("/pes5ec/pinfo/send_player_info.html");
        r.method = "POST".into();
        r.body = "player_id=1\r\n".into();
        let response = app.route(&r);
        assert_eq!(response.status, 200);
        assert_eq!(
            String::from_utf8_lossy(&response.body).split(',').count(),
            27
        );
    }

    /// An unknown page under the prefix is a plain 404, not a redirect to log
    /// in: the game's browser has no session to redirect with.
    #[test]
    fn an_unknown_ranking_page_is_a_plain_404() {
        let (app, _) = admin_app_with_storage();
        let response = app.route(&get("/ranking/nothing.html"));
        assert_eq!(response.status, 404);
    }

    fn email_config() -> Config {
        let mut config = Config::default();
        config.email.enabled = true;
        config.email.token_secret = "test token secret, long enough to be a real hmac key".into();
        // Loopback with nothing listening: connection is refused
        // immediately rather than timing out, so a test exercising the
        // token and routing logic never waits on the network. Every test
        // below expects the mail step to fail quietly - see
        // `an_email_send_failure_does_not_fail_the_request_that_asked_for_it`.
        config.email.smtp_host = "127.0.0.1".into();
        config.email.smtp_port = 1;
        config
    }

    /// Registering with an email address stores it unverified, and following
    /// a token minted with the same secret marks it verified - the same
    /// round trip a real mail click makes, without sending real mail.
    #[test]
    fn a_verification_token_for_the_registered_email_marks_it_verified() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let page = app.route(&get("/register"));
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut request = form(
            "/register",
            &[
                ("username", "dave"),
                ("password", "correcthorse"),
                ("email", "dave@example.com"),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        app.route(&request);
        let account = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("dave")
            .unwrap()
            .unwrap()
            .id;
        assert_eq!(
            app.identity.lock().unwrap().email_of(account).unwrap(),
            Some(("dave@example.com".into(), false))
        );

        let token = crate::tokens::issue(
            app.config.email.token_secret.as_bytes(),
            "verify-email",
            account,
            std::time::Duration::from_secs(3600),
        );
        let verified = app.route(&get_with_query("/verify-email", &format!("token={token}")));
        assert_eq!(verified.status, 200);
        assert_eq!(
            app.identity.lock().unwrap().email_of(account).unwrap(),
            Some(("dave@example.com".into(), true))
        );
    }

    #[test]
    fn announcements_by_email_are_off_until_a_verified_player_turns_them_on() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (cookie, account) = register_and_login(&app, "frank", "correcthorse");
        {
            let mut identity = app.identity.lock().unwrap();
            identity.set_email(account, "frank@example.com").unwrap();
            identity.mark_email_verified(account).unwrap();
            assert!(identity.announcement_recipients().unwrap().is_empty());
        }
        let page = account_page_response(&app, &cookie);
        assert!(String::from_utf8_lossy(&page.body).contains("Server announcements by email: Off"));
        let mut on = form(
            "/account/email/announcements",
            &[("on", "1"), ("csrf", &extract_csrf(&page))],
        );
        on.cookie = cookie.clone();
        app.route(&on);
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .announcement_recipients()
                .unwrap(),
            vec![(account, "frank@example.com".to_string())]
        );
        // A bounce unverifies the address, which takes it off the list.
        app.identity
            .lock()
            .unwrap()
            .mark_email_bounced(account)
            .unwrap();
        assert!(app
            .identity
            .lock()
            .unwrap()
            .announcement_recipients()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_tampered_or_expired_verification_token_is_refused() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (_, account) = register_and_login(&app, "erin", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .set_email(account, "erin@example.com")
            .unwrap();

        let expired = crate::tokens::issue(
            app.config.email.token_secret.as_bytes(),
            "verify-email",
            account,
            std::time::Duration::from_secs(0),
        );
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let reply = app.route(&get_with_query(
            "/verify-email",
            &format!("token={expired}"),
        ));
        assert_eq!(reply.status, 400);
        assert_eq!(
            app.identity.lock().unwrap().email_of(account).unwrap(),
            Some(("erin@example.com".into(), false))
        );
    }

    /// The reset-password link works end to end when a real token is
    /// presented, and ends every other session for the account - a reset is
    /// requested because the old credential is no longer trusted.
    #[test]
    fn a_valid_reset_token_sets_a_new_password_and_signs_out_other_sessions() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (old_cookie, account) = register_and_login(&app, "frank", "oldpassword");

        let token = crate::tokens::issue(
            app.config.email.token_secret.as_bytes(),
            "reset-password",
            account,
            std::time::Duration::from_secs(3600),
        );
        let page = app.route(&get_with_query(
            "/reset-password",
            &format!("token={token}"),
        ));
        let page_cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut request = form(
            "/reset-password",
            &[
                ("token", &token),
                ("password", "newpassword"),
                ("csrf", &csrf),
            ],
        );
        request.cookie = page_cookie;
        let reply = app.route(&request);
        assert_eq!(reply.status, 200);

        assert!(app
            .identity
            .lock()
            .unwrap()
            .verify_login("frank", "newpassword")
            .unwrap()
            .is_some());
        assert!(app
            .identity
            .lock()
            .unwrap()
            .verify_login("frank", "oldpassword")
            .unwrap()
            .is_none());

        let mut stale = get("/account");
        stale.cookie = old_cookie;
        assert_eq!(
            location(&app.route(&stale)),
            "/login",
            "the reset ended the old session"
        );
    }

    #[test]
    fn a_reset_token_cannot_be_replayed_as_a_verification_token() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (_, account) = register_and_login(&app, "gina", "correcthorse");
        let token = crate::tokens::issue(
            app.config.email.token_secret.as_bytes(),
            "reset-password",
            account,
            std::time::Duration::from_secs(3600),
        );
        let reply = app.route(&get_with_query("/verify-email", &format!("token={token}")));
        assert_eq!(reply.status, 400);
    }

    /// A forgot-password request answers identically whether or not the
    /// address is on file, which is the entire point of the flow: the
    /// response must not be usable to enumerate registered emails.
    #[test]
    fn forgot_password_answers_the_same_whether_or_not_the_address_exists() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (_, account) = register_and_login(&app, "holly", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .set_email(account, "holly@example.com")
            .unwrap();

        let page = app.route(&get("/forgot-password"));
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut known_request = form(
            "/forgot-password",
            &[("email", "holly@example.com"), ("csrf", &csrf)],
        );
        known_request.cookie = cookie;
        let known = app.route(&known_request);
        assert_eq!(
            known.status, 200,
            "the CSRF token from the same session must be accepted"
        );

        let page = app.route(&get("/forgot-password"));
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut unknown_request = form(
            "/forgot-password",
            &[("email", "nobody@example.com"), ("csrf", &csrf)],
        );
        unknown_request.cookie = cookie;
        let unknown = app.route(&unknown_request);

        // Each response carries its own session's CSRF value, which differs
        // even though the visible page is identical - strip it before
        // comparing the rest of the page.
        let strip_csrf = |body: Vec<u8>| {
            let text = String::from_utf8(body).unwrap();
            let re_start = text.find("name=\"csrf\" value=\"").unwrap();
            let after = &text[re_start + "name=\"csrf\" value=\"".len()..];
            let end = after.find('"').unwrap();
            format!("{}{}", &text[..re_start], &after[end..])
        };
        assert_eq!(known.status, unknown.status);
        assert_eq!(strip_csrf(known.body), strip_csrf(unknown.body));
    }

    /// An unreachable SMTP host must not turn into a failed request: the
    /// registration (or email change, or reset request) that triggered the
    /// send already succeeded on its own terms.
    #[test]
    fn an_email_send_failure_does_not_fail_the_request_that_asked_for_it() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let page = app.route(&get("/register"));
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);
        let mut request = form(
            "/register",
            &[
                ("username", "ivan"),
                ("password", "correcthorse"),
                ("email", "ivan@example.com"),
                ("csrf", &csrf),
            ],
        );
        request.cookie = cookie;
        let reply = app.route(&request);
        assert_eq!(
            reply.status, 302,
            "registration succeeds even though the mail send cannot"
        );
        assert_eq!(location(&reply), "/account");
    }

    fn pes4_app() -> WebApp {
        let mut config = Config::default();
        config.pes4.enabled = true;
        config.pes4.port = 15739;
        config.advertise_ip = "203.0.113.7".into();
        app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        )
    }

    fn signed_get(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
        let mut request = get(path);
        request.cookie = cookie.to_string();
        app.route(&request)
    }

    fn signed_post(
        app: &WebApp,
        cookie: &str,
        path: &str,
        fields: &[(&str, &str)],
    ) -> HttpResponse {
        let csrf = extract_csrf(&signed_get(app, cookie, "/pes4"));
        let mut all = fields.to_vec();
        all.push(("csrf", &csrf));
        let mut request = form(path, &all);
        request.cookie = cookie.to_string();
        app.route(&request)
    }

    fn body(response: &HttpResponse) -> String {
        String::from_utf8(response.body.clone()).unwrap()
    }

    /// The ticket in the seat address on a PES4 page.
    fn launch_ticket(page: &str) -> String {
        let start = page.find("/pes4/seat/").expect("a seat address") + "/pes4/seat/".len();
        page[start..].split('"').next().unwrap().to_string()
    }

    fn seat_lines(response: &HttpResponse) -> HashMap<String, String> {
        body(response)
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn the_play_page_offers_the_pes4_files_download() {
        let app = pes4_app();
        let (cookie, _) = register_and_login(&app, "alice", "correct horse");
        let page = body(&signed_get(&app, &cookie, "/play"));
        assert!(
            page.contains("href=\"/account/download/pes4\"")
                && page.contains("Download PES4 files"),
            "{page}"
        );
        assert!(!page.contains("account page"), "{page}");
        if let Ok(dir) = std::env::var("PANEL_RENDER_DIR") {
            std::fs::write(format!("{dir}/play.html"), &page).unwrap();
        }
    }

    #[test]
    fn the_pes4_page_exists_only_when_the_pairing_service_does() {
        let app = app();
        let (cookie, _) = register_and_login(&app, "alice", "correct horse");
        assert_eq!(signed_get(&app, &cookie, "/pes4").status, 404);
        assert_eq!(app.route(&get("/pes4/seat/anything")).status, 404);
        assert!(!body(&signed_get(&app, &cookie, "/account")).contains("/pes4"));

        let app = pes4_app();
        assert_eq!(
            location(&app.route(&get("/pes4"))),
            "/login",
            "signed in only"
        );
        let (cookie, _) = register_and_login(&app, "alice", "correct horse");
        assert!(
            body(&signed_get(&app, &cookie, "/play")).contains("<summary>PES 4 matches</summary>")
        );
        let page = body(&signed_get(&app, &cookie, "/pes4"));
        assert!(
            page.contains("Nobody is waiting") && page.contains("action=\"/pes4/host\""),
            "{page}"
        );
        assert!(
            page.contains("The pairing service is <code>203.0.113.7:15739</code>"),
            "{page}"
        );
        assert!(
            page.contains("<details><summary>Advanced</summary>"),
            "the seat address is folded away: {page}"
        );
        for gone in [
            "launch line",
            "Launch line",
            "play.sh",
            ".sh",
            "checkout",
            concat!("Wi", "ne"),
        ] {
            assert!(
                !page.contains(gone),
                "`{gone}` is for developers, not the page: {page}"
            );
        }
        assert!(
            page.contains("Download them again if you reset your seat"),
            "{page}"
        );
    }

    #[test]
    fn pes4_actions_need_the_csrf_token() {
        let app = pes4_app();
        let (cookie, _) = register_and_login(&app, "alice", "correct horse");
        let mut request = form("/pes4/host", &[("csrf", "wrong")]);
        request.cookie = cookie.clone();
        assert_eq!(app.route(&request).status, 403);
        assert!(body(&signed_get(&app, &cookie, "/pes4")).contains("Nobody is waiting"));
    }

    /// The downloaded zip carries the seat address the page shows, even when
    /// the player downloads before ever opening the page.
    #[test]
    fn the_downloaded_pes4_toml_names_the_seat_the_page_shows() {
        let app = pes4_app();
        let (alice, _) = register_and_login(&app, "alice", "correct horse");
        let zip = signed_get(&app, &alice, "/account/download/pes4");
        assert_eq!(zip.status, 200);
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip.body.clone())).unwrap();
        let mut toml = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("pes-dnshook.toml").unwrap(), &mut toml)
            .unwrap();
        let ticket = launch_ticket(&body(&signed_get(&app, &alice, "/pes4")));
        assert!(toml.contains(&format!("/pes4/seat/{ticket}\"")), "{toml}");
        assert!(toml.contains("direct_ip = \"203.0.113.7\""), "{toml}");
        let mut readme = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("README.txt").unwrap(), &mut readme)
            .unwrap();
        assert!(
            readme.contains("203.0.113.7") && !readme.contains(".sh"),
            "{readme}"
        );
    }

    /// The seat address a player downloaded once keeps working after a restart.
    #[test]
    fn a_pes4_seat_address_survives_a_restart() {
        let mut app = pes4_app();
        let (alice, _) = register_and_login(&app, "alice", "correct horse");
        let ticket = launch_ticket(&body(&signed_get(&app, &alice, "/pes4")));
        // A restart empties the lobby; the account table keeps the ticket.
        app.pes4_lobby = crate::web_pes4::Pes4Lobby::default();
        signed_post(&app, &alice, "/pes4/host", &[]);
        assert_eq!(
            app.route(&get(&format!("/pes4/seat/{ticket}"))).status,
            200,
            "the old seat address answers"
        );
        assert_eq!(
            launch_ticket(&body(&signed_get(&app, &alice, "/pes4"))),
            ticket,
            "and the page shows the same one"
        );
    }

    /// Two players meet on the page, the launcher reads each one's role and
    /// code by ticket, and those two requests pair at the pairing service.
    #[tokio::test]
    async fn two_players_meet_on_the_pes4_page_and_their_seats_pair_at_the_service() {
        let app = pes4_app();
        let (alice, _) = register_and_login(&app, "alice", "correct horse");
        let (bob, _) = register_and_login(&app, "bob", "battery staple");
        let alice_ticket = launch_ticket(&body(&signed_get(&app, &alice, "/pes4")));
        let bob_ticket = launch_ticket(&body(&signed_get(&app, &bob, "/pes4")));
        assert_ne!(alice_ticket, bob_ticket);
        assert_eq!(
            app.route(&get(&format!("/pes4/seat/{alice_ticket}")))
                .status,
            404,
            "no seat yet"
        );
        assert_eq!(
            app.route(&get("/pes4/seat/0123")).status,
            404,
            "unknown ticket"
        );

        assert_eq!(
            location(&signed_post(&app, &alice, "/pes4/host", &[])),
            "/pes4"
        );
        let alice_page = body(&signed_get(&app, &alice, "/pes4"));
        assert!(
            alice_page.contains("Match hosted")
                && alice_page.contains("Waiting for someone to join"),
            "{alice_page}"
        );
        assert!(
            alice_page.contains("location.href='/pes4'"),
            "a waiting host's page loads itself again"
        );
        assert!(
            alice_page.contains("data-label=\"Host\">alice</td>")
                && !alice_page.contains("action=\"/pes4/join\""),
            "a host sees its own match waiting, with no Join: {alice_page}"
        );
        let host = app.route(&get(&format!("/pes4/seat/{alice_ticket}")));
        assert_eq!(host.status, 200);
        assert!(
            host.headers.iter().all(|(n, _)| n != "Set-Cookie"),
            "the launcher gets no session"
        );
        let host = seat_lines(&host);
        assert_eq!(
            (host["role"].as_str(), host["opponent"].as_str()),
            ("host", "")
        );
        assert_eq!(host["server"], "203.0.113.7:15739");

        let bob_page = body(&signed_get(&app, &bob, "/pes4"));
        assert!(
            bob_page.contains("data-label=\"Host\">alice</td>"),
            "{bob_page}"
        );
        let id = bob_page
            .split("name=\"match\" value=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string();
        assert_eq!(
            location(&signed_post(&app, &bob, "/pes4/join", &[("match", &id)])),
            "/pes4"
        );
        let bob_seat = body(&signed_get(&app, &bob, "/pes4"));
        assert!(
            bob_seat.contains("joining alice") && bob_seat.contains("Direct IP"),
            "{bob_seat}"
        );
        assert!(
            bob_seat.contains("<code>203.0.113.7</code>"),
            "the address the joiner types if it is not filled in: {bob_seat}"
        );
        let join = seat_lines(&app.route(&get(&format!("/pes4/seat/{bob_ticket}"))));
        assert_eq!(
            (join["role"].as_str(), join["opponent"].as_str()),
            ("join", "alice")
        );
        assert_eq!(join["code"], host["code"]);
        assert_eq!(
            seat_lines(&app.route(&get(&format!("/pes4/seat/{alice_ticket}"))))["opponent"],
            "bob"
        );
        let joined = body(&signed_get(&app, &alice, "/pes4"));
        assert!(
            joined.contains("bob joined") && !joined.contains("location.href"),
            "no reload once joined"
        );
        assert!(joined.contains("1 match in play."), "{joined}");
        assert!(
            joined.contains("id=\"pes4-seat\" value=\"http://") && joined.contains("readonly"),
            "the seat address is a copy field, which does not overflow its card: {joined}"
        );
        assert!(
            joined.contains("Start PES4 as usual") && !joined.contains("launch line"),
            "{joined}"
        );

        // What each hook sends with that role and code (tools/dnshook/src/pes4.rs).
        use pes_relay::rendezvous::{Rendezvous, Reply, Settings};
        let lo = IpAddr::from([127, 0, 0, 1]);
        let mut service = Rendezvous::new(
            pes_relay::Relay::new(lo, lo, 44100..=44109),
            Settings::default(),
        );
        let ask = |ticket: &HashMap<String, String>| {
            format!("PAIR1 {} {}", ticket["role"], ticket["code"]).into_bytes()
        };
        let alice_at = std::net::SocketAddr::from(([127, 0, 0, 1], 5000));
        let bob_at = std::net::SocketAddr::from(([127, 0, 0, 2], 6000));
        assert_eq!(service.handle(alice_at, &ask(&host)).await, Reply::Wait);
        let Reply::Relay(joiner_end) = service.handle(bob_at, &ask(&join)).await else {
            panic!("the joiner pairs")
        };
        let Reply::Relay(host_end) = service.handle(alice_at, &ask(&host)).await else {
            panic!("the host pairs")
        };
        assert_ne!(joiner_end, host_end);

        // A third player cannot take a seat in a full match.
        let (carol, _) = register_and_login(&app, "carol", "horse battery");
        signed_post(&app, &carol, "/pes4/join", &[("match", &id)]);
        assert!(body(&signed_get(&app, &carol, "/pes4")).contains("already has two players"));

        // The host leaving ends the match for both.
        signed_post(&app, &alice, "/pes4/leave", &[]);
        assert_eq!(
            app.route(&get(&format!("/pes4/seat/{bob_ticket}"))).status,
            404
        );
    }

    /// Leading zero bits of `sha256(challenge:nonce)`.
    fn pow_bits(challenge: &str, nonce: u64) -> u32 {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(format!("{challenge}:{nonce}").as_bytes());
        let mut bits = 0;
        for byte in digest {
            if byte == 0 {
                bits += 8;
                continue;
            }
            bits += byte.leading_zeros();
            break;
        }
        bits
    }

    /// A nonce that solves the challenge on a registration page, and one that
    /// does not.
    fn pow_nonces(page: &HttpResponse, difficulty: u32) -> (String, String, String) {
        let html = body(page);
        let marker = "name=\"pow_challenge\" value=\"";
        let start = html.find(marker).expect("a pow challenge") + marker.len();
        let challenge = html[start..].split('"').next().unwrap().to_string();
        let good = (0u64..)
            .find(|n| pow_bits(&challenge, *n) >= difficulty)
            .unwrap();
        let bad = (0u64..)
            .find(|n| pow_bits(&challenge, *n) < difficulty)
            .unwrap();
        (challenge, good.to_string(), bad.to_string())
    }

    #[test]
    fn registration_with_a_captcha_needs_the_solution_and_the_account_works_in_game_at_once() {
        let mut config = Config::default();
        config.captcha.provider = "pow".into();
        config.captcha.pow_difficulty = 4;
        let app = app_with(
            config,
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let page = app.route(&get("/register"));
        let (challenge, nonce, wrong) = pow_nonces(&page, 4);
        let cookie = cookie_from(&page);
        let csrf = extract_csrf(&page);

        let mut unsolved = form(
            "/register",
            &[
                ("username", "gina"),
                ("password", "correcthorse"),
                ("pow_challenge", &challenge),
                ("pow_nonce", &wrong),
                ("csrf", &csrf),
            ],
        );
        unsolved.cookie = cookie.clone();
        let refused = app.route(&unsolved);
        assert_eq!(refused.status, 200, "the form again");
        assert!(body(&refused).contains("Please complete the verification"));
        assert!(app
            .identity
            .lock()
            .unwrap()
            .account_by_username("gina")
            .unwrap()
            .is_none());

        let mut solved = form(
            "/register",
            &[
                ("username", "gina"),
                ("password", "correcthorse"),
                ("pow_challenge", &challenge),
                ("pow_nonce", &nonce),
                ("csrf", &csrf),
            ],
        );
        solved.cookie = cookie;
        assert_eq!(app.route(&solved).status, 302);

        // No visit to the account page has happened: the game password the
        // PES 2013 and PES5/PES6 logins check already exists.
        let mut identity = app.identity.lock().unwrap();
        let account = identity.account_by_username("gina").unwrap().unwrap().id;
        let game_password = identity.game_password(account).unwrap();
        assert!(game_password.is_some(), "generated at registration");
        assert!(identity
            .link_cd_key(account, "pes6", "PERK9NNFEKN47USWPMLN", true)
            .unwrap());
    }

    #[test]
    fn a_player_logs_in_by_username_or_by_email_address() {
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        );
        let (_, account) = register_and_login(&app, "hana", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .set_email(account, "Hana@Example.com")
            .unwrap();
        for who in ["hana", "HANA", "hana@example.com"] {
            let page = app.route(&get("/login"));
            let mut request = form(
                "/login",
                &[
                    ("username", who),
                    ("password", "correcthorse"),
                    ("csrf", &extract_csrf(&page)),
                ],
            );
            request.cookie = cookie_from(&page);
            let reply = app.route(&request);
            assert_eq!(location(&reply), "/account", "{who}");
        }
        let page = app.route(&get("/login"));
        let mut wrong = form(
            "/login",
            &[
                ("username", "hana@example.com"),
                ("password", "wrong password"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        wrong.cookie = cookie_from(&page);
        assert!(body(&app.route(&wrong)).contains("Wrong username or password"));
        let page = app.route(&get("/login"));
        let mut unknown = form(
            "/login",
            &[
                ("username", "nobody@example.com"),
                ("password", "correcthorse"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        unknown.cookie = cookie_from(&page);
        assert!(body(&app.route(&unknown)).contains("Wrong username or password"));
    }

    fn set_registration(app: &mut WebApp, mode: &str) {
        let mut config = (*app.config).clone();
        config.web.registration = mode.into();
        app.config = Arc::new(config);
    }

    /// Post a form the way a browser does: the CSRF token comes from `page`,
    /// fetched with the same cookie.
    fn post_from_page(
        app: &WebApp,
        cookie: &str,
        page: &str,
        path: &str,
        fields: &[(&str, &str)],
    ) -> HttpResponse {
        let csrf = extract_csrf(&signed_get(app, cookie, page));
        let mut all = fields.to_vec();
        all.push(("csrf", &csrf));
        let mut request = form(path, &all);
        request.cookie = cookie.to_string();
        app.route(&request)
    }

    fn register_with_invite(app: &WebApp, username: &str, invite: &str) -> String {
        let page = app.route(&get("/register"));
        let mut request = form(
            "/register",
            &[
                ("username", username),
                ("password", "correcthorse"),
                ("invite", invite),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        request.cookie = cookie_from(&page);
        let response = app.route(&request);
        if response.status == 302 {
            "registered".into()
        } else {
            body(&response)
        }
    }

    #[test]
    fn an_invite_only_server_registers_a_player_once_per_unexpired_code() {
        let (mut app, admin) = admin_app_with_storage();
        set_registration(&mut app, "invite");
        let made = post_from_page(
            &app,
            &admin,
            "/admin/invites",
            "/admin/invites/create",
            &[("days", "3"), ("count", "2")],
        );
        assert_eq!(made.status, 302);
        let listed = app.identity.lock().unwrap().invites().unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed[0].expires - listed[0].created == 3 * 86_400);
        let page = body(&signed_get(&app, &admin, "/admin/invites"));
        assert!(page.contains("unused"));
        let (first, second) = (listed[0].code.clone(), listed[1].code.clone());

        assert!(register_with_invite(&app, "iris", "").contains("That invite code is not valid"));
        assert!(register_with_invite(&app, "iris", "AAAA-BBBB-CCCC")
            .contains("That invite code is not valid"));
        // Typed with dashes and in lower case, as a player would.
        let typed = format!("{}-{}-{}", &first[0..4], &first[4..8], &first[8..]).to_lowercase();
        assert_eq!(register_with_invite(&app, "iris", &typed), "registered");
        assert!(
            register_with_invite(&app, "jade", &first).contains("That invite code is not valid"),
            "single use"
        );
        let used = app.identity.lock().unwrap().invites().unwrap();
        let spent = used.iter().find(|i| i.code == first).unwrap();
        assert!(spent.used_at != 0 && spent.used_by.is_some());
        let page = body(&signed_get(&app, &admin, "/admin/invites"));
        assert!(page.contains("used by account"), "{page}");

        // A refused username gives the code back.
        assert!(register_with_invite(&app, "iris", &second).contains("already"));
        assert_eq!(register_with_invite(&app, "jade", &second), "registered");
    }

    #[test]
    fn an_expired_invite_is_refused_and_a_deleted_one_is_gone() {
        let (mut app, admin) = admin_app_with_storage();
        set_registration(&mut app, "invite");
        let admin_id = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("root")
            .unwrap()
            .unwrap()
            .id;
        let now = app.now();
        {
            let mut identity = app.identity.lock().unwrap();
            identity
                .create_invite("OLDOLDOLDOLD", now - 100, now - 1, admin_id)
                .unwrap();
            identity
                .create_invite("GONEGONEGONE", now, now + 1000, admin_id)
                .unwrap();
        }
        assert!(register_with_invite(&app, "kai", "OLDOLDOLDOLD")
            .contains("That invite code is not valid"));
        let page = body(&signed_get(&app, &admin, "/admin/invites"));
        assert!(page.contains("expired"));
        post_from_page(
            &app,
            &admin,
            "/admin/invites",
            "/admin/invites/delete",
            &[("code", "GONEGONEGONE")],
        );
        assert!(register_with_invite(&app, "kai", "GONEGONEGONE")
            .contains("That invite code is not valid"));
    }

    #[test]
    fn a_closed_server_takes_no_registration_and_a_non_admin_cannot_make_invites() {
        let (mut app, _admin) = admin_app_with_storage();
        let (player, _) = register_and_login(&app, "lena", "correcthorse");
        set_registration(&mut app, "closed");
        assert!(body(&app.route(&get("/register"))).contains("Registration is closed"));
        // The closed page has no form, so a posted one borrows its token
        // from the login page.
        let page = app.route(&get("/login"));
        let mut attempt = form(
            "/register",
            &[
                ("username", "mia"),
                ("password", "correcthorse"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        attempt.cookie = cookie_from(&page);
        assert!(body(&app.route(&attempt)).contains("Registration is closed"));
        assert!(app
            .identity
            .lock()
            .unwrap()
            .account_by_username("mia")
            .unwrap()
            .is_none());
        assert_eq!(signed_get(&app, &player, "/admin/invites").status, 403);
    }

    fn create_account(app: &WebApp, admin: &str, fields: &[(&str, &str)]) -> HttpResponse {
        post_from_page(
            app,
            admin,
            "/admin/accounts/new",
            "/admin/accounts/create",
            fields,
        )
    }

    fn audit_actions(app: &WebApp) -> Vec<String> {
        app.storage
            .as_ref()
            .unwrap()
            .lock()
            .unwrap()
            .audit_log_recent(20)
            .unwrap()
            .into_iter()
            .map(|r| r.action)
            .collect()
    }

    #[test]
    fn an_admin_creates_an_account_that_logs_in_like_a_registered_one() {
        let (mut app, admin) = admin_app_with_storage();
        set_registration(&mut app, "closed");
        let made = create_account(
            &app,
            &admin,
            &[
                ("username", "nina"),
                ("password", "correcthorse"),
                ("email", "nina@example.com"),
            ],
        );
        assert_eq!(made.status, 200, "{}", body(&made));
        assert!(body(&made).contains("Account created"));
        assert!(audit_actions(&app).contains(&"account-create".to_string()));
        let row = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("nina")
            .unwrap()
            .unwrap();
        assert!(
            !app.identity
                .lock()
                .unwrap()
                .account_row(row.id)
                .unwrap()
                .unwrap()
                .admin
        );
        assert!(app
            .identity
            .lock()
            .unwrap()
            .game_password(row.id)
            .unwrap()
            .is_some());
        let page = app.route(&get("/login"));
        let mut login = form(
            "/login",
            &[
                ("username", "nina"),
                ("password", "correcthorse"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        login.cookie = cookie_from(&page);
        assert_eq!(app.route(&login).status, 302);
    }

    #[test]
    fn a_generated_password_is_shown_once_and_works() {
        let (app, admin) = admin_app_with_storage();
        let made = body(&create_account(
            &app,
            &admin,
            &[("username", "omar"), ("password", ""), ("admin", "1")],
        ));
        let start = made.find("<code>").expect("password shown") + 6;
        let password = made[start..made[start..].find("</code>").unwrap() + start].to_string();
        assert!(password.len() >= 8);
        let id = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("omar")
            .unwrap()
            .unwrap()
            .id;
        assert!(
            app.identity
                .lock()
                .unwrap()
                .account_row(id)
                .unwrap()
                .unwrap()
                .admin
        );
        let page = app.route(&get("/login"));
        let mut login = form(
            "/login",
            &[
                ("username", "omar"),
                ("password", &password),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        login.cookie = cookie_from(&page);
        assert_eq!(app.route(&login).status, 302);
    }

    #[test]
    fn an_admin_created_account_skips_signup_approval() {
        let mut config = Config::default();
        config.web.signup_approval = true;
        let (mut app, admin) = admin_app_with_storage();
        let mut merged = (*app.config).clone();
        merged.web.signup_approval = config.web.signup_approval;
        app.config = Arc::new(merged);
        create_account(
            &app,
            &admin,
            &[("username", "pia"), ("password", "correcthorse")],
        );
        let id = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("pia")
            .unwrap()
            .unwrap()
            .id;
        let row = app
            .identity
            .lock()
            .unwrap()
            .account_row(id)
            .unwrap()
            .unwrap();
        assert_eq!(row.status, "active");
    }

    #[test]
    fn account_creation_is_admin_only_checked_and_unique() {
        let (app, admin) = admin_app_with_storage();
        let (player, _) = register_and_login(&app, "lena", "correcthorse");
        assert_eq!(signed_get(&app, &player, "/admin/accounts/new").status, 403);
        let mut post = form(
            "/admin/accounts/create",
            &[
                ("username", "quin"),
                ("password", "correcthorse"),
                ("csrf", "x"),
            ],
        );
        post.cookie = player.clone();
        assert_eq!(app.route(&post).status, 403);
        let visitor = app.route(&get("/admin/accounts/new"));
        assert_eq!(visitor.status, 302);
        assert_eq!(
            visitor
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                .map(|(_, v)| v.as_str()),
            Some("/login")
        );
        let mut bad = form(
            "/admin/accounts/create",
            &[
                ("username", "quin"),
                ("password", "correcthorse"),
                ("csrf", "wrong"),
            ],
        );
        bad.cookie = admin.clone();
        assert_eq!(app.route(&bad).status, 403);
        assert!(app
            .identity
            .lock()
            .unwrap()
            .account_by_username("quin")
            .unwrap()
            .is_none());
        assert!(body(&signed_get(&app, &admin, "/admin/accounts/new")).contains("Create account"));
        assert!(!audit_actions(&app).contains(&"account-create".to_string()));

        let ok = create_account(
            &app,
            &admin,
            &[("username", "quin"), ("password", "correcthorse")],
        );
        assert!(body(&ok).contains("Account created"));
        let dup = create_account(
            &app,
            &admin,
            &[("username", "quin"), ("password", "correcthorse")],
        );
        assert!(body(&dup).contains("already"), "{}", body(&dup));
        let short = create_account(&app, &admin, &[("username", "rex"), ("password", "short")]);
        assert!(body(&short).contains("at least 8"));
        assert!(app
            .identity
            .lock()
            .unwrap()
            .account_by_username("rex")
            .unwrap()
            .is_none());
        assert_eq!(
            audit_actions(&app)
                .iter()
                .filter(|a| *a == "account-create")
                .count(),
            1
        );
    }

    #[test]
    fn a_closed_server_hides_the_register_link() {
        let (mut app, _admin) = admin_app_with_storage();
        assert!(body(&app.route(&get("/login"))).contains("href=\"/register\""));
        set_registration(&mut app, "closed");
        assert!(!body(&app.route(&get("/login"))).contains("href=\"/register\""));
        assert!(!body(&app.route(&get("/register"))).contains("href=\"/register\""));
    }

    #[test]
    fn an_unrecognised_registration_mode_is_closed() {
        let mut config = Config::default();
        config.web.registration = "invtie".into();
        assert_eq!(
            config.web.registration_mode(),
            crate::config::RegistrationMode::Closed
        );
        assert_eq!(
            Config::default().web.registration_mode(),
            crate::config::RegistrationMode::Open
        );
    }

    /// A mail channel that keeps what it was asked to send.
    #[derive(Default)]
    struct Outbox(Mutex<Vec<(String, String)>>);

    impl crate::notify::AccountNotifier for Arc<Outbox> {
        fn notify(&self, n: &crate::notify::Notification) -> crate::notify::Delivery {
            self.0
                .lock()
                .unwrap()
                .push((n.subject.to_string(), n.credential_body.to_string()));
            crate::notify::Delivery::Delivered
        }
    }

    fn app_with_outbox() -> (WebApp, Arc<Outbox>) {
        let outbox = Arc::new(Outbox::default());
        let channel: Arc<dyn crate::notify::AccountNotifier> = Arc::new(outbox.clone());
        let app = app_with(
            email_config(),
            SteamVerifyMode::None,
            crate::steam_verify::FakeSteamProfileFetcher::default(),
        )
        .with_notifier(crate::notify::NotifierChain::new(vec![channel]));
        (app, outbox)
    }

    /// The first run of `n` characters after `marker` in a mail body.
    fn after(mail: &str, marker: &str, n: usize) -> String {
        let start = mail.find(marker).expect(marker) + marker.len();
        mail[start..].chars().take(n).collect()
    }

    #[test]
    fn registration_mails_a_six_digit_code_that_confirms_the_address() {
        let (app, outbox) = app_with_outbox();
        let page = app.route(&get("/register"));
        let mut request = form(
            "/register",
            &[
                ("username", "nora"),
                ("password", "correcthorse"),
                ("email", "nora@example.com"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        request.cookie = cookie_from(&page);
        let cookie = cookie_from(&app.route(&request));
        let mail = outbox.0.lock().unwrap()[0].1.clone();
        assert!(
            mail.contains("/verify-email?token="),
            "the link is still there"
        );
        let code = after(&mail, "account page:\n\n", 6);
        assert!(code.bytes().all(|b| b.is_ascii_digit()), "{mail}");
        let account = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("nora")
            .unwrap()
            .unwrap()
            .id;

        let wrong = if code == "000000" { "000001" } else { "000000" };
        let refused = post_from_page(
            &app,
            &cookie,
            "/account",
            "/account/email/code",
            &[("code", wrong)],
        );
        assert!(body(&refused).contains("That code is wrong or has expired"));
        assert_eq!(
            app.identity.lock().unwrap().email_of(account).unwrap(),
            Some(("nora@example.com".into(), false))
        );
        let done = post_from_page(
            &app,
            &cookie,
            "/account",
            "/account/email/code",
            &[("code", &code)],
        );
        assert!(body(&done).contains("Email confirmed"));
        assert_eq!(
            app.identity.lock().unwrap().email_of(account).unwrap(),
            Some(("nora@example.com".into(), true))
        );
    }

    #[test]
    fn a_player_files_a_problem_report_and_an_admin_lists_and_resolves_it() {
        let (app, admin) = admin_app_with_storage();
        let (cookie, _) = register_and_login(&app, "tess", "correcthorse");
        let form_page = body(&signed_get(&app, &cookie, "/account/report"));
        assert!(form_page.contains("value=\"tess\""), "name prefilled");
        assert!(form_page.contains("UTC\""), "time defaulted");
        let sent = post_from_page(
            &app,
            &cookie,
            "/account/report",
            "/account/report",
            &[
                ("title", "pes2013"),
                ("error_code", "CODE:VNBP750"),
                ("player", "tess"),
                ("other_player", "<b>bob</b>"),
                ("happened", "2026-10-20 12:00 UTC"),
                ("menu_path", "Online > Quick Match"),
                ("description", "Stuck <script>alert(1)</script>"),
            ],
        );
        assert!(body(&sent).contains("Report sent"), "{}", body(&sent));
        let page = body(&signed_get(&app, &admin, "/admin/reports"));
        assert!(
            page.contains("CODE:VNBP750") && page.contains("Open"),
            "{page}"
        );
        assert!(page.contains("&lt;b&gt;bob&lt;/b&gt;"));
        assert!(page.contains("&lt;script&gt;") && !page.contains("<script>alert"));
        let id = app.identity.lock().unwrap().problem_reports().unwrap()[0].id;
        let id = id.to_string();
        let done = post_from_page(
            &app,
            &admin,
            "/admin/reports",
            "/admin/reports/resolve",
            &[("id", &id)],
        );
        assert_eq!(done.status, 302);
        assert!(body(&signed_get(&app, &admin, "/admin/reports")).contains("Resolved"));
        assert_eq!(signed_get(&app, &cookie, "/admin/reports").status, 403);
    }

    #[test]
    fn reports_list_newest_first() {
        let (app, admin) = admin_app_with_storage();
        let (cookie, _) = register_and_login(&app, "ned", "correcthorse");
        for text in ["first one", "second one"] {
            post_from_page(
                &app,
                &cookie,
                "/account/report",
                "/account/report",
                &[("title", "pes6"), ("description", text)],
            );
        }
        let page = body(&signed_get(&app, &admin, "/admin/reports"));
        assert!(page.find("second one").unwrap() < page.find("first one").unwrap());
    }

    #[test]
    fn problem_reports_are_refused_when_logged_out() {
        let (app, _) = admin_app_with_storage();
        assert_eq!(app.route(&get("/account/report")).status, 302);
        assert_eq!(app.route(&get("/admin/reports")).status, 302);
        let page = app.route(&get("/login"));
        let mut request = form(
            "/account/report",
            &[
                ("title", "pes6"),
                ("description", "x"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        request.cookie = cookie_from(&page);
        assert_eq!(app.route(&request).status, 302);
        assert!(app
            .identity
            .lock()
            .unwrap()
            .problem_reports()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn problem_reports_are_limited_per_account() {
        let (app, _) = admin_app_with_storage();
        let (cookie, _) = register_and_login(&app, "uma", "correcthorse");
        let send = || {
            body(&post_from_page(
                &app,
                &cookie,
                "/account/report",
                "/account/report",
                &[("title", "pes6"), ("description", "again")],
            ))
        };
        for _ in 0..5 {
            assert!(send().contains("Report sent"));
        }
        assert!(send().contains("Too many reports"));
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .problem_reports()
                .unwrap()
                .len(),
            5
        );
    }

    #[test]
    fn guessing_email_codes_is_stopped_after_a_few_tries() {
        let (app, _outbox) = app_with_outbox();
        let (cookie, account) = register_and_login(&app, "omar", "correcthorse");
        app.identity
            .lock()
            .unwrap()
            .set_email(account, "omar@example.com")
            .unwrap();
        let real = crate::tokens::code(
            app.config.email.token_secret.as_bytes(),
            "verify-email",
            account,
            "omar@example.com",
        );
        let wrong = if real == "123456" { "654321" } else { "123456" };
        for _ in 0..5 {
            let r = post_from_page(
                &app,
                &cookie,
                "/account",
                "/account/email/code",
                &[("code", wrong)],
            );
            assert!(body(&r).contains("That code is wrong"));
        }
        let blocked = post_from_page(
            &app,
            &cookie,
            "/account",
            "/account/email/code",
            &[("code", &real)],
        );
        assert!(
            body(&blocked).contains("Too many attempts"),
            "even the right code waits"
        );
    }

    #[test]
    fn a_password_is_reset_through_the_mailed_link_and_the_old_one_stops_working() {
        let (app, outbox) = app_with_outbox();
        let (_, account) = register_and_login(&app, "pia", "oldpassword1");
        app.identity
            .lock()
            .unwrap()
            .set_email(account, "pia@example.com")
            .unwrap();
        let page = app.route(&get("/forgot-password"));
        let mut ask = form(
            "/forgot-password",
            &[("email", "pia@example.com"), ("csrf", &extract_csrf(&page))],
        );
        ask.cookie = cookie_from(&page);
        assert!(body(&app.route(&ask)).contains("a reset link has been sent"));
        let mail = outbox.0.lock().unwrap().last().unwrap().1.clone();
        let token = mail
            .split("/reset-password?token=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .expect("a reset link")
            .to_string();

        let page = app.route(&get_with_query(
            "/reset-password",
            &format!("token={token}"),
        ));
        let mut set = form(
            "/reset-password",
            &[
                ("token", &token),
                ("password", "brandnewpass"),
                ("csrf", &extract_csrf(&page)),
            ],
        );
        set.cookie = cookie_from(&page);
        assert!(body(&app.route(&set)).contains("Your website password has been reset"));
        for (password, ok) in [("brandnewpass", true), ("oldpassword1", false)] {
            let page = app.route(&get("/login"));
            let mut login = form(
                "/login",
                &[
                    ("username", "pia@example.com"),
                    ("password", password),
                    ("csrf", &extract_csrf(&page)),
                ],
            );
            login.cookie = cookie_from(&page);
            assert_eq!(app.route(&login).status == 302, ok, "{password}");
        }
    }

    #[test]
    fn the_dashboard_shows_rank_rating_season_record_recent_results_and_live_matches() {
        let app = public_stats_app(true);
        let (cookie, id) = register_and_login(&app, "alice", "correcthorse");
        assert_eq!(id, UserId(1), "the account whose profile played");
        app.rooms
            .lock()
            .unwrap()
            .push(pes_world::world::RoomSummary {
                title: Title::Pes5,
                lobby: LobbyId(1),
                lobby_name: "Open".into(),
                room: RoomId(1),
                name: "room".into(),
                occupants: vec!["Player1".into(), "Player2".into()],
                phase: pes_world::model::MatchPhase::Playing,
                score: pes_world::model::Score { home: 2, away: 1 },
                match_time: None,
                clock: 0,
                state: 0,
            });
        let page = body(&signed_get(&app, &cookie, "/dashboard"));
        for want in [
            "Player1</h2>",
            "<span>Rank</span>",
            "<span>Rating</span>",
            "<span>Won-drawn-lost</span>",
            "<b>1-0-0</b>",
            "Recent results",
            "Player1 1-0 Player2",
            "Won",
            "Player1 vs Player2",
            "<td data-label=\"Score\">2-1</td>",
            "You",
        ] {
            assert!(page.contains(want), "{want}: {page}");
        }
        assert_eq!(app.route(&get("/dashboard")).status, 302, "signed-in only");
    }

    #[test]
    fn kosovo_is_not_offered_not_savable_and_a_stored_one_shows_as_not_set() {
        let app = app();
        let (cookie, id) = register_and_login(&app, "rhea", "correcthorse");
        let settings = body(&signed_get(&app, &cookie, "/account/settings"));
        assert!(!settings.contains("value=\"XK\"") && !settings.contains("Kosovo"));
        let refused = post_from_page(
            &app,
            &cookie,
            "/account/settings",
            "/account/settings/profile",
            &[("country", "XK"), ("favourite_team", ""), ("bio", "")],
        );
        assert!(body(&refused).contains("Choose a country from the list"));
        assert_eq!(
            app.identity
                .lock()
                .unwrap()
                .account_profile(id)
                .unwrap()
                .country,
            ""
        );
        app.identity
            .lock()
            .unwrap()
            .set_account_profile(
                id,
                &pes_storage_sqlite::AccountProfile {
                    country: "XK".into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let settings = body(&signed_get(&app, &cookie, "/account/settings"));
        assert!(!settings.contains(" selected>"), "{settings}");
        assert_eq!(app.route(&get("/static/flags/xk.svg")).status, 404);
    }

    #[test]
    fn settings_keep_a_country_a_favourite_team_and_a_bio_and_the_prompt_goes_away() {
        let app = app();
        let (cookie, id) = register_and_login(&app, "quinn", "correcthorse");
        assert!(!body(&account_page_response(&app, &cookie)).contains("Choose your country"));
        assert!(!body(&signed_get(&app, &cookie, "/dashboard")).contains("Choose your country"));
        let settings = body(&signed_get(&app, &cookie, "/account/settings"));
        assert!(
            settings.contains("<select name=\"country\">"),
            "native fallback select"
        );

        let bad = post_from_page(
            &app,
            &cookie,
            "/account/settings",
            "/account/settings/profile",
            &[("country", "XX"), ("favourite_team", "Reds"), ("bio", "hi")],
        );
        assert!(body(&bad).contains("Choose a country from the list"));
        let long = post_from_page(
            &app,
            &cookie,
            "/account/settings",
            "/account/settings/profile",
            &[
                ("country", "RS"),
                ("favourite_team", &"t".repeat(41)),
                ("bio", ""),
            ],
        );
        assert!(body(&long).contains("A field is too long"));
        assert_eq!(
            app.identity.lock().unwrap().account_profile(id).unwrap(),
            Default::default()
        );

        let saved = post_from_page(
            &app,
            &cookie,
            "/account/settings",
            "/account/settings/profile",
            &[
                ("country", "RS"),
                ("favourite_team", "Red Star"),
                ("bio", "<b>hello</b>"),
            ],
        );
        let page = body(&saved);
        assert!(page.contains("Saved"));
        assert!(page.contains("&lt;b&gt;hello&lt;/b&gt;") && !page.contains("<b>hello"));
        assert!(page.contains("<option value=\"RS\" selected>Serbia</option>"));
        let stored = app.identity.lock().unwrap().account_profile(id).unwrap();
        assert_eq!(
            (stored.country.as_str(), stored.favourite_team.as_str()),
            ("RS", "Red Star")
        );
        assert!(!body(&account_page_response(&app, &cookie)).contains("Choose your country"));

        // The country prompt sets only the country and leaves the rest.
        app.identity
            .lock()
            .unwrap()
            .set_account_profile(
                id,
                &pes_storage_sqlite::AccountProfile {
                    country: String::new(),
                    ..stored
                },
            )
            .unwrap();
        post_from_page(
            &app,
            &cookie,
            "/account",
            "/account/settings/country",
            &[("country", "DE")],
        );
        let again = app.identity.lock().unwrap().account_profile(id).unwrap();
        assert_eq!(
            (again.country.as_str(), again.favourite_team.as_str()),
            ("DE", "Red Star")
        );
    }

    #[test]
    fn a_player_sees_the_browsers_signed_in_and_signs_out_the_others() {
        let app = app();
        let (first, _) = register_and_login(&app, "rhea", "correcthorse");
        let (second, _) = relogin(&app, String::new(), "rhea", "correcthorse");
        let (_, _) = register_and_login(&app, "sven", "correcthorse");
        let (stranger, _) = relogin(&app, String::new(), "sven", "correcthorse");

        let page = body(&signed_get(&app, &second, "/account/settings"));
        assert_eq!(page.matches("This browser").count(), 1, "{page}");
        assert_eq!(
            page.matches("Sign out</button>").count(),
            1,
            "the other one"
        );
        let sid = {
            let marker = "name=\"sid\" value=\"";
            let start = page.find(marker).unwrap() + marker.len();
            page[start..].split('"').next().unwrap().to_string()
        };

        // Another account's session is not reachable by naming its id.
        let other_sid = dashboard_session_ids(&stranger);
        let miss = post_from_page(
            &app,
            &second,
            "/account/settings",
            "/account/sessions/end",
            &[("sid", &other_sid)],
        );
        assert!(body(&miss).contains("Nothing to sign out"));
        assert_eq!(signed_get(&app, &stranger, "/account").status, 200);

        let done = post_from_page(
            &app,
            &second,
            "/account/settings",
            "/account/sessions/end",
            &[("sid", &sid)],
        );
        assert!(body(&done).contains("Signed out"));
        assert_eq!(location(&signed_get(&app, &first, "/account")), "/login");
        assert_eq!(
            signed_get(&app, &second, "/account").status,
            200,
            "this one stays"
        );
    }

    /// The id of the one session the cookie belongs to.
    fn dashboard_session_ids(cookie: &str) -> String {
        let token = cookie.split_once('=').unwrap().1;
        crate::web::dashboard::session_id(token)
    }

    #[test]
    fn signing_out_all_other_browsers_leaves_the_current_one() {
        let app = app();
        let (_, _) = register_and_login(&app, "tess", "correcthorse");
        let others: Vec<String> = (0..3)
            .map(|_| relogin(&app, String::new(), "tess", "correcthorse").0)
            .collect();
        let current = relogin(&app, String::new(), "tess", "correcthorse").0;
        let done = post_from_page(
            &app,
            &current,
            "/account/settings",
            "/account/sessions/end",
            &[("sid", "others")],
        );
        assert!(body(&done).contains("Signed out"));
        for cookie in &others {
            assert_eq!(location(&signed_get(&app, cookie, "/account")), "/login");
        }
        assert_eq!(signed_get(&app, &current, "/account").status, 200);
    }

    // --- competition match reports on the web ------------------------

    /// A competition with one agreed, one disputed and one rejected record.
    fn competition_with_reports(p1: i32, p2: i32) -> pes_world::competition::CompetitionRecord {
        use pes_world::competition::{CompetitionRecord, Entrant};
        use pes_world::competition_reports::{MatchReports, Report};
        use pes_world::ProfileId;
        let (a, b) = (ProfileId(p1), ProfileId(p2));
        let entrant = |p: ProfileId, name: &str| Entrant {
            profile: p,
            name: name.into(),
            team: None,
            out: false,
            withdrawn: false,
        };
        let result = |own, other| Report::Result {
            own_points: own,
            team_slot: 0,
            other_points: other,
        };
        let mut r = CompetitionRecord::new(601, 2).for_title(Title::Pes5);
        r.entrants = vec![entrant(a, "Player1"), entrant(b, "Player2")];

        let mut agreed = MatchReports::new(1, a, b, 0);
        agreed.submit(a, Report::Goal { scorer: 9 }, 1).unwrap();
        agreed.finish(1, 0, 10);
        agreed.submit(a, result(30, 10), 11).unwrap();
        agreed.submit(b, result(10, 30), 11).unwrap();
        agreed.judge(11);

        let mut disputed = MatchReports::new(2, a, b, 0);
        disputed.submit(a, Report::Goal { scorer: 4 }, 1).unwrap();
        disputed.finish(2, 0, 10);
        disputed.judge(1_000);

        let mut rejected = MatchReports::new(3, a, b, 0);
        let why = rejected
            .submit(a, Report::Goal { scorer: 200 }, 1)
            .unwrap_err();
        rejected.taint(a, why);
        rejected.finish(0, 0, 10);
        rejected.judge(1_000);

        r.tallies.add(&agreed);
        r.reports = vec![agreed, disputed, rejected];
        r
    }

    fn save_competition(
        storage: &Arc<Mutex<pes_storage_sqlite::SqliteStorage>>,
        record: pes_world::competition::CompetitionRecord,
    ) {
        use pes_storage::Storage as _;
        storage
            .lock()
            .unwrap()
            .apply(
                9_000,
                &[pes_world::Event::CompetitionSaved {
                    title: record.title.clone(),
                    compe: record.compe,
                    record: Some(record),
                }],
            )
            .unwrap();
    }

    #[test]
    fn a_disputed_match_is_shown_marked_and_left_out_of_the_totals() {
        let (app, storage) = public_stats_app_and_storage(true);
        let id = |n: &str| {
            json_of(&app.route(&get(&format!("/profiles/{n}"))))["id"]
                .as_i64()
                .unwrap() as i32
        };
        let (p1, p2) = (id("Player1"), id("Player2"));
        save_competition(&storage, competition_with_reports(p1, p2));

        let detail = json_of(&app.route(&get("/competitions/pes5/601")));
        let states: Vec<_> = detail["matches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["state"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(states, ["agreed", "disputed", "rejected"]);
        assert_eq!(detail["matches"][0]["countedInTotals"], true);
        assert_eq!(detail["matches"][1]["countedInTotals"], false);
        assert!(detail["matches"][1]["reason"]
            .as_str()
            .unwrap()
            .contains("Goal reports do not add up to the final score"));
        assert_eq!(
            detail["matches"][2]["reason"],
            "Report names a player slot the squad does not have"
        );
        assert_eq!(detail["disputed"]["count"], 2);
        assert_eq!(detail["disputed"]["note"], "2 disputed matches not counted");
        // Totals: the agreed record only.
        assert_eq!(detail["players"][0]["goals"], 1);
        assert_eq!(detail["topScorers"].as_array().unwrap().len(), 1);
        assert_eq!(detail["topScorers"][0]["slot"], 9);
        assert_eq!(detail["matches"][0]["scorers"][0]["slot"], 9);
        assert!(detail["matches"][1]["scorers"]
            .as_array()
            .unwrap()
            .is_empty());
        // No raw report bodies on the public side.
        let text = detail.to_string();
        assert!(
            !text.contains("scorer\":4") && !text.contains("Goal {"),
            "{text}"
        );

        let profile = json_of(&app.route(&get("/profiles/Player1")));
        assert_eq!(profile["disputed"]["count"], 2);
        assert_eq!(
            profile["disputed"]["note"],
            "2 disputed matches not counted"
        );
        assert_eq!(profile["competitions"][0]["goals"], 1);

        let list = json_of(&app.route(&get("/competitions")));
        assert_eq!(list["competitions"][0]["disputed"]["count"], 2);

        let page = String::from_utf8(app.route(&get("/competition/pes5/601")).body).unwrap();
        assert!(
            page.contains("<strong>Disputed</strong>: Goal reports do not add up"),
            "{page}"
        );
        assert!(page.contains("<strong>Rejected</strong>"), "{page}");
        assert!(page.contains("2 disputed matches not counted"), "{page}");
        assert!(page.contains("Agreed match records only"), "{page}");
        let player = String::from_utf8(app.route(&get(&format!("/player/{p1}"))).body).unwrap();
        assert!(
            player.contains("2 disputed matches not counted"),
            "{player}"
        );

        assert_ne!(
            public_stats_app(false).route(&get("/competitions")).status,
            200
        );
    }

    #[test]
    fn the_admin_report_list_shows_raw_reports_and_actions_to_admins_only() {
        let (app, cookie) = admin_app_with_storage();
        let storage = app.storage.clone().unwrap();
        save_competition(&storage, competition_with_reports(1, 2));
        let mut r = get("/admin/competition-reports");
        r.cookie = cookie.clone();
        let body = String::from_utf8(app.route(&r).body).unwrap();
        assert!(body.contains("Goal { scorer: 4 }"), "{body}");
        assert!(
            body.contains("Count this record") && body.contains("Void"),
            "{body}"
        );
        assert!(
            body.contains("match 2: disputed") && body.contains("match 3: rejected"),
            "{body}"
        );
        assert!(!body.contains("match 1:"), "agreed records are not listed");
        let anon = get("/admin/competition-reports");
        assert_ne!(app.route(&anon).status, 200);
    }

    // --- Groups ----------------------------------------------------------

    mod groups {
        use super::*;
        use pes_world::command::Command;
        use pes_world::groups::GroupRole;
        use pes_world::ids::GroupId;
        use pes_world::world::{GroupBoard, GroupBoardMember, GroupBoardRow, PanelGroupAction};

        fn member(user: UserId, name: &str, role: GroupRole) -> GroupBoardMember {
            GroupBoardMember {
                user,
                profile: None,
                name: name.into(),
                role,
                online: false,
            }
        }

        struct Fixture {
            app: WebApp,
            sink: Arc<Mutex<Vec<Command>>>,
            admin: String,
            leader: (String, UserId),
            member: (String, UserId),
            outsider: (String, UserId),
        }

        /// Group 5 "Reds": alice leads, bob is a member, dave has applied.
        fn fixture() -> Fixture {
            let (app, admin) = admin_app_with_storage();
            let sink = Arc::new(Mutex::new(Vec::new()));
            let app = app.with_group_sink(sink.clone());
            let alice = register_and_login(&app, "alice", "alicepass1");
            let bob = register_and_login(&app, "bob", "bobpass123");
            let carol = register_and_login(&app, "carol", "carolpass1");
            let dave = register_and_login(&app, "dave", "davepass12");
            *app.groups.lock().unwrap() = GroupBoard {
                groups: vec![GroupBoardRow {
                    title: "pes6".into(),
                    id: GroupId(5),
                    name: "Reds".into(),
                    leader: alice.1,
                    comment: String::new(),
                    members: vec![
                        member(alice.1, "alice", GroupRole::Leader),
                        member(bob.1, "bob", GroupRole::Member),
                    ],
                    applicants: vec![member(dave.1, "dave", GroupRole::Applicant)],
                }],
                titles: Default::default(),
            };
            Fixture {
                app,
                sink,
                admin,
                leader: alice,
                member: bob,
                outsider: carol,
            }
        }

        fn page_of(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
            let mut r = get(path);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn post(app: &WebApp, cookie: &str, path: &str, fields: &[(&str, &str)]) -> HttpResponse {
            let csrf = extract_csrf(&page_of(app, cookie, "/groups"));
            let mut all = fields.to_vec();
            all.push(("csrf", &csrf));
            let mut r = form(path, &all);
            r.cookie = cookie.into();
            app.route(&r)
        }

        #[test]
        fn a_leader_sees_the_controls_a_member_does_not() {
            let f = fixture();
            let leader =
                String::from_utf8_lossy(&page_of(&f.app, &f.leader.0, "/groups").body).into_owned();
            for needle in ["Reds", "Hand over", "Kick", "Approve", "Reject", "Disband"] {
                assert!(leader.contains(needle), "{needle}: {leader}");
            }
            let member =
                String::from_utf8_lossy(&page_of(&f.app, &f.member.0, "/groups").body).into_owned();
            assert!(member.contains("Leave"), "{member}");
            for needle in ["Hand over", "Kick", "Approve", "Disband"] {
                assert!(!member.contains(needle), "{needle}: {member}");
            }
            let outsider = String::from_utf8_lossy(&page_of(&f.app, &f.outsider.0, "/groups").body)
                .into_owned();
            assert!(outsider.contains("Apply"), "{outsider}");
        }

        #[test]
        fn the_leader_hands_over_kicks_decides_and_disbands() {
            let f = fixture();
            let bob = f.member.1.get().to_string();
            let dave = {
                let board = f.app.groups.lock().unwrap();
                board.groups[0].applicants[0].user.get().to_string()
            };
            let c = &f.leader.0;
            for (path, fields) in [
                (
                    "/groups/handover",
                    vec![("group", "5"), ("user", bob.as_str())],
                ),
                ("/groups/kick", vec![("group", "5"), ("user", bob.as_str())]),
                (
                    "/groups/decide",
                    vec![("group", "5"), ("user", dave.as_str()), ("accept", "1")],
                ),
                (
                    "/groups/decide",
                    vec![("group", "5"), ("user", dave.as_str()), ("accept", "0")],
                ),
                ("/groups/disband", vec![("group", "5")]),
            ] {
                assert_eq!(post(&f.app, c, path, &fields).status, 302, "{path}");
            }
            let sent = f.sink.lock().unwrap().clone();
            let by = Some(f.leader.1);
            let g = GroupId(5);
            let expect = |action| Command::PanelGroup {
                by,
                group: g,
                action,
            };
            assert_eq!(
                sent,
                vec![
                    expect(PanelGroupAction::Handover { target: f.member.1 }),
                    expect(PanelGroupAction::Kick { target: f.member.1 }),
                    expect(PanelGroupAction::Decide {
                        applicant: UserId(dave.parse().unwrap()),
                        accept: true
                    }),
                    expect(PanelGroupAction::Decide {
                        applicant: UserId(dave.parse().unwrap()),
                        accept: false
                    }),
                    expect(PanelGroupAction::Disband),
                ]
            );
        }

        #[test]
        fn only_the_leader_may_manage_the_group() {
            let f = fixture();
            let alice = f.leader.1.get().to_string();
            let bob = f.member.1.get().to_string();
            for cookie in [&f.member.0, &f.outsider.0] {
                for (path, fields) in [
                    (
                        "/groups/kick",
                        vec![("group", "5"), ("user", alice.as_str())],
                    ),
                    (
                        "/groups/handover",
                        vec![("group", "5"), ("user", bob.as_str())],
                    ),
                    ("/groups/disband", vec![("group", "5")]),
                    (
                        "/groups/decide",
                        vec![("group", "5"), ("user", bob.as_str()), ("accept", "1")],
                    ),
                ] {
                    assert_eq!(post(&f.app, cookie, path, &fields).status, 403, "{path}");
                }
            }
            // The leader cannot kick themselves or someone outside the group.
            let carol = f.outsider.1.get().to_string();
            for who in [alice.as_str(), carol.as_str()] {
                let r = post(
                    &f.app,
                    &f.leader.0,
                    "/groups/kick",
                    &[("group", "5"), ("user", who)],
                );
                assert_eq!(r.status, 403);
            }
            assert!(f.sink.lock().unwrap().is_empty());
        }

        #[test]
        fn anyone_applies_and_a_member_leaves() {
            let f = fixture();
            assert_eq!(
                post(&f.app, &f.outsider.0, "/groups/apply", &[("group", "5")]).status,
                302
            );
            assert_eq!(
                post(&f.app, &f.member.0, "/groups/leave", &[("group", "5")]).status,
                302
            );
            // A member cannot apply to a group while in one; an outsider
            // cannot leave one they are not in.
            assert_eq!(
                post(&f.app, &f.member.0, "/groups/apply", &[("group", "5")]).status,
                400
            );
            assert_eq!(
                post(&f.app, &f.outsider.0, "/groups/leave", &[("group", "5")]).status,
                403
            );
            let sent = f.sink.lock().unwrap().clone();
            assert_eq!(
                sent,
                vec![
                    Command::PanelGroup {
                        by: Some(f.outsider.1),
                        group: GroupId(5),
                        action: PanelGroupAction::Apply
                    },
                    Command::PanelGroup {
                        by: Some(f.member.1),
                        group: GroupId(5),
                        action: PanelGroupAction::Leave
                    },
                ]
            );
        }

        #[test]
        fn a_group_form_without_a_valid_token_or_session_does_nothing() {
            let f = fixture();
            let mut r = form("/groups/disband", &[("group", "5"), ("csrf", "wrong")]);
            r.cookie = f.leader.0.clone();
            assert_eq!(f.app.route(&r).status, 403);
            let anon = form("/groups/disband", &[("group", "5")]);
            assert_eq!(location(&f.app.route(&anon)), "/login");
            assert!(f.sink.lock().unwrap().is_empty());
        }

        #[test]
        fn the_admin_page_lists_groups_and_acts_with_an_audit_trail() {
            let f = fixture();
            let page = page_of(&f.app, &f.admin, "/admin/groups");
            let body = String::from_utf8_lossy(&page.body).into_owned();
            for needle in [
                "Reds", "pes6", "alice", "bob", "dave", "Rename", "Disband", "Remove",
            ] {
                assert!(body.contains(needle), "{needle}: {body}");
            }
            let csrf = extract_csrf(&page);
            let bob = f.member.1.get().to_string();
            for (path, fields) in [
                (
                    "/admin/groups/rename",
                    vec![("group", "5"), ("name", "Blues")],
                ),
                (
                    "/admin/groups/remove",
                    vec![("group", "5"), ("user", bob.as_str())],
                ),
                ("/admin/groups/disband", vec![("group", "5")]),
            ] {
                let mut all = fields.clone();
                all.push(("csrf", &csrf));
                let mut r = form(path, &all);
                r.cookie = f.admin.clone();
                assert_eq!(f.app.route(&r).status, 302, "{path}");
            }
            let sent = f.sink.lock().unwrap().clone();
            let g = GroupId(5);
            assert_eq!(
                sent,
                vec![
                    Command::PanelGroup {
                        by: None,
                        group: g,
                        action: PanelGroupAction::Rename {
                            name: "Blues".into()
                        }
                    },
                    Command::PanelGroup {
                        by: None,
                        group: g,
                        action: PanelGroupAction::Kick { target: f.member.1 }
                    },
                    Command::PanelGroup {
                        by: None,
                        group: g,
                        action: PanelGroupAction::Disband
                    },
                ]
            );
            let log = f
                .app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .audit_log_recent(10)
                .unwrap();
            let actions: Vec<&str> = log.iter().map(|r| r.action.as_str()).collect();
            for a in ["group-rename", "group-remove-member", "group-disband"] {
                assert!(actions.contains(&a), "{a}: {actions:?}");
            }
        }

        #[test]
        fn the_admin_page_refuses_a_player_and_a_visitor() {
            let f = fixture();
            assert_eq!(page_of(&f.app, &f.leader.0, "/admin/groups").status, 403);
            assert_ne!(f.app.route(&get("/admin/groups")).status, 200);
            let csrf = extract_csrf(&page_of(&f.app, &f.leader.0, "/groups"));
            let mut r = form("/admin/groups/disband", &[("group", "5"), ("csrf", &csrf)]);
            r.cookie = f.leader.0.clone();
            assert_eq!(f.app.route(&r).status, 403);
            assert!(f.sink.lock().unwrap().is_empty());
        }

        #[test]
        fn the_admin_cannot_remove_the_leader_or_use_a_blank_name() {
            let f = fixture();
            let page = page_of(&f.app, &f.admin, "/admin/groups");
            let csrf = extract_csrf(&page);
            let alice = f.leader.1.get().to_string();
            for (path, fields) in [
                (
                    "/admin/groups/remove",
                    vec![("group", "5"), ("user", alice.as_str())],
                ),
                ("/admin/groups/rename", vec![("group", "5"), ("name", "  ")]),
                ("/admin/groups/disband", vec![("group", "99")]),
            ] {
                let mut all = fields.clone();
                all.push(("csrf", &csrf));
                let mut r = form(path, &all);
                r.cookie = f.admin.clone();
                assert!(matches!(f.app.route(&r).status, 400 | 404), "{path}");
            }
            assert!(f.sink.lock().unwrap().is_empty());
        }
    }

    // --- Clubs, friends and events ----------------------------------------

    mod clubs {
        use super::*;
        use pes_era_keyvalue::pes2013_ml::{Club, Player, CLUB_KEY};
        use pes_era_keyvalue::pes2017_myclub::{Card, Club17, Gen};
        use pes_era_keyvalue::pes2021_myclub_book::{Wallet, WALLET_KEY};
        use pes_era_keyvalue::player_settings::PlayerSettings;
        use pes_storage::Storage as _;

        struct Fixture {
            app: WebApp,
            admin: String,
            player: (String, UserId),
            other: String,
            settings: PlayerSettings,
            saved: std::sync::mpsc::Receiver<Vec<Event>>,
        }

        /// Account "pat" owns three profiles: 70 (PES 2013, a Master League
        /// club), 71 (PES 2020, a myClub club) and 72 (PES 2021, a wallet).
        fn fixture() -> Fixture {
            let (app, admin) = admin_app_with_storage();
            let player = register_and_login(&app, "pat", "patpass123");
            let other = register_and_login(&app, "quinn", "quinnpass1").0;
            let user = player.1;
            let mut events = Vec::new();
            for (id, name, title) in [
                (70, "patml", "pes2013"),
                (71, "patclub", "pes2020"),
                (72, "patwallet", "pes2021"),
            ] {
                events.push(Event::ProfileCreated {
                    profile: ProfileId(id),
                    user,
                    name: name.into(),
                    slot: (id - 70) as u8,
                });
                events.push(Event::ProfileTitled {
                    profile: ProfileId(id),
                    title: title.into(),
                });
            }
            app.storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(1, &events)
                .unwrap();
            let settings = PlayerSettings::default();
            let club = Club {
                name: "Harbour ML".into(),
                funds: 123_456,
                squad: vec![Player {
                    gameplayer_id: 901,
                    uniform_number: 9,
                    rating: 80,
                    games: 3,
                }],
                ..Default::default()
            };
            assert!(settings.save(70, CLUB_KEY, club.to_fields()));
            let gen = Gen::Pes2020;
            let club17 = Club17 {
                gen,
                cards: vec![Card {
                    gid: 555,
                    number: 10,
                    games: 4,
                    goals: 2,
                    assists: 1,
                }],
                coach: Some(7),
                gp: Some(4_000),
                com_matches: 2,
                com_wins: 1,
                com_losses: 1,
                ..Default::default()
            };
            assert!(settings.save(71, gen.cards_key(), club17.cards_fields()));
            assert!(settings.save(71, gen.record_key(), club17.record_fields()));
            assert!(settings.save(
                71,
                "pes2021.myclub.team",
                vec![("team_name".into(), "Dockers".into())]
            ));
            let wallet = Wallet {
                gp: 9_000,
                coins: 30,
                efp: 5,
                progress: "NORMAL".into(),
                next_card: 1,
                next_coach: 1,
                next_present: 1,
                ..Default::default()
            };
            assert!(settings.save(72, WALLET_KEY, wallet.to_fields()));
            assert!(settings.save(
                72,
                "pes2021.myclub.team",
                vec![("team_name".into(), "Wallet FC".into())]
            ));
            let (tx, saved) = std::sync::mpsc::channel();
            let (tx_async, mut rx_async) = mpsc::channel(16);
            std::thread::spawn(move || {
                while let Some(batch) = rx_async.blocking_recv() {
                    let _ = tx.send(batch);
                }
            });
            let mut app = app.with_clubs(crate::web_clubs::ClubsView {
                settings: settings.clone(),
                names: crate::web_clubs::ClubNames::default(),
            });
            app.events = Some(tx_async);
            Fixture {
                app,
                admin,
                player,
                other,
                settings,
                saved,
            }
        }

        fn page_of(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            let mut r = get_with_query(path, query);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn text(r: &HttpResponse) -> String {
            String::from_utf8_lossy(&r.body).into_owned()
        }

        fn post(app: &WebApp, cookie: &str, path: &str, fields: &[(&str, &str)]) -> HttpResponse {
            let csrf = extract_csrf(&page_of(app, cookie, "/account"));
            let mut all = fields.to_vec();
            all.push(("csrf", &csrf));
            let mut r = form(path, &all);
            r.cookie = cookie.into();
            app.route(&r)
        }

        #[test]
        fn a_player_sees_their_own_clubs_and_a_visitor_is_sent_to_log_in() {
            let f = fixture();
            let all = text(&page_of(&f.app, &f.player.0, "/club"));
            for needle in [
                "Harbour ML",
                "Funds",
                "123456",
                "Player 901",
                "Dockers",
                "GP",
                "4000",
                "Manager 7",
                "Wallet FC",
                "myClub Coins",
                "eFootball points",
            ] {
                assert!(all.contains(needle), "{needle}: {all}");
            }
            let only = text(&page_of(&f.app, &f.player.0, "/club?title=pes2020"));
            assert!(
                only.contains("Dockers") && !only.contains("Harbour ML"),
                "{only}"
            );
            let nobody = text(&page_of(&f.app, &f.other, "/club"));
            assert!(
                nobody.contains("No club yet") && !nobody.contains("Dockers"),
                "{nobody}"
            );
            let visitor = f.app.route(&get("/club"));
            assert_eq!(visitor.status, 302);
            assert_eq!(location(&visitor), "/login");
        }

        #[test]
        fn the_admin_pages_are_admin_only() {
            let f = fixture();
            for path in ["/admin/clubs", "/admin/clubs/70", "/admin/events"] {
                assert_eq!(page_of(&f.app, &f.admin, path).status, 200, "{path}");
                assert_eq!(page_of(&f.app, &f.player.0, path).status, 403, "{path}");
                assert_eq!(f.app.route(&get(path)).status, 302, "{path}");
            }
            let list = text(&page_of(&f.app, &f.admin, "/admin/clubs"));
            for needle in ["Harbour ML", "Dockers", "Wallet FC", "patml"] {
                assert!(list.contains(needle), "{needle}: {list}");
            }
            let wallet_only = text(&page_of(&f.app, &f.admin, "/admin/clubs?title=pes2021"));
            assert!(wallet_only.contains("Wallet FC") && !wallet_only.contains("Dockers"));
            let found = text(&page_of(&f.app, &f.admin, "/admin/clubs?q=dock"));
            assert!(found.contains("Dockers") && !found.contains("Harbour ML"));
            assert_eq!(page_of(&f.app, &f.admin, "/admin/clubs/999").status, 404);
        }

        #[test]
        fn a_balance_is_corrected_in_each_family_and_audited() {
            let f = fixture();
            for (profile, field, value) in [
                (70, "funds", "777"),
                (71, "gp", "1234"),
                (72, "coins", "99"),
            ] {
                let r = post(
                    &f.app,
                    &f.admin,
                    &format!("/admin/clubs/{profile}/balance"),
                    &[("field", field), ("value", value)],
                );
                assert_eq!(r.status, 302, "{profile}");
                let batch = f
                    .saved
                    .recv_timeout(std::time::Duration::from_secs(2))
                    .expect("stored");
                assert!(
                    matches!(&batch[0], Event::ProfileDataSaved { profile: p, .. } if p.0 == profile)
                );
            }
            let ml = Club::from_fields(&f.settings.get(70, CLUB_KEY).unwrap());
            assert_eq!(ml.funds, 777);
            assert_eq!(ml.squad.len(), 1, "the rest of the club is untouched");
            let c17 = Club17::load_for(Gen::Pes2020, &f.settings, 71);
            assert_eq!(
                (c17.gp, c17.cards.len(), c17.coach),
                (Some(1234), 1, Some(7))
            );
            let wallet = Wallet::from_fields(&f.settings.get(72, WALLET_KEY).unwrap());
            assert_eq!((wallet.gp, wallet.coins, wallet.efp), (9_000, 99, 5));
            let actions = audit_actions(&f.app);
            assert_eq!(
                actions.iter().filter(|a| *a == "club-balance").count(),
                3,
                "{actions:?}"
            );
            // A balance outside the range, or of a field the title lacks, is refused.
            for (path, field, value) in [
                ("/admin/clubs/70/balance", "funds", "-1"),
                ("/admin/clubs/70/balance", "funds", "abc"),
                ("/admin/clubs/70/balance", "coins", "5"),
                ("/admin/clubs/71/balance", "coins", "5"),
            ] {
                let r = post(
                    &f.app,
                    &f.admin,
                    path,
                    &[("field", field), ("value", value)],
                );
                assert_eq!(r.status, 400, "{path} {field} {value}");
            }
        }

        #[test]
        fn a_reset_empties_the_club_the_way_the_game_does() {
            let f = fixture();
            for profile in [70, 71, 72] {
                let r = post(
                    &f.app,
                    &f.admin,
                    &format!("/admin/clubs/{profile}/reset"),
                    &[],
                );
                assert_eq!(r.status, 302, "{profile}");
            }
            let ml = Club::from_fields(&f.settings.get(70, CLUB_KEY).unwrap());
            assert_eq!(ml.funds, pes_era_keyvalue::pes2013_ml::START_FUNDS);
            assert_eq!(
                ml.name, "Harbour ML",
                "a Master League reset keeps the name"
            );
            assert!(f
                .settings
                .get(71, "pes2020.myclub.cards")
                .unwrap()
                .is_empty());
            assert!(f
                .settings
                .get(71, "pes2021.myclub.team")
                .unwrap()
                .is_empty());
            assert_eq!(
                Wallet::from_fields(&f.settings.get(72, WALLET_KEY).unwrap()).gp,
                0
            );
            let list = text(&page_of(&f.app, &f.admin, "/admin/clubs"));
            assert!(
                !list.contains("Dockers") && !list.contains("Wallet FC"),
                "{list}"
            );
            let actions = audit_actions(&f.app);
            assert_eq!(
                actions.iter().filter(|a| *a == "club-reset").count(),
                3,
                "{actions:?}"
            );
        }

        #[test]
        fn club_changes_refuse_a_player_a_visitor_and_a_bad_token() {
            let f = fixture();
            let before = f.settings.get(70, CLUB_KEY);
            for path in ["/admin/clubs/70/balance", "/admin/clubs/70/reset"] {
                let player = post(
                    &f.app,
                    &f.player.0,
                    path,
                    &[("field", "funds"), ("value", "1")],
                );
                assert_eq!(player.status, 403, "{path}");
                let visitor = f
                    .app
                    .route(&form(path, &[("field", "funds"), ("value", "1")]));
                assert_eq!(visitor.status, 302, "{path}");
                let mut bad = form(
                    path,
                    &[("field", "funds"), ("value", "1"), ("csrf", "wrong")],
                );
                bad.cookie = f.admin.clone();
                assert_eq!(f.app.route(&bad).status, 403, "{path}");
            }
            assert_eq!(f.settings.get(70, CLUB_KEY), before);
            assert!(audit_actions(&f.app)
                .iter()
                .all(|a| !a.starts_with("club-")));
            assert!(f.saved.try_recv().is_err(), "nothing was stored");
        }

        #[test]
        fn friends_and_follows_show_read_only_on_the_players_page() {
            let f = fixture();
            let pat = f.player.1;
            let friend = register_and_login(&f.app, "robin", "robinpass1").1;
            let fan = register_and_login(&f.app, "sam", "sampass123").1;
            f.app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(
                    2,
                    &[
                        Event::FriendAdded { a: pat, b: friend },
                        Event::PlayerFollowed {
                            by: fan,
                            target: pat,
                        },
                    ],
                )
                .unwrap();
            let page = text(&page_of(&f.app, &f.player.0, "/friends"));
            assert!(
                page.contains("Friends") && page.contains("Followers"),
                "{page}"
            );
            assert!(!page.contains("action=\"/friends"), "read only: {page}");
            assert_eq!(f.app.route(&get("/friends")).status, 302);
            let none = text(&page_of(&f.app, &f.other, "/friends"));
            assert!(none.contains("No friends or follows yet"), "{none}");
        }

        /// A PES 2013 player is the World user `stable_id` of the Konami ID typed,
        /// with the profile stored under it.
        fn konami_profile(f: &Fixture, id: i32, konami_id: &str, name: &str) -> UserId {
            let user = UserId(pes_era_keyvalue::bridge::stable_id_for(konami_id));
            f.app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(
                    10 + id as u64,
                    &[
                        Event::ProfileCreated {
                            profile: ProfileId(id),
                            user,
                            name: name.into(),
                            slot: 0,
                        },
                        Event::ProfileTitled {
                            profile: ProfileId(id),
                            title: "pes2013".into(),
                        },
                    ],
                )
                .unwrap();
            user
        }

        #[test]
        fn a_master_league_squad_is_named_from_the_loaded_player_table() {
            let f = fixture();
            let user = f.player.1;
            f.app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(
                    300,
                    &[
                        Event::ProfileCreated {
                            profile: ProfileId(95),
                            user,
                            name: "pat12".into(),
                            slot: 3,
                        },
                        Event::ProfileTitled {
                            profile: ProfileId(95),
                            title: "pes2012".into(),
                        },
                    ],
                )
                .unwrap();
            let club = Club {
                name: "Named FC".into(),
                squad: vec![
                    Player {
                        gameplayer_id: 4242,
                        uniform_number: 9,
                        rating: 80,
                        games: 3,
                    },
                    Player {
                        gameplayer_id: 4243,
                        uniform_number: 10,
                        rating: 80,
                        games: 3,
                    },
                ],
                ..Default::default()
            };
            assert!(f.settings.save(95, CLUB_KEY, club.to_fields()));
            pes_era_keyvalue::ml_names::set_names(
                pes_proto::Title::Pes2012,
                [(4242, "TEST STRIKER".to_string())],
            );
            let page = text(&page_of(&f.app, &f.player.0, "/club?title=pes2012"));
            assert!(page.contains("TEST STRIKER"), "{page}");
            // An id the table lacks stays an id.
            assert!(page.contains("Player 4243"), "{page}");
        }

        #[test]
        fn a_pes_2014_master_league_squad_is_named_from_the_loaded_player_table() {
            let f = fixture();
            let user = f.player.1;
            f.app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(
                    310,
                    &[
                        Event::ProfileCreated {
                            profile: ProfileId(97),
                            user,
                            name: "pat14".into(),
                            slot: 4,
                        },
                        Event::ProfileTitled {
                            profile: ProfileId(97),
                            title: "pes2014".into(),
                        },
                    ],
                )
                .unwrap();
            let club = Club {
                name: "Fourteen FC".into(),
                squad: [(5151, 9), (5152, 10)]
                    .map(|(id, n)| Player {
                        gameplayer_id: id,
                        uniform_number: n,
                        rating: 80,
                        games: 3,
                    })
                    .to_vec(),
                ..Default::default()
            };
            assert!(f.settings.save(
                97,
                pes_era_keyvalue::pes2013_ml::PES2014_CLUB_KEY,
                club.to_fields()
            ));
            pes_era_keyvalue::ml_names::set_names(
                pes_proto::Title::Pes2014,
                [(5151, "FOURTEEN STRIKER".to_string())],
            );
            let page = text(&page_of(&f.app, &f.player.0, "/club?title=pes2014"));
            assert!(page.contains("FOURTEEN STRIKER"), "{page}");
            assert!(page.contains("Player 5152"), "{page}");
        }

        #[test]
        fn a_pes_2013_profile_keyed_by_its_konami_id_shows_under_the_account() {
            let f = fixture();
            let (cookie, _) = register_and_login(&f.app, "kon", "konpass123");
            let user = konami_profile(&f, 90, "kon", "konml");
            assert!(f.settings.save(
                90,
                CLUB_KEY,
                Club {
                    name: "Konami ML".into(),
                    funds: 777,
                    ..Default::default()
                }
                .to_fields()
            ));
            let friend = register_and_login(&f.app, "robin", "robinpass1").1;
            f.app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(200, &[Event::FriendAdded { a: user, b: friend }])
                .unwrap();
            let club = text(&page_of(&f.app, &cookie, "/club"));
            assert!(club.contains("Konami ML") && club.contains("777"), "{club}");
            let friends = text(&page_of(&f.app, &cookie, "/friends"));
            assert!(
                friends.contains("robin") && friends.contains("Konami ID"),
                "{friends}"
            );
            let dash = text(&page_of(&f.app, &cookie, "/dashboard"));
            assert!(dash.contains("konml"), "{dash}");
            // The same profile is on the account's admin page, and on nobody else's.
            let account = f
                .app
                .identity
                .lock()
                .unwrap()
                .account_by_username("kon")
                .unwrap()
                .unwrap()
                .id;
            let admin = text(&page_of(
                &f.app,
                &f.admin,
                &format!("/admin/accounts/{}", account.get()),
            ));
            assert!(admin.contains("konml"), "{admin}");
            let other = text(&page_of(&f.app, &f.other, "/club"));
            assert!(!other.contains("Konami ML"), "{other}");
        }

        #[test]
        fn two_usernames_that_share_a_hash_link_neither_profile() {
            // FNV-1a masked to 31 bits gives these two the same user id.
            let f = fixture();
            let (a, _) = register_and_login(&f.app, "u31992", "collidepass1");
            let (b, _) = register_and_login(&f.app, "u605430", "collidepass2");
            assert_eq!(
                pes_era_keyvalue::bridge::stable_id_for("u31992"),
                pes_era_keyvalue::bridge::stable_id_for("u605430")
            );
            konami_profile(&f, 91, "u31992", "shared");
            for cookie in [&a, &b] {
                let dash = text(&page_of(&f.app, cookie, "/dashboard"));
                assert!(!dash.contains("shared"), "{dash}");
            }
        }

        fn link(f: &Fixture, scheme: &str, user: i64, account: UserId) -> pes_identity::UserLink {
            f.app
                .identity
                .lock()
                .unwrap()
                .record_user_link(scheme, user, account)
                .unwrap()
        }

        #[test]
        fn another_capitalization_typed_in_game_shows_once_its_login_recorded_the_link() {
            let f = fixture();
            let (cookie, account) = register_and_login(&f.app, "kon", "konpass123");
            konami_profile(&f, 92, "KoN", "typed");
            let before = text(&page_of(&f.app, &cookie, "/dashboard"));
            assert!(!before.contains("typed"), "{before}");
            let id = i64::from(pes_era_keyvalue::bridge::stable_id_for("KoN"));
            assert_eq!(
                link(&f, "konami", id, account),
                pes_identity::UserLink::Recorded
            );
            assert_eq!(
                link(&f, "konami", id, account),
                pes_identity::UserLink::Already
            );
            let after = text(&page_of(&f.app, &cookie, "/dashboard"));
            assert!(after.contains("typed"), "{after}");
        }

        #[test]
        fn a_recorded_pes_2014_id_shows_under_its_account_only() {
            let f = fixture();
            let (cookie, account) = register_and_login(&f.app, "digest", "digestpass1");
            let pid = 0x1234_5678i64;
            f.app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(
                    400,
                    &[
                        Event::ProfileCreated {
                            profile: ProfileId(96),
                            user: UserId(pid as u32),
                            name: "digestml".into(),
                            slot: 0,
                        },
                        Event::ProfileTitled {
                            profile: ProfileId(96),
                            title: "pes2014".into(),
                        },
                    ],
                )
                .unwrap();
            link(&f, "pes2014", pid, account);
            assert!(text(&page_of(&f.app, &cookie, "/dashboard")).contains("digestml"));
            assert!(!text(&page_of(&f.app, &f.other, "/dashboard")).contains("digestml"));
        }

        #[test]
        fn an_id_linked_to_two_accounts_stays_with_the_first() {
            let f = fixture();
            let (a, first) = register_and_login(&f.app, "u31992", "collidepass1");
            let (b, second) = register_and_login(&f.app, "u605430", "collidepass2");
            let id = i64::from(pes_era_keyvalue::bridge::stable_id_for("u31992"));
            konami_profile(&f, 93, "u31992", "shared");
            assert_eq!(
                link(&f, "konami", id, first),
                pes_identity::UserLink::Recorded
            );
            assert_eq!(
                link(&f, "konami", id, second),
                pes_identity::UserLink::Conflict { owner: first }
            );
            assert!(text(&page_of(&f.app, &a, "/dashboard")).contains("shared"));
            assert!(!text(&page_of(&f.app, &b, "/dashboard")).contains("shared"));
        }

        #[test]
        fn an_admin_reads_an_accounts_friends_follows_and_blocks_and_nobody_else_can() {
            let f = fixture();
            let pat = f.player.1;
            let friend = register_and_login(&f.app, "robin", "robinpass1").1;
            let fan = register_and_login(&f.app, "sam", "sampass123").1;
            let foe = register_and_login(&f.app, "tess", "tesspass123").1;
            f.app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(
                    2,
                    &[
                        Event::FriendAdded { a: pat, b: friend },
                        Event::PlayerFollowed {
                            by: fan,
                            target: pat,
                        },
                        Event::PlayerBlocked {
                            by: pat,
                            target: foe,
                        },
                    ],
                )
                .unwrap();
            let path = format!("/admin/accounts/{}", pat.get());
            let page = text(&page_of(&f.app, &f.admin, &path));
            for needle in [
                "Friends, follows and blocks",
                "robin",
                "sam",
                "tess",
                "Followers",
            ] {
                assert!(page.contains(needle), "{needle}: {page}");
            }
            assert!(
                !page.contains("action=\"/friends"),
                "the cards carry no form: {page}"
            );
            // Another account's page does not carry pat's lists.
            let other = text(&page_of(
                &f.app,
                &f.admin,
                &format!("/admin/accounts/{}", fan.get()),
            ));
            assert!(!other.contains("tess"), "{other}");
            assert_eq!(page_of(&f.app, &f.player.0, &path).status, 403);
            let visitor = f.app.route(&get(&path));
            assert_eq!(visitor.status, 302);
            assert_eq!(location(&visitor), "/login");
            // A read changes nothing and, like every other view here, is not audited.
            assert!(audit_actions(&f.app).is_empty());
        }
    }
    mod divisions {
        use super::*;
        use pes_storage::Storage as _;

        struct Fixture {
            app: WebApp,
            sink: Arc<Mutex<Vec<Command>>>,
            admin: String,
            player: String,
        }

        /// Profile 80 plays PES 2021 (division 7, 4 season points), profile 81
        /// plays PES 6 (a stored record, division derived).
        fn fixture() -> Fixture {
            let (app, admin) = admin_app_with_storage();
            let sink = Arc::new(Mutex::new(Vec::new()));
            let app = app.with_group_sink(sink.clone());
            let player = register_and_login(&app, "pat", "patpass123");
            let mut events = Vec::new();
            for (id, name, title) in [(80, "kvplayer", "pes2021"), (81, "fixedplayer", "pes6")] {
                events.push(Event::ProfileCreated {
                    profile: ProfileId(id),
                    user: player.1,
                    name: name.into(),
                    slot: (id - 80) as u8,
                });
                events.push(Event::ProfileTitled {
                    profile: ProfileId(id),
                    title: title.into(),
                });
                let mut stats = pes_world::records::PlayerStats {
                    played: 3,
                    won: 2,
                    lost: 1,
                    ..Default::default()
                };
                stats.standing.division = 7;
                stats.standing.season_points = 4;
                events.push(Event::StatsRecounted {
                    profile: ProfileId(id),
                    stats: Box::new(stats),
                });
            }
            app.storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .apply(1, &events)
                .unwrap();
            Fixture {
                app,
                sink,
                admin,
                player: player.0,
            }
        }

        fn page_of(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            let mut r = get_with_query(path, query);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn text(r: &HttpResponse) -> String {
            String::from_utf8_lossy(&r.body).into_owned()
        }

        fn post(app: &WebApp, cookie: &str, fields: &[(&str, &str)]) -> HttpResponse {
            let csrf = extract_csrf(&page_of(app, cookie, "/account"));
            let mut all = fields.to_vec();
            all.push(("csrf", &csrf));
            let mut r = form("/admin/divisions/set", &all);
            r.cookie = cookie.into();
            app.route(&r)
        }

        #[test]
        fn the_page_lists_each_title_and_is_admin_only() {
            let f = fixture();
            let all = text(&page_of(&f.app, &f.admin, "/admin/divisions"));
            for needle in [
                "kvplayer",
                "fixedplayer",
                "name=\"division\"",
                "Derived from the record",
            ] {
                assert!(all.contains(needle), "{needle}: {all}");
            }
            let one = text(&page_of(&f.app, &f.admin, "/admin/divisions?title=pes2021"));
            assert!(
                one.contains("kvplayer") && !one.contains("fixedplayer"),
                "{one}"
            );
            assert_eq!(page_of(&f.app, &f.player, "/admin/divisions").status, 403);
            let visitor = f.app.route(&get("/admin/divisions"));
            assert_eq!(visitor.status, 302);
            assert_eq!(location(&visitor), "/login");
        }

        #[test]
        fn an_admin_moves_a_profile_and_it_is_sent_to_the_world_and_audited() {
            let f = fixture();
            let r = post(
                &f.app,
                &f.admin,
                &[("profile", "80"), ("division", "2"), ("season_points", "9")],
            );
            assert_eq!(r.status, 302, "{}", text(&r));
            let sent = f.sink.lock().unwrap().clone();
            assert!(
                matches!(
                    sent.as_slice(),
                    [Command::AdminSetStanding {
                        profile: ProfileId(80),
                        division: Some(2),
                        season_points: Some(9),
                        ladder: None,
                    }]
                ),
                "{sent:?}"
            );
            assert_eq!(audit_actions(&f.app), ["division-set"]);
            let row = f
                .app
                .storage
                .as_ref()
                .unwrap()
                .lock()
                .unwrap()
                .audit_log_recent(1)
                .unwrap()
                .remove(0);
            assert_eq!(row.target, "profile 80");
            assert!(
                row.detail.contains("division 7 -> 2")
                    && row.detail.contains("season points 4 -> 9"),
                "{}",
                row.detail
            );
        }

        #[test]
        fn a_value_outside_the_rules_or_a_derived_division_changes_nothing() {
            let f = fixture();
            for fields in [
                vec![("profile", "80"), ("division", "0")],
                vec![("profile", "80"), ("division", "13")],
                vec![("profile", "80"), ("season_points", "51")],
                vec![("profile", "80")],
                // PES 6 under the default points rule has no stored division.
                vec![("profile", "81"), ("ladder", "500")],
            ] {
                assert_eq!(post(&f.app, &f.admin, &fields).status, 400, "{fields:?}");
            }
            assert_eq!(
                post(&f.app, &f.admin, &[("profile", "999"), ("division", "2")]).status,
                404
            );
            assert!(f.sink.lock().unwrap().is_empty());
            assert!(audit_actions(&f.app).is_empty());
        }

        #[test]
        fn a_player_a_visitor_and_a_bad_token_cannot_change_a_division() {
            let f = fixture();
            let fields = [("profile", "80"), ("division", "2")];
            assert_eq!(post(&f.app, &f.player, &fields).status, 403);
            assert_eq!(
                f.app.route(&form("/admin/divisions/set", &fields)).status,
                302
            );
            let mut bad = form(
                "/admin/divisions/set",
                &[("profile", "80"), ("division", "2"), ("csrf", "wrong")],
            );
            bad.cookie = f.admin.clone();
            assert_eq!(f.app.route(&bad).status, 403);
            assert!(f.sink.lock().unwrap().is_empty());
            assert!(audit_actions(&f.app).is_empty());
        }
    }
    mod myclub_tuning {
        use super::*;
        use pes_era_keyvalue::pes2021_myclub_book::{Economy, SharedEconomy};
        use pes_era_keyvalue::pes2021_myclub_catalogue::{test_database, Catalogue};
        use pes_era_keyvalue::pes2021_myclub_config::{
            AgentConfig, MyclubConfig, PoolConfig, PresentConfig, ProductConfig, Rates,
        };

        struct Fixture {
            app: WebApp,
            econ: SharedEconomy,
            admin: String,
            player: String,
            saved: std::sync::mpsc::Receiver<Vec<Event>>,
        }

        fn fixture() -> Fixture {
            let (app, admin) = admin_app_with_storage();
            let player = register_and_login(&app, "pat", "patpass123").0;
            let mut c = MyclubConfig {
                enabled: true,
                ..Default::default()
            };
            c.pools.push(PoolConfig {
                name: "all".into(),
                ..Default::default()
            });
            c.agents.push(AgentConfig {
                id: 1,
                name: "Harbour Agent".into(),
                kind: "SA_SINGLE".into(),
                pool: "all".into(),
                gp: 10_000,
                coins: 100,
                draws: 2,
                rates: Rates {
                    bronze: 1,
                    ..Default::default()
                },
                ..Default::default()
            });
            c.store.push(ProductConfig {
                product_id: 5,
                name: "Dock Striker".into(),
                price: 100,
                present: PresentConfig {
                    present_type: "PLAYER".into(),
                    entity_id: 104_002,
                    level: 5,
                    ..Default::default()
                },
                ..Default::default()
            });
            let catalogue = Catalogue::build(c, &test_database(4, 22), None).expect("builds");
            let econ = SharedEconomy(Arc::new(Economy::with_seed(catalogue, 7)));
            let (tx, saved) = std::sync::mpsc::channel();
            let (tx_async, mut rx_async) = mpsc::channel(16);
            std::thread::spawn(move || {
                while let Some(batch) = rx_async.blocking_recv() {
                    let _ = tx.send(batch);
                }
            });
            let mut app = app.with_clubs(crate::web_clubs::ClubsView {
                settings: pes_era_keyvalue::player_settings::PlayerSettings::default(),
                names: crate::web_clubs::ClubNames::new(&Default::default(), Some(econ.clone())),
            });
            app.events = Some(tx_async);
            Fixture {
                app,
                econ,
                admin,
                player,
                saved,
            }
        }

        fn page_of(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            let mut r = get_with_query(path, query);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn text(r: &HttpResponse) -> String {
            String::from_utf8_lossy(&r.body).into_owned()
        }

        fn post(app: &WebApp, cookie: &str, path: &str, fields: &[(&str, &str)]) -> HttpResponse {
            let csrf = extract_csrf(&page_of(app, cookie, "/account"));
            let mut all = fields.to_vec();
            all.push(("csrf", &csrf));
            let mut r = form(path, &all);
            r.cookie = cookie.into();
            app.route(&r)
        }

        /// The agent form as the page fills it, with `changes` over it.
        fn agent_form<'a>(changes: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
            let mut v = vec![
                ("id", "1"),
                ("action", "save"),
                ("gp", "10000"),
                ("coins", "100"),
                ("draws", "2"),
                ("limit", "0"),
                ("rate_white", "0"),
                ("rate_bronze", "1"),
                ("rate_silver", "0"),
                ("rate_gold", "0"),
                ("rate_black", "0"),
                ("opens", ""),
                ("closes", ""),
            ];
            for (k, val) in changes {
                v.retain(|(name, _)| name != k);
                v.push((k, val));
            }
            v
        }

        #[test]
        fn the_page_lists_agents_and_products_and_is_admin_only() {
            let f = fixture();
            let all = text(&page_of(&f.app, &f.admin, "/admin/myclub"));
            for needle in ["Harbour Agent", "Dock Striker", "Configured", "name=\"gp\""] {
                assert!(all.contains(needle), "{needle}: {all}");
            }
            assert_eq!(page_of(&f.app, &f.player, "/admin/myclub").status, 403);
            let visitor = f.app.route(&get("/admin/myclub"));
            assert_eq!(visitor.status, 302);
            assert_eq!(location(&visitor), "/login");
        }

        #[test]
        fn an_admin_tunes_an_agent_and_a_product_keeps_it_and_clears_it() {
            let f = fixture();
            let r = post(
                &f.app,
                &f.admin,
                "/admin/myclub/agent",
                &agent_form(&[
                    ("gp", "2500"),
                    ("draws", "3"),
                    ("closes", "2099-01-01 00:00"),
                ]),
            );
            assert_eq!(r.status, 302, "{}", text(&r));
            let agent = f.econ.agent(1).unwrap();
            assert_eq!((agent.gp, agent.draws, agent.coins), (2_500, 3, 100));
            assert_eq!(agent.closes, Some(4_070_908_800));
            let kept = f
                .saved
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            assert!(
                matches!(
                    kept.as_slice(),
                    [Event::SettingSaved { key, value }]
                        if key == "myclub_tuning" && value.contains("2500")
                ),
                "{kept:?}"
            );
            let page = text(&page_of(&f.app, &f.admin, "/admin/myclub"));
            assert!(
                page.contains("Tuned") && page.contains("value=\"2500\""),
                "{page}"
            );

            let r = post(
                &f.app,
                &f.admin,
                "/admin/myclub/product",
                &[
                    ("id", "5"),
                    ("action", "save"),
                    ("price", "40"),
                    ("limit", "1"),
                    ("opens", ""),
                    ("closes", ""),
                    ("off", "1"),
                ],
            );
            assert_eq!(r.status, 302, "{}", text(&r));
            let products = f.econ.products();
            assert_eq!((products[0].price, products[0].limit), (40, 1));
            assert_eq!(products[0].closes.map(|m| m.0), Some(i64::MIN));

            // Clearing returns the configured values.
            let r = post(
                &f.app,
                &f.admin,
                "/admin/myclub/agent",
                &[("id", "1"), ("action", "clear")],
            );
            assert_eq!(r.status, 302);
            let agent = f.econ.agent(1).unwrap();
            assert_eq!((agent.gp, agent.draws, agent.closes), (10_000, 2, None));
            assert!(f.econ.tuning().agents.is_empty());
            let actions = audit_actions(&f.app);
            assert_eq!(
                actions,
                ["myclub-agent", "myclub-product", "myclub-agent"]
                    .iter()
                    .rev()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
            );
        }

        #[test]
        fn an_admin_defines_a_store_product_and_removes_it() {
            let f = fixture();
            let define = |changes: &[(&str, &str)]| {
                let mut v = vec![
                    ("action", "add"),
                    ("id", "8"),
                    ("name", "Harbour Winger"),
                    ("price", "250"),
                    ("limit", "2"),
                    ("present_type", "PLAYER"),
                    ("entity_id", "104002"),
                    ("count", "1"),
                    ("level", "3"),
                    ("item_type", ""),
                    ("opens", ""),
                    ("closes", ""),
                ];
                for (k, val) in changes {
                    v.retain(|(name, _)| name != k);
                    v.push((k, val));
                }
                post(&f.app, &f.admin, "/admin/myclub/new-product", &v)
            };
            let r = define(&[]);
            assert_eq!(r.status, 302, "{}", text(&r));
            let products = f.econ.products();
            assert_eq!(products.len(), 2);
            assert_eq!(
                (products[1].product_id, products[1].price, products[1].limit),
                (8, 250, 2)
            );
            let kept = f
                .saved
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
            assert!(
                kept.iter().any(|e| matches!(
                    e,
                    Event::SettingSaved { key, value }
                        if key == "myclub_tuning" && value.contains("Harbour Winger")
                )),
                "{kept:?}"
            );
            let page = text(&page_of(&f.app, &f.admin, "/admin/myclub"));
            assert!(
                page.contains("Harbour Winger") && page.contains("Defined"),
                "{page}"
            );

            // A defined product takes the same tuning as a configured one.
            let r = post(
                &f.app,
                &f.admin,
                "/admin/myclub/product",
                &[
                    ("id", "8"),
                    ("action", "save"),
                    ("price", "300"),
                    ("limit", "2"),
                    ("opens", ""),
                    ("closes", ""),
                ],
            );
            assert_eq!(r.status, 302, "{}", text(&r));
            assert_eq!(f.econ.products()[1].price, 300);

            // Refused: a configured id, a bad player, a bad type, no name.
            for changes in [
                vec![("id", "5")],
                vec![("entity_id", "1")],
                vec![("present_type", "GP")],
                vec![("name", "")],
                vec![("price", "0")],
            ] {
                assert_eq!(define(&changes).status, 400, "{changes:?}");
            }
            assert_eq!(f.econ.products().len(), 2);

            let r = post(
                &f.app,
                &f.admin,
                "/admin/myclub/new-product",
                &[("action", "remove"), ("id", "8")],
            );
            assert_eq!(r.status, 302, "{}", text(&r));
            assert_eq!(f.econ.products().len(), 1);
            let r = post(
                &f.app,
                &f.admin,
                "/admin/myclub/new-product",
                &[("action", "remove"), ("id", "5")],
            );
            assert_eq!(r.status, 404, "a configured product stays");
            assert_eq!(
                post(
                    &f.app,
                    &f.player,
                    "/admin/myclub/new-product",
                    &[("action", "remove"), ("id", "8")]
                )
                .status,
                403
            );
        }

        #[test]
        fn a_value_the_catalogue_cannot_hold_changes_nothing() {
            let f = fixture();
            for changes in [
                vec![("draws", "11")],
                vec![("gp", "-1")],
                vec![("gp", "abc")],
                vec![("closes", "tomorrow")],
                // A rate on a rarity the pool has no players in, and nothing else.
                vec![("rate_bronze", "0"), ("rate_gold", "5")],
                // Closes before it opens.
                vec![
                    ("opens", "2030-01-01 00:00"),
                    ("closes", "2029-01-01 00:00"),
                ],
            ] {
                let r = post(
                    &f.app,
                    &f.admin,
                    "/admin/myclub/agent",
                    &agent_form(&changes),
                );
                assert_eq!(r.status, 400, "{changes:?}: {}", text(&r));
            }
            for (path, id) in [("/admin/myclub/agent", "9"), ("/admin/myclub/product", "9")] {
                let r = post(&f.app, &f.admin, path, &[("id", id), ("action", "clear")]);
                assert_eq!(r.status, 404, "{path}");
            }
            assert!(f.econ.tuning().agents.is_empty());
            assert!(f.econ.tuning().products.is_empty());
            assert!(f.saved.try_recv().is_err(), "nothing was stored");
            assert!(audit_actions(&f.app).iter().all(|a| a != "myclub-agent"));
        }

        #[test]
        fn a_player_a_visitor_and_a_bad_token_cannot_tune_the_catalogue() {
            let f = fixture();
            let fields = agent_form(&[("gp", "1")]);
            assert_eq!(
                post(&f.app, &f.player, "/admin/myclub/agent", &fields).status,
                403
            );
            assert_eq!(
                f.app.route(&form("/admin/myclub/agent", &fields)).status,
                302
            );
            let mut bad_fields = fields.clone();
            bad_fields.push(("csrf", "wrong"));
            let mut bad = form("/admin/myclub/agent", &bad_fields);
            bad.cookie = f.admin.clone();
            assert_eq!(f.app.route(&bad).status, 403);
            assert_eq!(f.econ.agent(1).unwrap().gp, 10_000);
            assert!(audit_actions(&f.app).is_empty());
            assert!(f.saved.try_recv().is_err());
        }
    }
    mod card_agent_tuning {
        use super::*;
        use pes_era_keyvalue::pes2017_myclub::{CardSource, Gen};
        use pes_era_keyvalue::pes2017_myclub_tuning::{CardTuning, SETTING_KEY};
        use pes_era_keyvalue::pes2021_myclub_config::CardAgent;

        struct Fixture {
            app: WebApp,
            admin: String,
            player: String,
            tunings: Vec<(Title, CardTuning)>,
            saved: std::sync::mpsc::Receiver<Vec<Event>>,
        }

        fn fixture() -> Fixture {
            let (app, admin) = admin_app_with_storage();
            let player = register_and_login(&app, "pat", "patpass123").0;
            let mut cards = std::collections::HashMap::new();
            for gen in [Gen::Pes2017, Gen::Pes2019] {
                let source = CardSource::lazy(gen, || Err("not loaded in this test".into()));
                source.tuning().configure(&[CardAgent {
                    id: 1,
                    name: "Harbour Agent".into(),
                    gp: 5_000,
                    draws: 1,
                }]);
                cards.insert(gen.title(), source);
            }
            let tunings = cards
                .iter()
                .map(|(t, s)| (*t, s.tuning().clone()))
                .collect();
            let (tx, saved) = std::sync::mpsc::channel();
            let (tx_async, mut rx_async) = mpsc::channel(16);
            std::thread::spawn(move || {
                while let Some(batch) = rx_async.blocking_recv() {
                    let _ = tx.send(batch);
                }
            });
            let mut app = app.with_clubs(crate::web_clubs::ClubsView {
                settings: pes_era_keyvalue::player_settings::PlayerSettings::default(),
                names: crate::web_clubs::ClubNames::new(&cards, None),
            });
            app.events = Some(tx_async);
            Fixture {
                app,
                admin,
                player,
                tunings,
                saved,
            }
        }

        fn tuning_of(f: &Fixture, title: Title) -> &CardTuning {
            &f.tunings.iter().find(|(t, _)| *t == title).unwrap().1
        }

        fn page_of(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
            let mut r = get(path);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn text(r: &HttpResponse) -> String {
            String::from_utf8_lossy(&r.body).into_owned()
        }

        fn post(app: &WebApp, cookie: &str, fields: &[(&str, &str)]) -> HttpResponse {
            let csrf = extract_csrf(&page_of(app, cookie, "/account"));
            let mut all = fields.to_vec();
            all.push(("csrf", &csrf));
            let mut r = form("/admin/myclub/card-agent", &all);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn agent_form<'a>(
            title: &'a str,
            changes: &[(&'a str, &'a str)],
        ) -> Vec<(&'a str, &'a str)> {
            let mut v = vec![
                ("title", title),
                ("id", "1"),
                ("action", "save"),
                ("gp", "5000"),
                ("draws", "1"),
                ("opens", ""),
                ("closes", ""),
            ];
            for (k, val) in changes {
                v.retain(|(name, _)| name != k);
                v.push((k, val));
            }
            v
        }

        #[test]
        fn the_page_lists_each_titles_agents_and_is_admin_only() {
            let f = fixture();
            let all = text(&page_of(&f.app, &f.admin, "/admin/myclub"));
            for needle in [
                "Harbour Agent",
                "card agents",
                "action=\"/admin/myclub/card-agent\"",
                "value=\"pes2017\"",
                "value=\"pes2019\"",
            ] {
                assert!(all.contains(needle), "{needle}: {all}");
            }
            assert_eq!(page_of(&f.app, &f.player, "/admin/myclub").status, 403);
        }

        #[test]
        fn an_admin_tunes_one_titles_agent_keeps_it_and_clears_it() {
            let f = fixture();
            let r = post(
                &f.app,
                &f.admin,
                &agent_form(
                    "pes2019",
                    &[
                        ("gp", "1234"),
                        ("draws", "4"),
                        ("closes", "2099-01-01 00:00"),
                    ],
                ),
            );
            assert_eq!(r.status, 302, "{}", text(&r));
            let agent = CardAgent {
                id: 1,
                name: "Harbour Agent".into(),
                gp: 5_000,
                draws: 1,
            };
            let offer = tuning_of(&f, Title::Pes2019).offer(&agent, 1).unwrap();
            assert_eq!((offer.agent.gp, offer.agent.draws), (1_234, 4));
            assert_eq!(offer.closes, Some(4_070_908_800));
            // The other title is untouched.
            assert_eq!(
                tuning_of(&f, Title::Pes2017)
                    .offer(&agent, 1)
                    .unwrap()
                    .agent
                    .gp,
                5_000
            );
            let kept = f
                .saved
                .recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            assert!(
                matches!(
                    kept.as_slice(),
                    [Event::SettingSaved { key, value }]
                        if key == SETTING_KEY && value.contains("1234") && value.contains("pes2019")
                ),
                "{kept:?}"
            );
            let page = text(&page_of(&f.app, &f.admin, "/admin/myclub"));
            assert!(
                page.contains("Tuned") && page.contains("value=\"1234\""),
                "{page}"
            );

            let r = post(
                &f.app,
                &f.admin,
                &agent_form("pes2019", &[("gp", "1234"), ("off", "1")]),
            );
            assert_eq!(r.status, 302);
            assert!(tuning_of(&f, Title::Pes2019).offer(&agent, 1).is_none());
            assert!(text(&page_of(&f.app, &f.admin, "/admin/myclub")).contains(">Off<"));

            let r = post(
                &f.app,
                &f.admin,
                &[("title", "pes2019"), ("id", "1"), ("action", "clear")],
            );
            assert_eq!(r.status, 302);
            assert!(tuning_of(&f, Title::Pes2019).set().is_empty());
            assert_eq!(
                audit_actions(&f.app),
                ["myclub-card-agent"; 3].map(String::from).to_vec()
            );
        }

        #[test]
        fn a_stored_set_is_put_back_and_one_that_does_not_fit_is_not() {
            let f = fixture();
            let cards: crate::myclub::CardCatalogues = {
                let mut m = std::collections::HashMap::new();
                for (t, tuning) in &f.tunings {
                    let source = CardSource::lazy(Gen::from_title(*t).unwrap(), || Err("x".into()));
                    source.tuning().configure(&tuning.configured());
                    m.insert(*t, source);
                }
                m
            };
            crate::web_myclub::restore_card_agents(
                &cards,
                r#"{"pes2019":{"1":{"gp":321}},"pes2017":{"9":{"gp":1}},"pes2014":{"1":{"off":true}}}"#,
            );
            assert_eq!(cards[&Title::Pes2019].tuning().set()[&1].gp, Some(321));
            assert!(cards[&Title::Pes2017].tuning().set().is_empty());
            crate::web_myclub::restore_card_agents(&cards, "garbage");
            assert_eq!(cards[&Title::Pes2019].tuning().set()[&1].gp, Some(321));
        }

        #[test]
        fn a_value_the_agent_cannot_hold_changes_nothing_and_only_an_admin_may_try() {
            let f = fixture();
            for changes in [
                vec![("draws", "11")],
                vec![("gp", "-1")],
                vec![("gp", "abc")],
                vec![("closes", "tomorrow")],
                vec![
                    ("opens", "2030-01-01 00:00"),
                    ("closes", "2029-01-01 00:00"),
                ],
            ] {
                let r = post(&f.app, &f.admin, &agent_form("pes2019", &changes));
                assert_eq!(r.status, 400, "{changes:?}: {}", text(&r));
            }
            for fields in [agent_form("pes2012", &[]), {
                let mut v = agent_form("pes2019", &[]);
                v.retain(|(k, _)| *k != "id");
                v.push(("id", "9"));
                v
            }] {
                assert_eq!(post(&f.app, &f.admin, &fields).status, 404);
            }
            assert!(tuning_of(&f, Title::Pes2019).set().is_empty());
            assert!(f.saved.try_recv().is_err(), "nothing was stored");
            assert!(audit_actions(&f.app).is_empty());

            let fields = agent_form("pes2019", &[("gp", "1")]);
            assert_eq!(post(&f.app, &f.player, &fields).status, 403);
            assert_eq!(
                f.app
                    .route(&form("/admin/myclub/card-agent", &fields))
                    .status,
                302
            );
            let mut bad_fields = fields.clone();
            bad_fields.push(("csrf", "wrong"));
            let mut bad = form("/admin/myclub/card-agent", &bad_fields);
            bad.cookie = f.admin.clone();
            assert_eq!(f.app.route(&bad).status, 403);
            assert!(tuning_of(&f, Title::Pes2019).set().is_empty());
        }
    }
    mod pes6_cups {
        use super::*;
        use crate::web_pes6_cups::{Pes6CupsAdmin, Pes6CupsConfig, SETTING_KEY};
        use pes_era_fixedbinary::pes6_compe::{self as compe, SharedCups};

        struct Fixture {
            app: WebApp,
            admin: String,
            player: String,
            shared: SharedCups,
            handle: Pes6CupsAdmin,
            saved: std::sync::mpsc::Receiver<Vec<Event>>,
        }

        fn fixture() -> Fixture {
            let (app, admin) = admin_app_with_storage();
            let player = register_and_login(&app, "pat", "patpass123").0;
            let shared = SharedCups::default();
            let handle = Pes6CupsAdmin::new(
                shared.clone(),
                Pes6CupsConfig::from_config(&Config::default()),
            );
            let (tx, saved) = std::sync::mpsc::channel();
            let (tx_async, mut rx_async) = mpsc::channel(16);
            std::thread::spawn(move || {
                while let Some(batch) = rx_async.blocking_recv() {
                    let _ = tx.send(batch);
                }
            });
            let mut app = app.with_pes6_cups_admin(handle.clone());
            app.events = Some(tx_async);
            Fixture {
                app,
                admin,
                player,
                shared,
                handle,
                saved,
            }
        }

        fn page_of(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            let mut r = get_with_query(path, query);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn text(r: &HttpResponse) -> String {
            String::from_utf8_lossy(&r.body).into_owned()
        }

        fn post(f: &Fixture, cookie: &str, path: &str, fields: &[(&str, &str)]) -> HttpResponse {
            let csrf = extract_csrf(&page_of(&f.app, cookie, "/account"));
            let mut all = fields.to_vec();
            all.push(("csrf", &csrf));
            let mut r = form(path, &all);
            r.cookie = cookie.into();
            f.app.route(&r)
        }

        fn cup_fields<'a>(id: &'a str, name: &'a str) -> Vec<(&'a str, &'a str)> {
            vec![
                ("id", id),
                ("name", name),
                ("capacity", "4"),
                ("team_mode", "clubs"),
                ("match_minutes", "10"),
                ("open", "on"),
                ("entry_from", ""),
                ("entry_until", ""),
                ("match_from", ""),
                ("match_until", ""),
            ]
        }

        fn save(
            f: &Fixture,
            cookie: &str,
            fields: &[(&str, &str)],
            original: &str,
        ) -> HttpResponse {
            let mut all = fields.to_vec();
            all.push(("original", original));
            post(f, cookie, "/admin/pes6-cups/save", &all)
        }

        fn live_ids(f: &Fixture) -> Vec<u32> {
            f.shared.current().iter().map(|c| c.compe).collect()
        }

        fn setting_saves(f: &Fixture) -> usize {
            let mut n = 0;
            while let Ok(batch) = f.saved.recv_timeout(std::time::Duration::from_millis(200)) {
                n += batch
                    .iter()
                    .filter(|e| matches!(e, Event::SettingSaved { key, .. } if key == SETTING_KEY))
                    .count();
            }
            n
        }

        #[test]
        fn an_admin_creates_edits_closes_opens_and_deletes_a_cup() {
            let f = fixture();
            assert_eq!(live_ids(&f), vec![601, 602, 603, 604, 605]);

            let created = save(&f, &f.admin, &cup_fields("606", "Friday Cup"), "");
            assert_eq!(created.status, 302);
            assert_eq!(location(&created), "/admin/cups?done=create#in-game");
            let cup = f.shared.get(606).expect("live at once");
            assert_eq!((cup.name.as_str(), cup.capacity), ("Friday Cup", 4));
            assert_eq!(cup.match_minutes, Some(10));
            assert!(text(&page_of(&f.app, &f.admin, "/admin/cups")).contains("Friday Cup"));

            let mut edit = cup_fields("606", "Saturday Cup");
            edit.retain(|(k, _)| *k != "entry_until" && *k != "capacity");
            edit.push(("entry_until", "2046-01-01 00:00"));
            edit.push(("capacity", "8"));
            let edited = save(&f, &f.admin, &edit, "606");
            assert_eq!(location(&edited), "/admin/cups?done=edit#in-game");
            let cup = f.shared.get(606).unwrap();
            assert_eq!((cup.name.as_str(), cup.capacity), ("Saturday Cup", 8));
            assert_eq!(
                cup.entry_until,
                pes_era_keyvalue::moment::parse_utc("2046-01-01 00:00")
            );

            let closed = post(&f, &f.admin, "/admin/pes6-cups/close", &[("id", "606")]);
            assert_eq!(location(&closed), "/admin/cups?done=close#in-game");
            assert!(!f.shared.get(606).unwrap().open);
            assert!(!f.shared.get(606).unwrap().entry_open(1_800_000_000));
            let opened = post(&f, &f.admin, "/admin/pes6-cups/open", &[("id", "606")]);
            assert_eq!(location(&opened), "/admin/cups?done=open#in-game");
            assert!(f.shared.get(606).unwrap().open);

            let gone = post(&f, &f.admin, "/admin/pes6-cups/delete", &[("id", "606")]);
            assert_eq!(location(&gone), "/admin/cups?done=delete#in-game");
            assert_eq!(live_ids(&f), vec![601, 602, 603, 604, 605]);
            assert_eq!(f.handle.current().cups.len(), 5);

            assert_eq!(setting_saves(&f), 5, "every change is stored");
            let mut actions = audit_actions(&f.app);
            actions.sort();
            assert_eq!(
                actions,
                [
                    "pes6-cup-close",
                    "pes6-cup-create",
                    "pes6-cup-delete",
                    "pes6-cup-edit",
                    "pes6-cup-open"
                ]
            );
        }

        #[test]
        fn the_old_cups_address_redirects_to_the_in_game_section_and_the_page_holds_both() {
            let f = fixture();
            let old = page_of(&f.app, &f.admin, "/admin/pes6-cups");
            assert_eq!(old.status, 302);
            assert_eq!(location(&old), "/admin/cups#in-game");
            let page = text(&page_of(&f.app, &f.admin, "/admin/cups"));
            let in_game = page.find("id=\"in-game\"").expect("in-game section");
            let panel = page.find("id=\"panel\"").expect("panel section");
            assert!(in_game < panel, "in-game cups come first");
            for want in [
                "In-game Competition cups",
                "Panel-run knockout cups",
                "New in-game cup",
                "Open a knockout cup",
                "/admin/pes6-cups/edit",
                "/admin/cups/create",
            ] {
                assert!(page.contains(want), "{want}");
            }
            assert!(text(&page_of(&f.app, &f.admin, "/admin/pes6-cups/edit"))
                .contains("/admin/cups#in-game"));
        }

        #[test]
        fn a_player_is_refused_a_visitor_sent_to_log_in_and_a_bad_token_changes_nothing() {
            let f = fixture();
            let fields = cup_fields("606", "Nope");
            let routes: [(&str, Vec<(&str, &str)>); 4] = [
                ("/admin/pes6-cups/save", fields.clone()),
                ("/admin/pes6-cups/close", vec![("id", "601")]),
                ("/admin/pes6-cups/open", vec![("id", "601")]),
                ("/admin/pes6-cups/delete", vec![("id", "601")]),
            ];
            for (path, body) in &routes {
                assert_eq!(post(&f, &f.player, path, body).status, 403, "{path}");
                let visitor = f.app.route(&form(path, body));
                assert_eq!(visitor.status, 302, "{path}");
                assert_eq!(location(&visitor), "/login");
                let mut wrong = body.clone();
                wrong.push(("csrf", "wrong"));
                let mut bad = form(path, &wrong);
                bad.cookie = f.admin.clone();
                assert_eq!(f.app.route(&bad).status, 403, "{path}: bad token");
            }
            for path in ["/admin/pes6-cups", "/admin/pes6-cups/edit"] {
                assert_eq!(page_of(&f.app, &f.player, path).status, 403, "{path}");
                assert_eq!(page_of(&f.app, "", path).status, 302, "{path}");
            }
            assert_eq!(live_ids(&f), vec![601, 602, 603, 604, 605]);
            assert!(f.shared.get(601).unwrap().open);
            assert_eq!(setting_saves(&f), 0);
            assert!(audit_actions(&f.app).is_empty());
        }

        #[test]
        fn a_rejected_cup_re_renders_the_form_and_leaves_the_live_set_alone() {
            let f = fixture();
            let before = f.handle.current();
            let mut cases: Vec<(Vec<(&str, &str)>, &str)> = Vec::new();
            cases.push((cup_fields("700", "Out of range"), "unique, from 601 to 699"));
            cases.push((cup_fields("601", "Taken"), "unique, from 601 to 699"));
            cases.push((cup_fields("606", "  "), "name"));
            let mut odd = cup_fields("606", "Odd");
            odd.retain(|(k, _)| *k != "capacity");
            odd.push(("capacity", "3"));
            cases.push((odd, "2, 4, 8 or 16"));
            let mut minutes = cup_fields("606", "Slow");
            minutes.retain(|(k, _)| *k != "match_minutes");
            minutes.push(("match_minutes", "7"));
            cases.push((minutes, "match time 7"));
            let mut backwards = cup_fields("606", "Backwards");
            backwards.retain(|(k, _)| !k.starts_with("match_"));
            backwards.push(("match_minutes", "5"));
            backwards.push(("match_from", "2030-01-02 00:00"));
            backwards.push(("match_until", "2030-01-01 00:00"));
            cases.push((backwards, "match window ends before it starts"));
            let mut typo = cup_fields("606", "Typo");
            typo.retain(|(k, _)| *k != "entry_from");
            typo.push(("entry_from", "next week"));
            cases.push((typo, "Entry opens"));
            for (fields, expect) in &cases {
                let r = save(&f, &f.admin, fields, "");
                assert_eq!(r.status, 400, "{expect}");
                assert!(text(&r).contains(expect), "{expect}: {}", text(&r));
                assert!(text(&r).contains("<form"), "the form is shown again");
            }
            assert_eq!(f.handle.current(), before);
            assert_eq!(live_ids(&f), vec![601, 602, 603, 604, 605]);
            assert_eq!(setting_saves(&f), 0);
            assert!(audit_actions(&f.app).is_empty());
            assert_eq!(
                post(&f, &f.admin, "/admin/pes6-cups/delete", &[("id", "999")]).status,
                404
            );
        }

        fn standings(f: &Fixture, server: &compe::Server) -> Vec<(u16, Vec<u8>)> {
            use pes_world::competition::{CompetitionAnswer, CompetitionUpdate, Standing};
            let mut out = pes_runtime::PacketBuf::new();
            compe::render(
                &CompetitionUpdate::Answer(Box::new(CompetitionAnswer::Standings(
                    f.shared
                        .current()
                        .iter()
                        .map(|c| Standing {
                            compe: c.compe,
                            entrants: 0,
                            round: 0,
                        })
                        .collect(),
                ))),
                server,
                &mut out,
            );
            out.iter().map(|(id, b)| (id, b.to_vec())).collect()
        }

        #[test]
        fn a_panel_created_cup_is_listed_and_accepts_an_entry_and_a_closed_one_refuses() {
            use pes_proto::Packet;
            use pes_world::competition::CompetitionQuery;
            use pes_world::ids::ConnId;
            use pes_world::Command;
            let f = fixture();
            let mut server = compe::Server::new("10.0.0.1", 20200);
            server.cups = f.shared.clone();
            let conn = ConnId(1);

            assert_eq!(
                save(&f, &f.admin, &cup_fields("606", "Friday Cup"), "").status,
                302
            );
            // The list request asks the World about the new id, and the
            // reply carries its entry.
            let Some(Some(Command::DescribeCompetition {
                query: CompetitionQuery::Standings(ids),
                ..
            })) = compe::parse(conn, &Packet::new(compe::LIST, 0, vec![]), &server)
            else {
                panic!("the list is a standings query");
            };
            assert!(ids.contains(&606));
            let list = standings(&f, &server);
            let entries = &list
                .iter()
                .find(|(id, _)| *id == compe::LIST + 2)
                .unwrap()
                .1;
            assert_eq!(entries.len(), 6 * 90);
            let mine = entries
                .chunks(90)
                .find(|e| e[..4] == 606u32.to_be_bytes())
                .unwrap();
            assert_eq!(&mine[4..14], b"Friday Cup");
            assert_eq!(mine[76], 5, "listed open");

            let mut body = 606u32.to_be_bytes().to_vec();
            body.extend_from_slice(&[0, 0]);
            let enter = Packet::new(compe::ENTER, 0, body);
            let mut out = pes_runtime::PacketBuf::new();
            assert!(
                !compe::handle_directly(&enter, &mut out, &server),
                "not refused"
            );
            assert!(matches!(
                compe::parse(conn, &enter, &server),
                Some(Some(Command::EnterCompetition {
                    compe: 606,
                    capacity: 4,
                    ..
                }))
            ));

            // Closing it lists it with an X and refuses the same entry.
            assert_eq!(
                post(&f, &f.admin, "/admin/pes6-cups/close", &[("id", "606")]).status,
                302
            );
            let list = standings(&f, &server);
            let entries = &list
                .iter()
                .find(|(id, _)| *id == compe::LIST + 2)
                .unwrap()
                .1;
            let mine = entries
                .chunks(90)
                .find(|e| e[..4] == 606u32.to_be_bytes())
                .unwrap();
            assert_eq!(mine[76], 6, "listed closed");
            let mut out = pes_runtime::PacketBuf::new();
            assert!(compe::handle_directly(&enter, &mut out, &server));
            let sent: Vec<_> = out.iter().map(|(id, b)| (id, b[..4].to_vec())).collect();
            assert_eq!(
                sent,
                vec![(compe::ENTER + 1, (-1i32).to_be_bytes().to_vec())]
            );

            // Open again but with the entry window in the past.
            let mut past = cup_fields("606", "Friday Cup");
            past.push(("entry_until", "2026-01-01 00:00"));
            assert_eq!(save(&f, &f.admin, &past, "606").status, 302);
            let mut out = pes_runtime::PacketBuf::new();
            assert!(compe::handle_directly(&enter, &mut out, &server));

            // A deleted cup is gone from the list and refused.
            assert_eq!(
                post(&f, &f.admin, "/admin/pes6-cups/delete", &[("id", "606")]).status,
                302
            );
            let list = standings(&f, &server);
            let entries = &list
                .iter()
                .find(|(id, _)| *id == compe::LIST + 2)
                .unwrap()
                .1;
            assert_eq!(entries.len(), 5 * 90);
            let mut out = pes_runtime::PacketBuf::new();
            assert!(compe::handle_directly(&enter, &mut out, &server));
        }

        #[test]
        fn the_stored_set_wins_over_the_built_in_one_at_the_next_start() {
            let f = fixture();
            assert_eq!(
                save(&f, &f.admin, &cup_fields("606", "Friday Cup"), "").status,
                302
            );
            let stored = serde_json::to_string(&f.handle.current()).unwrap();
            let resumed = Pes6CupsConfig::resolve(&Config::default(), Some(&stored));
            assert_eq!(resumed.cups.len(), 6);
            let broken =
                Pes6CupsConfig::resolve(&Config::default(), Some("{\"cups\":[{\"id\":5}]}"));
            assert_eq!(broken.cups.len(), 5, "an invalid stored set falls back");
            assert_eq!(
                Pes6CupsConfig::resolve(&Config::default(), None).cups.len(),
                5
            );
        }
    }
    mod schedule {
        use super::*;
        use crate::web_schedule::{ScheduleAdmin, ScheduleConfig};
        use pes_era_keyvalue::competitions::SharedSchedule;

        struct Fixture {
            app: WebApp,
            admin: String,
            player: String,
            shared: SharedSchedule,
            admin_handle: ScheduleAdmin,
            saved: std::sync::mpsc::Receiver<Vec<Event>>,
            records: pes_era_keyvalue::player_settings::PlayerSettings,
        }

        fn fixture() -> Fixture {
            let (app, admin) = admin_app_with_storage();
            let player = register_and_login(&app, "pat", "patpass123").0;
            let shared = SharedSchedule::default();
            let admin_handle = ScheduleAdmin::new(shared.clone(), ScheduleConfig::default());
            let (tx, saved) = std::sync::mpsc::channel();
            let (tx_async, mut rx_async) = mpsc::channel(16);
            std::thread::spawn(move || {
                while let Some(batch) = rx_async.blocking_recv() {
                    let _ = tx.send(batch);
                }
            });
            let records = pes_era_keyvalue::player_settings::PlayerSettings::default();
            let mut app = app
                .with_schedule_admin(admin_handle.clone())
                .with_tournaments(crate::web_events::EventsView {
                    schedule: shared.clone(),
                    settings: records.clone(),
                });
            app.events = Some(tx_async);
            Fixture {
                records,
                app,
                admin,
                player,
                shared,
                admin_handle,
                saved,
            }
        }

        fn page_of(app: &WebApp, cookie: &str, path: &str) -> HttpResponse {
            let (path, query) = path.split_once('?').unwrap_or((path, ""));
            let mut r = get_with_query(path, query);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn text(r: &HttpResponse) -> String {
            String::from_utf8_lossy(&r.body).into_owned()
        }

        fn post_with(
            app: &WebApp,
            cookie: &str,
            csrf: &str,
            path: &str,
            fields: &[(&str, &str)],
        ) -> HttpResponse {
            let mut all = fields.to_vec();
            all.push(("csrf", csrf));
            let mut r = form(path, &all);
            r.cookie = cookie.into();
            app.route(&r)
        }

        fn post(app: &WebApp, cookie: &str, path: &str, fields: &[(&str, &str)]) -> HttpResponse {
            let csrf = extract_csrf(&page_of(app, cookie, "/account"));
            post_with(app, cookie, &csrf, path, fields)
        }

        const FROM: &str = "2026-01-01 00:00";
        const TO: &str = "2046-01-01 00:00";

        /// The posted fields that make one valid item of each kind.
        fn item(kind: &str, id: &str, name: &str) -> Vec<(String, String)> {
            let s = |k: &str, v: &str| (k.to_string(), v.to_string());
            let mut f = vec![s("item", kind), s("id", id), s("name", name)];
            f.extend(match kind {
                "event" => vec![
                    s("mode", "EVENT"),
                    s("kind", "ONEMATCH"),
                    s("start", FROM),
                    s("end", TO),
                    s("entry_type", "NOTYPE"),
                    s("clear_match_num", "5"),
                    s("clear_win_point", "9"),
                ],
                "league" => vec![
                    s("match_type", "PES_LEAGUE_MATCH_1VS1"),
                    s("start", FROM),
                    s("end", TO),
                ],
                "matchday" => vec![
                    s("match_type", "SINGLE_MATCH"),
                    s("squad_type", "MATCHDAY_SQUAD_SPECIAL"),
                    s("group_type", "MATCHDAY_GROUP_TYPE_TEAM"),
                    s("rating_rank", "MATCHDAY_RATING_RANK_NONE"),
                    s("start", FROM),
                    s("group_matches_until", "2036-01-01 00:00"),
                    s("end", TO),
                    s("group_a.name", "Reds"),
                    s("group_b.name", "Blues"),
                ],
                _ => vec![s("capacity", "8"), s("start", FROM), s("end", TO)],
            });
            f
        }

        fn save(
            f: &Fixture,
            cookie: &str,
            fields: &[(String, String)],
            original: &str,
        ) -> HttpResponse {
            let mut refs: Vec<(&str, &str)> = fields
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect();
            refs.push(("original", original));
            post(&f.app, cookie, "/admin/events/save", &refs)
        }

        fn live(f: &Fixture) -> ScheduleConfig {
            f.admin_handle.current()
        }

        fn count(set: &ScheduleConfig, kind: &str) -> usize {
            match kind {
                "event" => set.events.len(),
                "league" => set.efootball_league.len(),
                "matchday" => set.matchday.len(),
                _ => set.competitions.len(),
            }
        }

        fn names(set: &ScheduleConfig, kind: &str) -> Vec<String> {
            match kind {
                "event" => set.events.iter().map(|e| e.name.clone()).collect(),
                "league" => set
                    .efootball_league
                    .iter()
                    .map(|e| e.name.clone())
                    .collect(),
                "matchday" => set.matchday.iter().map(|e| e.name.clone()).collect(),
                _ => set.competitions.iter().map(|e| e.name.clone()).collect(),
            }
        }

        fn stored(f: &Fixture) -> Vec<String> {
            // A bridge thread forwards each batch, so wait briefly for the last one.
            std::iter::from_fn(|| {
                f.saved
                    .recv_timeout(std::time::Duration::from_millis(300))
                    .ok()
            })
            .flatten()
            .filter_map(|e| match e {
                Event::SettingSaved { key, value } if key == "schedule" => Some(value),
                _ => None,
            })
            .collect()
        }

        fn id_for(kind: &str) -> &'static str {
            if kind == "competition" {
                "150"
            } else {
                "5"
            }
        }

        const KINDS: [&str; 4] = ["event", "league", "matchday", "competition"];

        #[test]
        fn each_kind_names_the_games_it_applies_to_on_the_list_and_the_form() {
            let f = fixture();
            let list = text(&page_of(&f.app, &f.admin, "/admin/events"));
            assert!(list.contains("Applies to: PES 2016 to PES 2021"));
            assert!(list.contains("myClub online events."));
            assert!(list.contains("Applies to: PES 2021</p>"));
            assert!(list.contains("PES 2017 has no Matchday."));
            assert!(list.contains("PES 2011 to PES 2019"));
            for kind in ["event", "league", "matchday", "competition"] {
                let form = text(&page_of(
                    &f.app,
                    &f.admin,
                    &format!("/admin/events/edit?item={kind}"),
                ));
                assert!(
                    form.contains("class=\"muted\">") && form.contains("PES 20"),
                    "{kind}"
                );
            }
        }

        #[test]
        fn each_kind_is_created_edited_and_deleted_and_audited() {
            let f = fixture();
            for kind in KINDS {
                let id = id_for(kind);
                let created = save(&f, &f.admin, &item(kind, id, "First"), "");
                assert_eq!(created.status, 302, "{kind}: {}", text(&created));
                assert_eq!(location(&created), "/admin/events?done=create");
                assert_eq!(names(&live(&f), kind), ["First"], "{kind}");
                let edited = save(&f, &f.admin, &item(kind, id, "Second"), id);
                assert_eq!(edited.status, 302, "{kind}: {}", text(&edited));
                assert_eq!(names(&live(&f), kind), ["Second"], "{kind}");
                let list = text(&page_of(&f.app, &f.admin, "/admin/events"));
                assert!(list.contains("Second"), "{kind}: {list}");
                let deleted = post(
                    &f.app,
                    &f.admin,
                    "/admin/events/delete",
                    &[("item", kind), ("id", id)],
                );
                assert_eq!(deleted.status, 302, "{kind}");
                assert_eq!(count(&live(&f), kind), 0, "{kind}");
            }
            let actions = audit_actions(&f.app);
            for action in ["event-create", "event-edit", "event-delete"] {
                assert_eq!(
                    actions.iter().filter(|a| *a == action).count(),
                    4,
                    "{action}: {actions:?}"
                );
            }
            // Every change was handed to the database as the whole set.
            assert_eq!(stored(&f).len(), 12);
        }

        #[test]
        fn an_id_with_stored_player_records_cannot_be_reused() {
            use pes_era_keyvalue::competitions as comp;
            let f = fixture();
            for (kind, key) in [
                ("event", comp::event_progress_key(5)),
                ("league", comp::league_standing_key(5)),
                ("matchday", comp::matchday_entry_key(5)),
            ] {
                assert_eq!(save(&f, &f.admin, &item(kind, "5", "Old"), "").status, 302);
                f.records.save(1, &key, vec![("x".into(), "1".into())]);
                let gone = post(
                    &f.app,
                    &f.admin,
                    "/admin/events/delete",
                    &[("item", kind), ("id", "5")],
                );
                assert_eq!(gone.status, 302, "{kind}");
                let again = save(&f, &f.admin, &item(kind, "5", "New"), "");
                assert_eq!(again.status, 400, "{kind}");
                assert!(text(&again).contains("stored player records"), "{kind}");
                assert_eq!(count(&live(&f), kind), 0, "{kind}");
                let other = save(&f, &f.admin, &item(kind, "6", "New"), "");
                assert_eq!(other.status, 302, "{kind}");
            }
        }

        #[test]
        fn a_player_is_refused_a_visitor_is_sent_to_log_in_and_a_bad_token_changes_nothing() {
            let f = fixture();
            for kind in KINDS {
                let id = id_for(kind);
                let fields = item(kind, id, "Nope");
                assert_eq!(save(&f, &f.player, &fields, "").status, 403, "{kind}");
                let mut refs: Vec<(&str, &str)> = fields
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                refs.push(("csrf", "wrong"));
                let mut bad = form("/admin/events/save", &refs);
                bad.cookie = f.admin.clone();
                assert_eq!(f.app.route(&bad).status, 403, "{kind}: bad token");
                let visitor = f.app.route(&form("/admin/events/save", &refs));
                assert_eq!(visitor.status, 302, "{kind}");
                assert_eq!(location(&visitor), "/login");
                assert_eq!(count(&live(&f), kind), 0, "{kind}");
            }
            assert_eq!(
                post(
                    &f.app,
                    &f.player,
                    "/admin/events/delete",
                    &[("item", "event"), ("id", "5")]
                )
                .status,
                403
            );
            assert_eq!(
                f.app
                    .route(&form(
                        "/admin/events/delete",
                        &[("item", "event"), ("id", "5")]
                    ))
                    .status,
                302
            );
            let bad = post_with(
                &f.app,
                &f.admin,
                "wrong",
                "/admin/events/delete",
                &[("item", "event"), ("id", "5")],
            );
            assert_eq!(bad.status, 403);
            for path in ["/admin/events", "/admin/events/edit?item=event"] {
                assert_eq!(page_of(&f.app, &f.admin, path).status, 200, "{path}");
                assert_eq!(page_of(&f.app, &f.player, path).status, 403, "{path}");
                let visitor = page_of(&f.app, "", path);
                assert_eq!(visitor.status, 302, "{path}");
            }
            assert!(audit_actions(&f.app)
                .iter()
                .all(|a| !a.starts_with("event-")));
            assert!(stored(&f).is_empty());
        }

        #[test]
        fn a_rejected_change_leaves_the_live_schedule_as_it_was() {
            let f = fixture();
            for kind in KINDS {
                let id = id_for(kind);
                assert_eq!(save(&f, &f.admin, &item(kind, id, "Kept"), "").status, 302);
            }
            let before = live(&f);
            let before_live = f.shared.current();
            for kind in KINDS {
                let id = id_for(kind);
                // An end before the start, a duplicate id, a spelling the
                // client does not know, and text where a number belongs.
                let mut backwards = item(kind, id, "Backwards");
                for (k, v) in backwards.iter_mut() {
                    if k == "end" {
                        *v = "2025-01-01 00:00".into();
                    }
                }
                let r = save(&f, &f.admin, &backwards, id);
                assert_eq!(r.status, 400, "{kind}: backwards");
                assert!(!text(&r).is_empty());
                let r = save(&f, &f.admin, &item(kind, id, "Twin"), "");
                assert_eq!(r.status, 400, "{kind}: duplicate");
                assert!(text(&r).contains("already used"), "{kind}");
                let mut number = item(kind, id, "Number");
                for (k, v) in number.iter_mut() {
                    if k == "id" {
                        *v = "abc".into();
                    }
                }
                assert_eq!(
                    save(&f, &f.admin, &number, id).status,
                    400,
                    "{kind}: number"
                );
            }
            let mut spelled = item("event", "5", "Spelled");
            for (k, v) in spelled.iter_mut() {
                if k == "mode" {
                    *v = "PARTY".into();
                }
            }
            let r = save(&f, &f.admin, &spelled, "5");
            assert_eq!(r.status, 400);
            assert!(text(&r).contains("PARTY"), "{}", text(&r));
            // A cup below the id floor, and an unknown item.
            let mut low = item("competition", "50", "Low");
            low.retain(|(k, _)| k != "id");
            low.push(("id".into(), "50".into()));
            assert_eq!(save(&f, &f.admin, &low, "").status, 400);
            let mut unknown = item("event", "9", "Unknown");
            unknown[0].1 = "nothing".into();
            assert_eq!(save(&f, &f.admin, &unknown, "").status, 404);
            assert_eq!(live(&f), before);
            assert_eq!(f.shared.current(), before_live);
            let _ = stored(&f);
            assert!(audit_actions(&f.app).iter().all(|a| a == "event-create"));
        }

        #[test]
        fn the_advanced_box_replaces_the_item_and_a_bad_one_is_refused() {
            let f = fixture();
            assert_eq!(
                save(&f, &f.admin, &item("event", "5", "Form"), "").status,
                302
            );
            let edit = text(&page_of(
                &f.app,
                &f.admin,
                "/admin/events/edit?item=event&id=5",
            ));
            assert!(edit.contains("name = &quot;Form&quot;"), "{edit}");
            assert!(!edit.contains("null"), "{edit}");
            let toml = "id = 5\nname = \"Raw\"\nmode = \"COM\"\nkind = \"LEAGUE\"\n\
                        start = 1700000000\nend = 2900000000\nentry_type = \"NOTYPE\"\n";
            let r = post(
                &f.app,
                &f.admin,
                "/admin/events/save",
                &[
                    ("item", "event"),
                    ("original", "5"),
                    ("advanced_was", ""),
                    ("advanced", &toml.replace('\n', "%0A")),
                ],
            );
            assert_eq!(r.status, 302, "{}", text(&r));
            assert_eq!(live(&f).events[0].name, "Raw");
            assert_eq!(live(&f).events[0].mode, "COM");
            let r = post(
                &f.app,
                &f.admin,
                "/admin/events/save",
                &[
                    ("item", "event"),
                    ("original", "5"),
                    ("advanced_was", ""),
                    ("advanced", "this is = not toml ["),
                ],
            );
            assert_eq!(r.status, 400);
            assert_eq!(live(&f).events[0].name, "Raw");
        }

        #[test]
        fn the_stored_set_round_trips_through_resolve() {
            let f = fixture();
            for kind in KINDS {
                assert_eq!(
                    save(&f, &f.admin, &item(kind, id_for(kind), "Round"), "").status,
                    302
                );
            }
            // The batches reach the receiver through a forwarding thread, so
            // wait for all four before taking the last.
            let mut all = Vec::new();
            for _ in 0..200 {
                all.extend(stored(&f));
                if all.len() >= 4 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            let json = all.pop().expect("the last save");
            let config = Config::default();
            let back = ScheduleConfig::resolve(&config, Some(&json));
            assert_eq!(back, live(&f));
            assert_eq!(back.events.len(), 1);
            assert_eq!(back.competitions[0].id, 150);
            let (schedule, offers) = back.build().expect("still valid");
            assert_eq!(schedule, *f.shared.current());
            assert_eq!(offers.len(), 1);
            // Stored wins over the file, and a stored set that does not parse
            // falls back to the file.
            let with_file = Config {
                events: back.events.clone(),
                ..Config::default()
            };
            assert!(ScheduleConfig::resolve(&with_file, Some("{}"))
                .events
                .is_empty());
            assert_eq!(ScheduleConfig::resolve(&with_file, None).events.len(), 1);
            assert_eq!(
                ScheduleConfig::resolve(&with_file, Some("not json"))
                    .events
                    .len(),
                1
            );
        }

        /// What a PES 2018 to PES 2021 client is told is running, read from
        /// the handler that serves it.
        fn running(title: pes_proto::Title, shared: &SharedSchedule) -> Vec<(i64, String)> {
            use pes_era_keyvalue::envelope;
            use pes_era_keyvalue::pes2021::{profile, Pes2021Config};
            use pes_era_keyvalue::service::ContextHandler;
            const PLATFORM: i64 = 141458799;
            let config = Pes2021Config {
                schedule: shared.clone(),
                ..Default::default()
            };
            let service = profile(title, &config);
            let request = |command: &str| {
                let mut m = pes_proto::KvMessage::new();
                m.set_text(envelope::MSG, command)
                    .set_num(envelope::RQID, 1)
                    .set_num("pid", PLATFORM);
                m
            };
            config
                .accounts
                .remember_steam_id(&(0x0110_0001_0000_0000u64 | PLATFORM as u64).to_string());
            config.accounts.create("Striker");
            let mut login = request("CMD_LOGIN");
            login.set_text(
                "username",
                &format!("{:x}", 0x0110_0001_0000_0000u64 | PLATFORM as u64),
            );
            service.handler().answer(&login);
            let mut list = request("CMD_GET_COMPEV_LIST");
            list.set_text("compe_list_kind", "NOW_PLAY")
                .set_text("compe_mode", "EVENT");
            let reply = service.handler().answer(&list).expect("answered");
            reply
                .list("compe_list")
                .map(|l| {
                    l.iter()
                        .map(|e| {
                            (
                                e.num("compe_id").unwrap_or(0),
                                e.text("compe_name").unwrap_or("").to_string(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        }

        #[test]
        fn an_event_made_in_the_panel_is_listed_to_the_next_request_of_each_title() {
            use pes_proto::Title;
            let f = fixture();
            for title in [
                Title::Pes2018,
                Title::Pes2019,
                Title::Pes2020,
                Title::Pes2021,
            ] {
                assert!(running(title, &f.shared).is_empty(), "{title:?}");
            }
            assert_eq!(
                save(&f, &f.admin, &item("event", "5", "Panel Cup"), "").status,
                302
            );
            for title in [
                Title::Pes2018,
                Title::Pes2019,
                Title::Pes2020,
                Title::Pes2021,
            ] {
                assert_eq!(
                    running(title, &f.shared),
                    [(5, "Panel Cup".to_string())],
                    "{title:?}"
                );
            }
            // A handler built before the change sees the change too.
            let held = f.shared.clone();
            let r = post(
                &f.app,
                &f.admin,
                "/admin/events/delete",
                &[("item", "event"), ("id", "5")],
            );
            assert_eq!(r.status, 302);
            assert!(running(Title::Pes2021, &held).is_empty());
        }
    }

    mod brand;
    mod device;
    mod games;
    mod launcher;
    mod nav;
    mod site;
}
