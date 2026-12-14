//! What a deployment chooses, as opposed to what a title is.
//!
//! The split this file exists to keep: `pes_proto::title` holds facts about game
//! binaries, which a deployment cannot change because a client will not agree.
//! Everything here is a choice - which titles to serve, on which ports, with
//! which lobbies, advertised at which address.
//!
//! Every field has a default that runs. A deployment with no configuration file
//! at all serves PES6 on its documented ports, which is what this server did
//! before the file existed, so adding the file broke nothing.
//!
//! # Why one process serves several titles
//!
//! The obvious alternative is one process per title. That costs a full copy of the runtime, the storage layer and the connection
//! machinery per title, for titles whose wire formats are the same family.
//!
//! Here a title is a listener's profile, so serving four titles is four more
//! listeners rather than four more processes. What it costs is that
//! title-scoping has to be real everywhere it matters: a lobby belongs to a
//! title, and `Title::can_share_lobby_with` is the one place that is decided.

use std::collections::BTreeMap;
use std::net::IpAddr;

use pes_proto::{Era, ServiceRole, Title};
use serde::{Deserialize, Serialize};

/// Choices a PES 2021 deployment makes that no other generation asks about.
///
/// Both reach a player directly: the nation list is the picker shown before
/// login, and the notice is the document the client opens in a browser. Neither
/// is a fact about the game, so neither belongs in `pes_proto::title`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Pes2021Settings {
    /// Countries offered in the Country/Region picker.
    ///
    /// Empty uses the built-in short list. A deployment serving one region has
    /// no reason to offer thirty.
    pub nations: Vec<NationConfig>,
    /// Which of them is returned as the client's own. Empty uses the first.
    pub default_nation: String,
    /// HTML served for every EULA document.
    ///
    /// Empty uses the built-in notice, which says what this server is and
    /// offers no terms on anyone else's behalf.
    pub notice_html: String,
    /// Directory of live-data files this deployment serves.
    ///
    /// Empty means none, which is supported: the client is told there is
    /// nothing to download and goes straight on. With files in it, the client
    /// is given a manifest of their names, sizes and hashes and fetches every
    /// one, showing "Downloading new data assets" while it does.
    ///
    /// Nothing ships any. They are Konami's player and team data and a server
    /// operator supplies their own. See `crates/pes-service-gate/src/livedata.rs`.
    pub livedata_dir: String,
    /// Whether to advertise a version for the terms-of-use documents.
    ///
    /// **Turning this off does not skip the client's Terms of Use dialog.**
    /// That was the hypothesis it was built to test, and a client told version
    /// zero for every document showed the dialog anyway and still demanded all
    /// three. Konami's server advertises version 1 for three of them and this
    /// defaults to matching it. What the field is good for is telling a client
    /// its copy of a document is stale.
    pub require_terms: bool,
    /// Pair every quick-match search at once with a made-up opponent.
    ///
    /// A test aid, off by default. With one client and no second player, this
    /// is what shows how a client reacts to being paired, and which commands
    /// it sends next. The opponent is never on the network, so nothing past
    /// the pairing can complete.
    pub phantom_opponent: bool,
}

impl Default for Pes2021Settings {
    fn default() -> Self {
        Self {
            nations: Vec::new(),
            default_nation: String::new(),
            notice_html: String::new(),
            livedata_dir: String::new(),
            // What Konami's own server advertises, so the default deployment
            // behaves like the one this was learned from.
            require_terms: true,
            phantom_opponent: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NationConfig {
    /// ISO 3166-1 alpha-2, as the wire uses.
    pub code: String,
    /// Shown in the picker.
    pub name: String,
}

/// The Live Update package an operator supplies for a client generation.
///
/// Off by default. The files are Konami's data from the operator's own
/// install; nothing in this repository ships any. See
/// `crates/pes-service-gate/src/livedata.rs` and STATUS.md for what a package
/// must contain.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LiveUpdateConfig {
    /// Directory of PES 2021 package files, `LIVE*` and `VARIATION*`. Empty
    /// falls back to `[pes2021] livedata_dir`, and then to offering nothing.
    pub pes2021_dir: String,
    /// The `dlc_version` to list every file at. Zero, the default, lists each
    /// file at the version it carries inside itself, which a client records
    /// when it installs the file, so a client that already holds a file does
    /// not fetch it again. Set a number only to force every client to fetch
    /// the whole package at every login (any number above the versions they
    /// hold, which are in the 200,000,000s for Konami's own updates).
    pub pes2021_version: u32,
}

/// Server-level deployment settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ServerConfig {
    /// Allow test aids (PES21_PHANTOMS, PES21_VARIANT, PES21_TEAM_DATA_DIR env
    /// vars and phantom_session_members config option) to be active on a public
    /// bind. False by default and must be explicitly set to true on a developer
    /// machine. This is a safety net against accidentally deploying with test
    /// aids enabled.
    pub allow_test_aids: bool,
}

/// The host of `url` when it is a DNS name: not an IP literal, not
/// `localhost`, and made only of label characters.
fn public_url_dns_name(url: &str) -> Option<String> {
    let rest = url.trim().split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    if authority.starts_with('[') {
        return None;
    }
    let host = authority.split(':').next()?.trim_end_matches('.');
    let host = host.to_ascii_lowercase();
    let valid = !host.is_empty()
        && host.contains('.')
        && host.split('.').all(|l| {
            !l.is_empty()
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    // A dotted all-numeric host is an address in a spelling a resolver accepts.
    let numeric = host
        .split('.')
        .all(|l| l.bytes().all(|b| b.is_ascii_digit()));
    (valid && !numeric && !host.ends_with(".localhost")).then_some(host)
}

/// A whole deployment.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Config {
    /// Address handed to clients in every server-list entry.
    ///
    /// Must be reachable from the machine the game runs on. The most common
    /// misconfiguration there is: the client reaches the gate, is handed this
    /// address for every other service, and then silently fails to reach them.
    /// `127.0.0.1` works only when the game runs on this same host.
    pub advertise_ip: String,
    /// A DNS name for this server, written into the generated hook
    /// configuration where a name works as well as an address (see
    /// [`Self::advertise_host`]). Empty takes the host of `[web] public_url`
    /// when that is a DNS name, else `advertise_ip`. Never used for anything
    /// carried in protocol bytes, relay or TURN settings, or the Direct IP
    /// text: those need the address.
    pub advertise_host: String,
    /// Where `advertise_ip = "auto"` asks for the server's public address: a
    /// URL that answers with the caller's address as plain text (chosen
    /// default).
    pub advertise_ip_url: String,
    /// The name the fixed-binary server list shows for this server's lobbies.
    /// Up to 32 bytes on the wire.
    pub server_name: String,
    /// Address every listener binds: the game ports, the HTTP services, STUN,
    /// and the web panel unless [`WebConfig::bind`] says otherwise. Empty
    /// means every IPv4 interface. The relay has its own
    /// [`RelayConfig::bind`].
    pub bind: String,
    /// Tokio worker threads. Zero means sized from the machine
    /// (`sizing::workers`: one per CPU the process may use, bounded by memory).
    ///
    /// Socket work parallelises; the `World` tasks stay serial on purpose. See
    /// `docs/pes-identity-pes5-and-scaling.md`.
    pub workers: usize,
    /// Argon2 password hashes allowed at once. Zero means sized from the
    /// machine (`sizing::argon2_slots`: half the CPUs, at most an eighth of
    /// memory in hash blocks). Each running hash holds 19 MiB, so this is the
    /// memory bound for logins: extra logins queue and wait.
    /// `PES_ARGON2_SLOTS` wins over this.
    pub argon2_slots: usize,
    /// Most threads the blocking pool may run. Zero means sized from memory
    /// (`sizing::blocking_threads`: 64 at 1 GB, 32 to 512). Work beyond it
    /// queues, it does not fail. `PES_BLOCKING_THREADS` wins over this.
    pub blocking_threads: usize,
    /// Whether to compute the MD5 on outbound packets.
    ///
    /// Off buys about six percent and gives up an integrity property whose
    /// evidence only runs one way. See `docs/load-testing.md`.
    pub sign_outbound: bool,
    /// One entry per title this process serves. An entry with
    /// `enabled = false` is taken out at load and kept in
    /// [`Self::disabled_titles`].
    pub titles: Vec<TitleConfig>,
    /// Titles an `enabled = false` entry turned off: not served, not named on
    /// the panel, and not served implicitly either (WE2007 beside PES6).
    #[serde(skip)]
    pub disabled_titles: Vec<pes_proto::Title>,
    /// What the 2021 generation is offered where it asks a deployment to
    /// choose. Ignored by every other title, which never asks.
    #[serde(default)]
    pub pes2021: Pes2021Settings,
    /// Live Update packages supplied by the operator.
    #[serde(default)]
    pub liveupdate: LiveUpdateConfig,
    /// Port for the HTTP discovery service the key-value era uses.
    ///
    /// Zero means "80 when a key-value title is configured, off otherwise",
    /// which is what the client actually looks for: it resolves
    /// `ntl.konamionline.com` and posts to it on the default port, so 80 is a
    /// fact about the client rather than a choice.
    ///
    /// It is configurable anyway because binding 80 needs privilege this server
    /// has no other reason to want, so a deployment routinely puts it somewhere
    /// else and redirects. See `crates/pes-service-gate/src/http.rs`.
    pub http_port: u16,
    /// Where the HTTP listener binds, as `address:port`, while `http_port` and
    /// `asset_port` stay the ports advertised to clients. For a host whose
    /// port 80 belongs to a reverse proxy that forwards the game host names to
    /// this address (`http_bind = "127.0.0.1:18080"`, `http_port = 80`).
    /// Empty binds `http_port` on every interface. Only the discovery
    /// listener moves: when `asset_port` differs from `http_port` the asset
    /// listener still binds `asset_port`.
    pub http_bind: String,
    /// Port for the HTTP endpoints a PES 2021 client fetches out of band.
    ///
    /// Advertised in `CMD_GET_URLLIST`, which is how the client learns where to
    /// authenticate and where to read its live data. The default is 5000; nothing
    /// about the port is fixed by the game, because the client is told it.
    pub asset_port: u16,
    /// The relay, for players a NAT will not let connect peer to peer.
    ///
    /// Off by default, and it stays off for a deployment that turns it on until
    /// an account opts in: see `pes_world::model::RelayPolicy`. Carrying match
    /// traffic inverts the resource model the rest of this server is built on,
    /// so it is per-account rather than per-deployment.
    pub relay: RelayConfig,
    /// A diagnostic game-relay endpoint. See [`RelayProbeConfig`].
    pub relay_probe: RelayProbeConfig,
    /// PES4's pairing service and its relay. See [`Pes4Config`].
    pub pes4: Pes4Config,
    /// A forwarding relay for Konami's client-server match mode. See
    /// [`GameRelayConfig`].
    pub game_relay: GameRelayConfig,
    /// A TURN server for PES 2021's peer links. See [`TurnConfig`].
    pub turn: TurnConfig,
    /// UDP port for the STUN responder. Zero is off.
    ///
    /// Every title in this family plays peer to peer, and a client has to learn
    /// its own external address before it can be introduced to anyone. It cannot
    /// learn that from us over TCP: the address it needs belongs to the UDP
    /// socket the match will run on.
    ///
    /// Off by default because a deployment may already point its clients at a
    /// public STUN server, which is what the operator who produced
    /// `corpus/pes2013/` did. Turning it on is what lets a DNS hook redirect
    /// every hostname a title uses instead of carrying an exception for this one.
    pub stun_port: u16,

    /// A second address for the STUN server, so a client can probe NAT
    /// behaviour.
    ///
    /// RFC 5780's mapping tests learn a second address from the first binding
    /// response and send their next requests there. A server listening on one
    /// socket cannot offer one, and a client that runs the probe stops after a
    /// single exchange. Konami's NTL library runs exactly such a probe.
    ///
    /// Written as `ip:port`, or as `:port` to reuse the primary address with a
    /// different port. The port-only form supports the tests that vary the port
    /// and not those that vary the address, which is all an operator with one
    /// public address can honestly offer.
    ///
    /// Empty listens on the primary port + 1 as well, on every address, and
    /// answers a change-request from there: PES6's network test sends one
    /// (change address and port) and, unanswered, reports "Unable to transmit
    /// using UDP port 5730" and goes no further (OBSERVED 2026-10-16). `none`
    /// announces no alternate and drops such requests.
    pub stun_alternate: String,

    /// The public address STUN announces in place of a LAN address it is
    /// bound to, for a server behind a forwarded port. Empty announces the
    /// bound address.
    pub stun_public_ip: String,
    /// Split horizon for STUN: the server's LAN address. When set, a request
    /// from loopback is told `127.0.0.1`, one from a private or link-local
    /// address this one, and any other the public address
    /// (`stun_public_ip`, else `advertise_ip`). Empty is off.
    pub stun_lan_ip: String,
    /// Echo every non-STUN datagram of 20 bytes or more on the STUN port, for
    /// clients that expect it. Off by default.
    pub stun_echo: bool,
    /// A UDP port for the round-trip responder a launcher can talk to
    /// (`pes_stun::server::serve_rtt`); 0, the default, is off.
    pub stun_rtt_port: u16,

    /// Where player accounts are kept, so a restart does not cost a player the
    /// account they created.
    ///
    /// Relative to the process's working directory. Empty keeps accounts in
    /// memory, which loses them on restart and is right only for a test or a
    /// throwaway deployment. This is the PES 2017 and PES 2021 account store:
    /// the player a Steam id owns. PES 2010-2013 players are created through
    /// the World and live in [`Self::database`].
    pub accounts_file: String,

    /// Where the durable record of what happened lives.
    ///
    /// Relative to the working directory, and `pes.db` unless a deployment
    /// says otherwise. It holds what players create and set - PES 2013
    /// players, friends, communities, saved quick-match filters and profiles -
    /// and a new process reads it back before it accepts a connection, so
    /// a restart loses none of it. Empty keeps nothing, which is right only for
    /// a test: every player created is gone at the next start, and the start
    /// says so.
    ///
    /// Two files, not one. `database` is the projection - match results,
    /// statistics, the friends graph, group membership - and is rebuildable.
    /// `event_log` is the write-ahead log in front of it and is the actual
    /// durability boundary: the World's turn ends when the event is appended
    /// there, not when SQLite has it. Setting `database` without `event_log`
    /// gets a log beside the database with `.events` on the end, because a
    /// projection with nothing in front of it loses whatever the backend had not
    /// caught up on.
    pub database: String,
    /// See [`Self::database`]. Empty derives one from it.
    pub event_log: String,

    /// The account panel: registration, login, linking a game credential, and
    /// (for an account with `admin` set) the admin panel.
    ///
    /// Shares [`Self::database`] rather than naming its own file: an account is
    /// one row whether it started as a web registration or as a game's own
    /// login provisioning one, and two files would need their own migration
    /// story to stay in step with each other.
    #[serde(default)]
    pub web: WebConfig,

    /// Registration's captcha or proof-of-work gate. Off by default -
    /// nothing about the panel requires one, and a deployment with a small
    /// or invited playerbase has no reason to make registration harder. See
    /// [`CaptchaConfig`].
    #[serde(default)]
    pub captcha: CaptchaConfig,

    /// SMTP for the two mails the panel can send: an email-verification link
    /// and a password-reset link. Off by default - see [`EmailConfig`].
    #[serde(default)]
    pub email: EmailConfig,

    /// Which channels an account notification (email verification, password
    /// reset) is tried through, and in what order. See
    /// [`Config::notify_channels`] and `pes_server::notify`.
    #[serde(default)]
    pub notify: NotifyConfig,

    /// How a title's own login is resolved to an account. See
    /// [`pes_identity::AuthMode`].
    #[serde(default)]
    pub auth: AuthConfig,

    /// The device registration endpoints on the panel host. See
    /// [`LauncherConfig`].
    #[serde(default)]
    pub launcher: LauncherConfig,

    /// How many connections this process holds, and how long a quiet one is
    /// kept. See [`LimitsConfig`].
    #[serde(default)]
    pub limits: LimitsConfig,
    /// How the titles of a shared gate port are told apart. See
    /// [`GateDetectConfig`].
    #[serde(default)]
    pub gate_detect: GateDetectConfig,
    /// The CD keys the account page offers, and what each writes into the
    /// hook's registry answers. See [`CdKeyConfig`].
    pub cd_keys: Vec<CdKeyConfig>,
    /// The Online Divisions' season rule: how many divisions, where a new
    /// player starts, how many matches a season lasts and the league points
    /// that promote and relegate. Every default is chosen; see
    /// `pes_world::standings`.
    #[serde(default)]
    pub divisions: pes_world::standings::DivisionRules,
    /// Monthly seasons for the fixed-binary titles. See [`SeasonsConfig`].
    #[serde(default)]
    pub seasons: SeasonsConfig,
    /// How the fixed-binary titles rank and score players. See
    /// `pes_world::records::RankingRules`.
    #[serde(default)]
    pub ranking: pes_world::records::RankingRules,
    /// Names for the roster hashes fixed-binary logins carry, by lower-case
    /// hex (`[patches] "0a1b..." = "Patch 2026"`), shown with an account's
    /// latest hash on the admin pages.
    #[serde(default)]
    pub patches: std::collections::BTreeMap<String, String>,
    /// Room rules for the fixed-binary titles. See
    /// `pes_world::world::RoomRules`.
    #[serde(default)]
    pub rooms: pes_world::world::RoomRules,
    /// Automatic sanctions. See `crate::moderation`.
    #[serde(default)]
    pub moderation: crate::moderation::ModerationConfig,
    /// The continent table lobbies kept to some continents read
    /// (`crate::geoip`).
    #[serde(default)]
    pub geoip: GeoIpConfig,
    /// The lines the server writes into chat and the maintenance notice, in
    /// the operator's words. See `pes_world::texts::ServerTexts`.
    #[serde(default)]
    pub messages: pes_world::texts::ServerTexts,
    /// The ladder's team categories, for `[ranking] points = "ladder"`.
    #[serde(default)]
    pub ladder: LadderConfig,
    /// What a match becomes when a player disconnects in the middle of it:
    /// `record = "score"` (the default), `"discard"`, or `"loss"` with
    /// `player` and `opponent` goals.
    #[serde(default)]
    pub disconnects: pes_world::model::DisconnectPolicy,
    /// Reference data digests per title. See [`IntegrityConfig`].
    #[serde(default)]
    pub integrity: IntegrityConfig,
    /// Who may use the PES5/PES6-era services. See [`AccessConfig`].
    #[serde(default)]
    pub access: AccessConfig,
    /// Chat lines containing a banned word are replaced with the warning, in
    /// brackets.
    #[serde(default)]
    pub chat: ChatConfig,
    /// Whether PES5/PES6 profiles are sent with their record (points, rating,
    /// counts).
    #[serde(default = "default_true")]
    pub show_stats: bool,
    /// Whether PES5/PES6 players' uploaded settings are kept and handed back.
    #[serde(default = "default_true")]
    pub store_settings: bool,
    /// PES 2017 and PES 2021 events, one `[[events]]` table each. See
    /// [`crate::competitions_config`].
    pub events: Vec<crate::competitions_config::EventConfig>,
    /// PES 2017's online competitions (Competition > Online), one
    /// `[[competitions]]` table each. See [`crate::competitions_config`].
    pub competitions: Vec<crate::competitions_config::CompetitionConfig>,
    /// PES 2021 eFootball League competitions, one `[[efootball_league]]`
    /// table each.
    pub efootball_league: Vec<crate::competitions_config::LeagueConfig>,
    /// PES 2021 Matchdays, one `[[matchday]]` table each.
    pub matchday: Vec<crate::competitions_config::MatchdayConfig>,
    /// PES 2021's myClub economy, hosted from the operator's own game database.
    /// Off by default. See `pes_era_keyvalue::pes2021_myclub_config` and
    /// `docs/pes2021-community-myclub.md`.
    #[serde(default)]
    pub myclub: pes_era_keyvalue::pes2021_myclub_config::MyclubConfig,
    /// Data PES 2013 features read from the operator's own install. See
    /// [`Pes2013Config`].
    #[serde(default)]
    pub pes2013: Pes2013Config,
    /// PES6 Competition match times. See [`Pes6CompetitionConfig`].
    #[serde(default)]
    pub pes6_competition: Pes6CompetitionConfig,
    /// What happens to a cup place nobody plays for. See [`CupsConfig`].
    #[serde(default)]
    pub cups: CupsConfig,
    /// Data PES 2011 features read from the operator's own install. See
    /// [`Pes2011Config`].
    #[serde(default)]
    pub pes2011: Pes2011Config,
    /// Data PES 2012 features read from the operator's own install. See
    /// [`Pes2012Config`].
    #[serde(default)]
    pub pes2012: Pes2012Config,
    /// Data PES 2014 features read from the operator's own install. See
    /// [`Pes2014Config`].
    #[serde(default)]
    pub pes2014: Pes2014Config,
    /// Seconds a graceful shutdown waits, once it has warned whoever is
    /// playing, before it flushes and exits - skipped entirely when nobody is
    /// mid-match. See `ops::grace_period`.
    #[serde(default = "default_shutdown_grace_secs")]
    pub shutdown_grace_secs: u64,
    /// Scheduled, rotated backups of [`Self::database`]. See [`BackupConfig`].
    #[serde(default)]
    pub backup: BackupConfig,
    /// Server-level settings. See [`ServerConfig`].
    #[serde(default)]
    pub server: ServerConfig,
    /// `/healthz`, `/readyz` and `/metrics`. See [`ObservabilityConfig`].
    #[serde(default)]
    pub observability: ObservabilityConfig,
}

fn default_shutdown_grace_secs() -> u64 {
    30
}

/// `[cups]`: policy for cup places that are taken and never played. The
/// choice is the operator's, so every field is off by default.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct CupsConfig {
    /// Hours after entering a cup's qualifying round at which an entrant who
    /// has played no qualifying match loses the place, so a full cup of
    /// entrants who never play does not turn everyone else away. Applies to
    /// every title's cups. Unset or 0: places are kept (the six-hour idle
    /// rule that closes a stalled cup still applies).
    pub entrant_expiry_hours: Option<u32>,
}

impl CupsConfig {
    /// The expiry window in seconds, if one is set.
    pub fn entrant_expiry_secs(&self) -> Option<i64> {
        self.entrant_expiry_hours
            .filter(|h| *h > 0)
            .map(|h| i64::from(h) * 3600)
    }
}

/// `[pes6_competition]`: the match time PES6's Competition cups announce in
/// their detail (`pes_era_fixedbinary::pes6_compe::MATCH_MINUTES`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Pes6CompetitionConfig {
    /// Minutes for every cup without its own entry: 5, 10, 15, 20, 25 or 30.
    /// CHOSEN default 5, the game's shortest.
    pub match_minutes: u8,
    /// Per-cup overrides, one `[[pes6_competition.cup]]` table each.
    pub cup: Vec<Pes6CupConfig>,
}

/// One cup's own match time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pes6CupConfig {
    /// The competition id: 601 to 605.
    pub compe: u32,
    /// 5, 10, 15, 20, 25 or 30.
    pub match_minutes: u8,
}

impl Default for Pes6CompetitionConfig {
    fn default() -> Self {
        Self {
            match_minutes: pes_era_fixedbinary::pes6_compe::DEFAULT_MATCH_MINUTES,
            cup: Vec::new(),
        }
    }
}

impl Pes6CompetitionConfig {
    /// What is wrong with the match times, if anything. A time the game has no
    /// option for would be announced as the default, so it is refused here
    /// where the operator sees it.
    pub fn problem(&self) -> Option<String> {
        use pes_era_fixedbinary::pes6_compe::{offer, MATCH_MINUTES};
        let ok = |m: u8| MATCH_MINUTES.contains(&m);
        if !ok(self.match_minutes) {
            return Some(format!(
                "match_minutes {} is not one of {:?}",
                self.match_minutes, MATCH_MINUTES
            ));
        }
        for c in &self.cup {
            if offer(c.compe).is_none() {
                return Some(format!(
                    "cup {} is not a competition this server offers",
                    c.compe
                ));
            }
            if !ok(c.match_minutes) {
                return Some(format!(
                    "cup {}: match_minutes {} is not one of {:?}",
                    c.compe, c.match_minutes, MATCH_MINUTES
                ));
            }
        }
        None
    }

    /// The per-cup list the profile takes.
    pub fn cups(&self) -> Vec<(u32, u8)> {
        self.cup
            .iter()
            .map(|c| (c.compe, c.match_minutes))
            .collect()
    }
}

/// `[pes2011]`: where the operator's PES 2011 install is, for the player table
/// the Master League Online market rates and prices players from
/// (`crate::pes2011_data`). Empty reads nothing, and every player is rated and
/// priced alike. In a container the install is a bind mount and this is its
/// path inside the container.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Pes2011Config {
    /// The install's directory, the one holding `img/`.
    pub game_dir: String,
}

/// `[pes2012]`: where the operator's PES 2012 install is, for the player table
/// the Master League Online market rates and prices players from
/// (`crate::pes2012_data`). Empty reads nothing, and every player is rated and
/// priced alike. In a container the install is a bind mount and this is its
/// path inside the container.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Pes2012Config {
    /// The install's directory, the one holding `img/`.
    pub game_dir: String,
}

/// `[pes2014]`: where the operator's PES 2014 install is, for the player names
/// the panel shows in a Master League squad (`crate::pes2014_data`). Empty
/// reads nothing, and a squad shows ids.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Pes2014Config {
    /// The install's directory, the one holding `Data/`.
    pub game_dir: String,
}

/// `[pes2013]`: where the operator's PES 2013 install is, for the data the
/// server reads out of it at start-up (the community Group Completion pages'
/// team lists, `crate::pes2013_data`). Empty reads nothing, and those pages
/// stay empty.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct Pes2013Config {
    /// The install's directory, the one holding `img/`.
    pub game_dir: String,
    /// **Test only, never for a deployment.** Every community Inter
    /// Community Match session (`TEAM_RANK_MATCH`) gets one phantom member:
    /// listed to its members, counted as a seat, always ready, and never
    /// recorded. It lets one console per community start a session, which
    /// the client refuses below two members. Off by default. See
    /// `pes_world::world::session_rooms`.
    pub phantom_session_members: bool,
}

/// Scheduled online backups of [`Config::database`], plus what a manual one
/// (`revoserver backup <path>`) and rotation need. See `crate::backup`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct BackupConfig {
    /// Where scheduled backups are written. Empty is off - a deployment gets
    /// no scheduled backups until it names a directory, the same convention
    /// every other optional feature in this file uses.
    pub dir: String,
    /// Seconds between scheduled backups. Zero is off, even with `dir` set:
    /// naming a directory is not by itself a request to fill it. Ignored by
    /// the manual `revoserver backup` subcommand, which always runs once.
    pub interval_secs: u64,
    /// How many scheduled backups to keep; the oldest past this are deleted
    /// after each new one. Zero keeps every one ever taken, which is a choice
    /// an operator with their own external rotation (a snapshotting
    /// filesystem, a backup appliance) may prefer to this project's.
    pub keep: usize,
}

impl Default for BackupConfig {
    fn default() -> Self {
        Self {
            dir: String::new(),
            interval_secs: 0,
            keep: 7,
        }
    }
}

impl BackupConfig {
    pub fn interval(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.interval_secs)
    }
}

/// `/healthz`, `/readyz` and `/metrics`. See `crate::metrics`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ObservabilityConfig {
    /// Port for the three endpoints. Zero is off, the default: this is new
    /// surface no existing deployment asked for, so it does not appear
    /// uninvited on any of them after an upgrade.
    pub port: u16,
    /// Bind address, when it should differ from [`Config::bind`].
    /// `127.0.0.1` by default - `/metrics` names titles served and players
    /// online, which is operational detail a deployment may not want
    /// reachable from the public interface the game ports sit on, and
    /// `/healthz`/`/readyz` are for a supervisor on the same host or a
    /// container platform's own health-check network, not for a player.
    pub bind: String,
}

impl Default for ObservabilityConfig {
    fn default() -> Self {
        Self {
            port: 0,
            bind: "127.0.0.1".into(),
        }
    }
}

/// Bounds on what clients can hold open. Every default is **chosen**: nothing
/// Konami published says what its own servers allowed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LimitsConfig {
    /// Open TCP connections across every listener. Zero is no cap.
    ///
    /// Keep it under the process's file descriptor limit (`ulimit -n`), or the
    /// kernel refuses connections before this does and the refusal is an
    /// `accept` error instead of a counted one.
    pub max_connections: usize,
    /// Open TCP connections from one address. Zero is no cap.
    ///
    /// Generous because players share addresses: a household or a LAN behind
    /// one NAT, or a carrier's CGNAT, is several players, and one player holds
    /// a few connections at once (a login service and a lobby, plus a
    /// browser's handful on the web panel).
    pub max_connections_per_ip: usize,
    /// Seconds a game connection may pass with no bytes in either direction
    /// before it is closed. Zero never closes one.
    ///
    /// Keyed to silence rather than to a request going unanswered, because a
    /// player sitting in a lobby sends nothing but its heartbeat. Every
    /// generation served here sends one on its lobby connection (observed:
    /// PES5 and PES6 on `0x0005`, PES 2013 onward as `CMD_SEND_HEARTBEAT`).
    /// The longest silence measured on a busy connection, lobbies and matches
    /// included, is 30 s for PES 2017 and 2021, 45 s for PES 2013 and 48 s for
    /// PES6 (observed, retail clients, 2026-09-30). The default of two minutes
    /// sits well past those and is what frees the seat of a player whose
    /// connection died without a close; a deployment that sees idle lobby
    /// players dropped should raise it or set zero.
    pub game_idle_secs: u64,
    /// TCP keepalive on game connections: idle seconds before the first
    /// probe. 900; zero turns it off.
    /// It finds a peer that vanished without a close; the silence limit
    /// above still decides when a quiet connection is dropped.
    pub tcp_keepalive_secs: u64,
    /// The fewest characters a partial group search may have; shorter finds
    /// nothing. 1 (any).
    pub group_search_min_chars: usize,
    /// Seconds an HTTP client (discovery, assets, the web panel) has to send
    /// its whole request, and again to take the response. Zero never times
    /// out.
    pub http_request_secs: u64,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_connections: 4096,
            max_connections_per_ip: 64,
            game_idle_secs: 120,
            tcp_keepalive_secs: 900,
            group_search_min_chars: 1,
            http_request_secs: 15,
        }
    }
}

impl LimitsConfig {
    pub fn game_idle(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.game_idle_secs)
    }

    pub fn http_request(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.http_request_secs)
    }
}

/// The web account panel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct WebConfig {
    /// Port for the panel's plain HTTP server. Zero is off, which is the
    /// default: a deployment with no accounts to administer has no reason to
    /// open a port for a panel nobody uses.
    ///
    /// Plain HTTP, like the rest of this project's own services - see
    /// `tools/tls-front/` for putting TLS in front of a port that needs it. The
    /// session cookie is still `HttpOnly` and `SameSite=Strict`; without TLS in
    /// front, that protects against script access and cross-site submission,
    /// not against a network path that can read the cookie in flight, which is
    /// the same trust boundary every other plaintext service here already
    /// assumes.
    pub port: u16,
    /// Address the panel binds, when it should differ from the deployment's
    /// [`Config::bind`]: `127.0.0.1` keeps it to this host, for a panel
    /// reached only through a TLS front or an SSH tunnel. Empty follows
    /// [`Config::bind`].
    pub bind: String,
    /// Mark the session cookie `Secure`, so a browser sends it only over
    /// HTTPS. Off by default, because the panel itself speaks plain HTTP and a
    /// browser never returns a `Secure` cookie to a plain HTTP origin: turning
    /// this on without a TLS front makes logging in impossible. Turn it on
    /// once the panel is reached only through one.
    pub secure_cookie: bool,
    /// How a player's own Steam id claim is checked before it is linked.
    /// `"openid"`, `"none"`, `"exists"`, or `"profile_code"`. See
    /// [`Config::steam_verify_mode`].
    pub steam_verify: String,
    /// The base URL players reach the panel at, such as
    /// `https://pes.example.com`, with no trailing path. "Sign in through
    /// Steam" sends Steam this as the realm and builds the address Steam
    /// returns the browser to from it, so it must be what a browser can
    /// actually open. Empty derives `http://<advertise_ip>:<port>`. See
    /// [`Config::web_public_url`].
    pub public_url: String,
    /// Path to a built `pes-dnshook` DLL for the 32-bit titles (PES5, WE9,
    /// PES6, WE2007, PES 2013, PES 2017), for the account panel's per-game
    /// downloads.
    ///
    /// Built with `cargo build --release -p pes-dnshook --target
    /// i686-pc-windows-gnu`; see `tools/dnshook/README.md`. Empty, the
    /// default, leaves that bitness's folders in the bundle without a DLL -
    /// the config and a README explaining what to build are still included,
    /// since a folder silently missing from the zip looks like a bug rather
    /// than an unfinished deployment.
    pub hook_dll_x86: String,
    /// The same, built for `x86_64-pc-windows-gnu`, for PES 2021.
    pub hook_dll_x64: String,
    /// `fl27-online.dll` (`tools/fl27-online`), which the FL27 download ships
    /// beside the 64-bit hook. Empty, the default, offers no FL27 download.
    pub fl27_dll: String,
    /// Addresses allowed to set `X-Forwarded-For` for this panel: a reverse
    /// proxy terminating TLS in front of it (see `deploy/`), never a browser.
    /// A request whose TCP peer is not in this list gets rate-limited and
    /// banned by its own peer address regardless of what header it sends,
    /// which is what keeps the header from being a way to pick your own key.
    /// Empty, the default, trusts nothing: every request is limited by its
    /// TCP peer, which is a proxy's own address once one is in front and
    /// makes every client behind it share one limiter, failing safe rather
    /// than failing open.
    pub trusted_proxies: Vec<String>,
    /// A domain to send the game's HTTP requests to instead of the
    /// Konami-era names, so a certificate for `*.<this>` verifies. Each name
    /// becomes one label under it with dots as dashes, for example
    /// `pes13-pc-gate-winning-eleven-net.revo.example.com`. Empty, the
    /// default, leaves the names alone. Written into the generated
    /// `pes-dnshook.toml` as `rewrite_suffix`, and used to recognize requests
    /// that arrive under the rewritten names. Needs a wildcard DNS record and
    /// a TLS front for `*.<this>`; see `tools/dnshook/README.md`.
    pub rewrite_suffix: String,
    /// Port the fixed-binary titles' in-game browser is sent to, in place of
    /// [`Self::port`], by the per-game zips' port-80 move. Zero uses
    /// [`Self::port`]. A deployment that fronts the panel with TLS sets a
    /// plain listener that serves only the ranking and group pages here
    /// (`deploy/Caddyfile.compose`), so the client's plain HTTP request on 80
    /// never reaches the rest of the panel. 80 means a reverse proxy already
    /// answers the browser's own port 80 (the host's Caddy serving the public
    /// URL's host name), so the zips move nothing.
    pub browser_port: u16,
    /// Serve the public stats service (`/stats`, `/profiles`,
    /// `/users/online`, `/matches/history`) on this port without a login.
    /// Off by default: it publishes who is online and every result. It never
    /// shows an address. See `crate::web_public`.
    pub public_stats: bool,
    /// New accounts wait for an administrator's approval before they can log
    /// in anywhere (`/admin`, the account page's Approve and Reject). Off by
    /// default.
    pub signup_approval: bool,
    /// Who may register on the panel: `"open"`, `"invite"` (a registration
    /// needs an unused, unexpired invite code made on the admin page) or
    /// `"closed"` (nobody; accounts come only from an administrator or a
    /// game's own first login). **Chosen** names. Anything else is treated as
    /// `"closed"` and logged. The game-side auto-registration that PES 2013
    /// does on a first Konami ID login is a separate path, limited by
    /// `[access]`/`AccountCreation`, and is not gated by this.
    pub registration: String,
    /// Client-reported errors the admin page "Client errors" keeps in memory,
    /// newest last; the oldest is dropped past this. **Chosen**: enough for a
    /// deployment's evening, small enough to be nothing. Zero keeps none.
    pub client_error_ring: usize,
    /// Matches ended early listed on the same page, per kind (before kickoff,
    /// and interrupted after kickoff). **Chosen**. The per-title counts are
    /// not bounded by this.
    pub early_end_list: usize,
    /// A stylesheet URL (a font CDN's `@font-face` CSS) loaded by every page
    /// for the brand text. Empty makes no external request. **Chosen**
    /// default: Quick Express by Gray Graphics from CDNFonts (freeware); the
    /// page head carries a credit as a comment and `/credits` lists it. The font is not
    /// redistributed by this project. An operator who sets another face also
    /// sets `brand_font_credit`.
    pub brand_font_css: String,
    /// Credit text for the brand font, written as an HTML comment in every
    /// page head and listed on `/credits`. Empty uses the built-in credit
    /// when `brand_font_css` is the default URL, and none otherwise.
    pub brand_font_credit: String,
    /// The `font-family` the brand text asks for, ahead of a bold italic
    /// system stack that shows if the stylesheet is blocked.
    pub brand_font_family: String,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            public_stats: false,
            signup_approval: false,
            registration: "open".into(),
            port: 0,
            bind: String::new(),
            secure_cookie: false,
            steam_verify: "openid".into(),
            public_url: String::new(),
            hook_dll_x86: String::new(),
            hook_dll_x64: String::new(),
            fl27_dll: String::new(),
            trusted_proxies: Vec::new(),
            rewrite_suffix: String::new(),
            browser_port: 0,
            client_error_ring: 200,
            early_end_list: 50,
            brand_font_css: "https://fonts.cdnfonts.com/css/quickexpress".into(),
            brand_font_credit: String::new(),
            brand_font_family: "QuickExpress".into(),
        }
    }
}

/// [`WebConfig::registration`], parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationMode {
    Open,
    Invite,
    Closed,
}

impl WebConfig {
    /// [`Self::registration`], parsed. An unknown value is closed: a typo
    /// in a closed-test configuration must not open registration.
    pub fn registration_mode(&self) -> RegistrationMode {
        match self.registration.trim().to_ascii_lowercase().as_str() {
            "open" => RegistrationMode::Open,
            "invite" => RegistrationMode::Invite,
            "closed" => RegistrationMode::Closed,
            other => {
                tracing::warn!(
                    value = other,
                    "unknown [web] registration; registration is closed"
                );
                RegistrationMode::Closed
            }
        }
    }

    /// [`Self::trusted_proxies`], parsed; an entry that does not parse as an
    /// address is reported and skipped rather than refusing to start, the
    /// same rule [`AccessConfig::banned`] uses.
    pub fn trusted_proxy_addrs(&self) -> Vec<IpAddr> {
        self.trusted_proxies
            .iter()
            .filter_map(|a| match a.trim().parse() {
                Ok(ip) => Some(ip),
                Err(_) => {
                    tracing::warn!(address = %a, "not an IP address; not trusted as a proxy");
                    None
                }
            })
            .collect()
    }
}

/// Registration's captcha or proof-of-work gate. See `crate::captcha`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct CaptchaConfig {
    /// `"none"` (the default), `"hcaptcha"`, `"turnstile"`, or `"pow"`.
    pub provider: String,
    /// The provider's public site key, sent to the browser. Meaningless for
    /// `"none"` and `"pow"`.
    pub site_key: String,
    /// The provider's secret key, used only in the server-to-server
    /// verification call this project makes to hCaptcha's or Turnstile's own
    /// API - never sent to a browser. Empty leaves the provider unreachable,
    /// which [`crate::captcha::verify`] treats as a hard refusal rather than
    /// skipping the check, since a configured provider with no secret is a
    /// deployment mistake, not "off".
    pub secret_key: String,
    /// Leading zero bits a `"pow"` solution must have. **Chosen**: 18 bits
    /// costs a browser's `crypto.subtle` a few hundred milliseconds on
    /// ordinary hardware (observed, this project's own measurement) and costs
    /// a scripted registration flood the same multiplied by however many
    /// accounts it wants, with no server-side cost either way beyond one
    /// HMAC per attempt.
    pub pow_difficulty: u32,
}

impl Default for CaptchaConfig {
    fn default() -> Self {
        Self {
            provider: "none".into(),
            site_key: String::new(),
            secret_key: String::new(),
            pow_difficulty: 18,
        }
    }
}

/// SMTP for email verification and password-reset links. See `crate::mail`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct EmailConfig {
    /// Master switch. Both email verification and password-reset-by-email
    /// are unreachable while this is `false`, whatever else is set - so a
    /// deployment mid-configuration never half-sends mail.
    pub enabled: bool,
    pub smtp_host: String,
    #[serde(default = "default_smtp_port")]
    pub smtp_port: u16,
    /// Empty sends no `AUTH PLAIN` at all. See `crate::mail`.
    pub smtp_user: String,
    pub smtp_pass: String,
    /// The address mail claims to be from.
    pub from_address: String,
    /// Whether a fresh registration must verify its email before it can log
    /// into the panel. Registration itself always succeeds once an address
    /// is accepted as well-formed; this only gates the panel session - a
    /// game login is a different credential entirely and is never blocked by
    /// this (see `docs/security.md`).
    pub require_verification: bool,
    /// The key [`crate::tokens`] signs verification and reset links with.
    /// **Required** for either feature: empty leaves both routes refusing
    /// every token as unverifiable, logged once at startup, rather than
    /// minting a per-process secret that would invalidate every outstanding
    /// link on every restart without saying so.
    pub token_secret: String,
    /// How this client secures the SMTP connection. See `crate::mail`.
    ///
    /// **Chosen: defaults to `none`**, for backward compatibility - every
    /// deployment configured before this existed pointed `smtp_host` at a
    /// local relay speaking plain SMTP (the only mode this client had), and
    /// defaulting to `starttls` would silently start requiring a capability
    /// that relay may not offer, turning a working deployment into one that
    /// fails every send at the next restart. A deployment pointing directly
    /// at a remote relay (`smtp.gmail.com:587`, for instance) sets this to
    /// `starttls` explicitly.
    pub tls: SmtpTls,
}

fn default_smtp_port() -> u16 {
    587
}

/// How [`crate::mail::send`] secures its connection to `smtp_host`.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SmtpTls {
    /// Plain SMTP, the whole connection. Correct for a local relay
    /// (Postfix, msmtp) that does its own outbound TLS hop, which is the
    /// architecture `crate::mail`'s module doc describes.
    #[default]
    None,
    /// `EHLO`, then `STARTTLS`, then a TLS handshake and a second `EHLO`
    /// inside it (RFC 3207). The common mode for a remote relay on 587.
    Starttls,
    /// TLS from the first byte, before any SMTP greeting is read - the
    /// legacy "SMTPS" convention on port 465 (RFC 8314).
    Tls,
}

impl Default for EmailConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            smtp_host: String::new(),
            smtp_port: default_smtp_port(),
            smtp_user: String::new(),
            smtp_pass: String::new(),
            from_address: String::new(),
            require_verification: false,
            token_secret: String::new(),
            tls: SmtpTls::default(),
        }
    }
}

/// Which channels an account notification tries, and in what order. See
/// `pes_server::notify`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct NotifyConfig {
    /// `"game"`, `"email"`, `"webhook"`, tried in that order. Empty (the
    /// default) resolves through [`Config::notify_channels`] instead of
    /// meaning "no channel" - see that method.
    pub channels: Vec<String>,
    /// Where [`pes_server::notify::WebhookNotifier`] posts. Empty means the
    /// webhook channel is skipped even if `channels` names it, which is this
    /// feature's off-by-default state: nothing here invents a destination.
    pub webhook_url: String,
}

/// One channel `pes_server::notify::NotifierChain` can be built from. See
/// [`Config::notify_channels`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyChannel {
    Game,
    Email,
    Webhook,
}

impl Config {
    /// [`NotifyConfig::channels`] resolved to a concrete, ordered list.
    ///
    /// An explicit, non-empty `channels` is used exactly as given - an
    /// operator who named a channel gets that channel, whether or not it
    /// ends up able to deliver anything (`webhook` with no
    /// `webhook_url` set is silently skipped further down the pipeline,
    /// same as it always was for an unconfigured feature in this project).
    ///
    /// Left empty, this preserves what a deployment did before this existed:
    /// `[email]` configured meant every verification and reset went out by
    /// mail and nothing else, so the default here is `[email]` under that
    /// condition and `[game]` otherwise, which is what lets a deployment
    /// with no mail server still get a courtesy notice in-game (see
    /// `pes_server::notify`'s module doc for why that courtesy never carries
    /// the credential itself).
    pub fn notify_channels(&self) -> Vec<NotifyChannel> {
        let raw: Vec<&str> = if self.notify.channels.is_empty() {
            if self.email.enabled {
                vec!["email"]
            } else {
                vec!["game"]
            }
        } else {
            self.notify.channels.iter().map(String::as_str).collect()
        };
        raw.into_iter()
            .filter_map(|c| match c {
                "game" => Some(NotifyChannel::Game),
                "email" => Some(NotifyChannel::Email),
                // Named but nothing to post to: dropped here rather than
                // built into a `WebhookNotifier` that always answers "no
                // webhook url configured", which is one extra layer of
                // indirection to reach a conclusion this method already has
                // everything it needs to draw.
                "webhook" if self.notify.webhook_url.is_empty() => {
                    tracing::warn!(
                        "[notify] channels names \"webhook\" but webhook_url is empty; skipped"
                    );
                    None
                }
                "webhook" => Some(NotifyChannel::Webhook),
                other => {
                    tracing::warn!(channel = other, "unknown [notify] channel; skipped");
                    None
                }
            })
            .collect()
    }
}

/// How hard the panel checks a player's own claim to a SteamID64 before
/// linking it to their account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SteamVerifyMode {
    /// Link only an id Steam itself vouches for, through "Sign in through
    /// Steam" (OpenID 2.0). There is no text box; see `crate::steam_openid`.
    OpenId,
    /// Take the id at its word. The panel never fetches Steam at all.
    None,
    /// Refuse an id with no Steam profile behind it; accept one that has
    /// one, unverified beyond that - anyone can type anyone's public id.
    Exists,
    /// Refuse until the player proves control of the profile by placing a
    /// short-lived code somewhere Steam shows it back.
    ProfileCode,
}

impl SteamVerifyMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "openid" => Some(Self::OpenId),
            "none" => Some(Self::None),
            "exists" => Some(Self::Exists),
            "profile_code" => Some(Self::ProfileCode),
            _ => None,
        }
    }
}

/// One game's CD key: a row on the account page, and the `[[registry]]`
/// entries the downloaded `pes-dnshook.toml` gets once a key is linked.
///
/// Every string value in `values` and `defaults` has `%CD_KEY%` replaced
/// with the key exactly as the player typed it. `%GAME_DIR%` and
/// `%GAME_DRIVE%` are left for the hook, which fills them in on the player's
/// machine.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CdKeyConfig {
    /// The title the row belongs to, as in `[[titles]]`. The row shows when
    /// this deployment serves it, and names the key in storage.
    pub game: String,
    /// What the account page calls it.
    pub label: String,
    /// The game's own login is built from its CD key (the PES5/PES6 family),
    /// so a login digest is stored with it.
    #[serde(default)]
    pub login_digest: bool,
    /// The shape a typed key must have before it is stored. Ignored when
    /// `login_digest` is set (that path has its own check).
    #[serde(default)]
    pub format: KeyFormat,
    #[serde(default)]
    pub registry: Vec<RegistryTemplate>,
}

/// The character set and grouping of a disc serial, as the installed
/// registry holds it.
///
/// The check is format-only (CHOSEN): the character set and grouping come
/// from the `code` values of real installs (OBSERVED), but no title's own
/// serial check outside PES5 has been read from its client, so a key of the
/// right shape that the game would reject is stored all the same. The game
/// then reports its own refusal, which is the only authority on that.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum KeyFormat {
    /// Stored as typed. Only for a deployment's own `[[cd_keys]]` entries
    /// that name no format.
    #[default]
    Any,
    /// Twenty letters and digits, stored upper case without separators
    /// (PES 2008's registry holds its code that way, OBSERVED).
    Compact20,
    /// Twenty letters and digits, stored upper case as five groups of four
    /// joined by dashes (PES 2009 to 2014's registry holds the code that
    /// way, OBSERVED). Typed with or without the dashes.
    Grouped5x4,
}

impl KeyFormat {
    /// The key as it is stored, or `None` when `typed` does not fit.
    pub fn normalise(self, typed: &str) -> Option<String> {
        if self == Self::Any {
            return Some(typed.to_string());
        }
        let key: String = typed
            .trim()
            .chars()
            .filter(|c| *c != '-' && *c != ' ')
            .collect::<String>()
            .to_ascii_uppercase();
        let fits = key.len() == 20
            && key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
        if !fits {
            return None;
        }
        Some(match self {
            Self::Grouped5x4 => key
                .as_bytes()
                .chunks(4)
                .map(|c| std::str::from_utf8(c).expect("ascii"))
                .collect::<Vec<_>>()
                .join("-"),
            _ => key,
        })
    }
}

/// One `[[registry]]` entry for the hook, as a template.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RegistryTemplate {
    pub key: String,
    /// Answered whatever the machine has.
    #[serde(default)]
    pub values: toml::Table,
    /// Answered only where the machine's own key lacks them.
    #[serde(default)]
    pub defaults: toml::Table,
}

/// The `[[cd_keys]]` the repository's own `revoserver.toml` ships, which is
/// where every game's definition lives.
#[cfg(test)]
pub(crate) fn shipped_cd_keys() -> Vec<CdKeyConfig> {
    Config::from_toml(include_str!("../../../revoserver.toml"))
        .expect("the shipped config parses")
        .cd_keys
}

/// The `/launcher/*` registration endpoints a client's hook or launcher calls
/// to bind a signing key to a Steam id.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LauncherConfig {
    /// Answer `GET /launcher/status`. It tells whoever asks whether a public
    /// Steam id has an account here (CHOSEN trade-off), so an operator can turn
    /// it off; it then answers 404 and a client opens the browser only when it
    /// has no key file.
    pub status_endpoint: bool,
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            status_endpoint: true,
        }
    }
}

/// How game logins resolve to accounts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct AuthConfig {
    /// `"open"` or `"registered"`. See [`pes_identity::AuthMode`].
    ///
    /// A string rather than the enum itself so a typo is caught with the rest
    /// of the configuration's own validation, at [`Config::auth_mode`], instead
    /// of by whatever `serde` error a bare enum would produce.
    pub mode: String,
    /// `"open"` or `"linked"`: whether a PES 2017/2021 login may name a
    /// SteamID64 no panel account has linked.
    ///
    /// `"bound"` is `"linked"` plus a required signed login: every login
    /// must carry a valid `NSID1` or `NSID2` ticket for its id, so a plain
    /// claim is refused. See `pes_identity::signed`.
    ///
    /// `"open"`, the default, follows [`Self::mode`]. `"linked"` refuses an
    /// unlinked id and creates no account for it, whatever `mode` says, and
    /// leaves every other title's login alone. The id is still the one the
    /// client claims: validating the session ticket with Steam's
    /// `ISteamUserAuth` needs the game publisher's Web API key, which an
    /// operator cannot obtain (chosen: that route is out), so this option
    /// stops strangers, not someone who knows a linked player's id. A link is
    /// made through the panel's Steam OpenID flow, which does prove the
    /// account. See [`Config::steam_auth_mode`].
    pub steam_login: String,
    /// A Steam Web API publisher key, for validating a PES 2017/2021 login
    /// ticket against Steam rather than trusting the SteamID a client sends
    /// alongside it.
    ///
    /// Empty by default, which is not a missing feature so much as an honest
    /// account of what this project can build without a live Steam
    /// integration to capture against: a ticket is validated by posting it to
    /// `ISteamUserAuth/AuthenticateUserTicket`, over HTTPS, and this workspace
    /// has no HTTP client and no TLS stack in its own dependency tree. Setting
    /// this key does not turn validation on by itself; it is read and reported
    /// once something calls `pes_identity::SteamValidating` with a validator
    /// built from it, which nothing here does yet. Until then a PES
    /// 2017/2021 login is accepted on the SteamID it presents, unchecked
    /// against Steam - the same trust level this project has always given it,
    /// named explicitly rather than left implicit.
    pub steam_api_key: String,
    /// New accounts the whole server may create in an hour, through the web
    /// panel's registration and PES 2013's open-mode login together. Zero, the
    /// default, is no server-wide cap; each address is still held to
    /// `pes_service_gate::limit::AccountCreation::PER_IP_PER_HOUR` either way.
    pub max_new_accounts_per_hour: u32,
    /// How far, in seconds, a non-Steam client's ticket time may be from the
    /// server's clock. CHOSEN, 600. See `pes_identity::nonsteam`.
    pub nonsteam_window_secs: u64,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            mode: "open".into(),
            steam_login: "open".into(),
            steam_api_key: String::new(),
            max_new_accounts_per_hour: 0,
            nonsteam_window_secs: pes_identity::nonsteam::DEFAULT_WINDOW_SECS,
        }
    }
}

impl Config {
    /// The write-ahead log's path, derived from the database's when unset.
    ///
    /// `None` when no database is configured, because a log with nothing
    /// draining it grows without limit.
    pub fn event_log_path(&self) -> Option<std::path::PathBuf> {
        if self.database.is_empty() {
            return None;
        }
        if !self.event_log.is_empty() {
            return Some(self.event_log.clone().into());
        }
        // `.events`, not `.wal`. SQLite keeps its own write-ahead file beside
        // the database as `<name>-wal`, and two files a hyphen apart with
        // different owners and different formats is a trap for whoever next
        // has to decide which one is safe to delete.
        Some(std::path::PathBuf::from(format!(
            "{}.events",
            self.database
        )))
    }

    /// Parse [`AuthConfig::mode`], or say why it will not parse.
    pub fn auth_mode(&self) -> Result<pes_identity::AuthMode, ConfigError> {
        pes_identity::AuthMode::parse(&self.auth.mode)
            .ok_or_else(|| ConfigError::UnknownAuthMode(self.auth.mode.clone()))
    }

    /// The mode PES 2017 and PES 2021 logins are checked in: `auth.mode`
    /// unless `auth.steam_login = "linked"`, which is always
    /// [`pes_identity::AuthMode::Registered`].
    pub fn steam_auth_mode(&self) -> Result<pes_identity::AuthMode, ConfigError> {
        match self.auth.steam_login.trim().to_ascii_lowercase().as_str() {
            "open" => self.auth_mode(),
            "linked" | "bound" => Ok(pes_identity::AuthMode::Registered),
            _ => Err(ConfigError::UnknownSteamLogin(
                self.auth.steam_login.clone(),
            )),
        }
    }

    /// Whether `auth.steam_login = "bound"`: every PES 2015 to PES 2021 login
    /// must carry a verified signed ticket. The mode it is checked in is
    /// [`Self::steam_auth_mode`]'s `Registered`: a key is bound only to an id
    /// already linked to an account.
    pub fn steam_login_bound(&self) -> bool {
        self.auth.steam_login.trim().eq_ignore_ascii_case("bound")
    }

    /// Parse [`WebConfig::steam_verify`], or say why it will not parse.
    pub fn steam_verify_mode(&self) -> Result<SteamVerifyMode, ConfigError> {
        SteamVerifyMode::parse(&self.web.steam_verify)
            .ok_or_else(|| ConfigError::UnknownSteamVerifyMode(self.web.steam_verify.clone()))
    }

    /// [`WebConfig::public_url`] without a trailing `/`, or the panel's own
    /// address on [`Self::advertise_ip`] when it is unset.
    ///
    /// Never taken from a request's `Host` header: a return address a
    /// visitor can choose is one an attacker can point somewhere else.
    pub fn web_public_url(&self) -> String {
        let configured = self.web.public_url.trim().trim_end_matches('/');
        if !configured.is_empty() {
            return configured.to_string();
        }
        match self.advertise_ip.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V6(ip)) => format!("http://[{ip}]:{}", self.web.port),
            _ => format!("http://{}:{}", self.advertise_ip, self.web.port),
        }
    }

    /// The name players' hook configuration points at: `advertise_host` if
    /// set, else the host of `[web] public_url` when that is a DNS name (not
    /// an IP literal, not `localhost`), else `advertise_ip`, so a deployment
    /// with neither behaves exactly as it did before the setting existed.
    pub fn advertise_host(&self) -> String {
        let explicit = self.advertise_host.trim().trim_end_matches('.');
        if !explicit.is_empty() {
            return explicit.to_ascii_lowercase();
        }
        public_url_dns_name(&self.web.public_url).unwrap_or_else(|| self.advertise_ip.clone())
    }

    /// [`Self::web_public_url`] with no port, for the fixed-binary titles'
    /// in-game browser. A PES6 client looks the whole `host:port` of a page's
    /// URL up as a host name, so a port in it makes the page unreachable
    /// (observed: a PES6 client asked its resolver for "192.168.0.149:8080").
    /// The client's hook moves port 80 to the panel's own port instead; see
    /// `crate::client_config`.
    pub fn web_browser_base(&self) -> String {
        let url = self.web_public_url();
        let (scheme, rest) = url.split_once("://").unwrap_or(("http", url.as_str()));
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, ""),
        };
        let host = match authority.rfind(':') {
            // A bracketed IPv6 address keeps its colons; only a port after
            // the closing bracket, or after a plain host, is dropped.
            Some(i) if !authority[i..].contains(']') => &authority[..i],
            _ => authority,
        };
        // The client speaks plain HTTP over its own socket (READ,
        // `docs/pes5-pes6-parity.md`, "The ranking pages"), so an https
        // panel address is offered as http: its request on 80 is what the
        // browser listener answers. CHOSEN; the client's scheme parsing is
        // not read.
        let _ = scheme;
        format!("http://{host}{path}")
    }

    /// Resolve [`Self::stun_alternate`] against the primary address.
    ///
    /// Returns `None` when nothing is configured. An unparseable value is an
    /// error rather than a silent `None`, because announcing no alternate and
    /// meaning to announce one produces exactly the symptom this setting
    /// exists to fix.
    pub fn alternate(
        &self,
        primary: std::net::SocketAddr,
    ) -> Result<Option<std::net::SocketAddr>, String> {
        let text = self.stun_alternate.trim();
        if text.eq_ignore_ascii_case("none") {
            return Ok(None);
        }
        if text.is_empty() {
            return primary
                .port()
                .checked_add(1)
                .map(|port| Some(std::net::SocketAddr::new(primary.ip(), port)))
                .ok_or_else(|| "stun_port 65535 has no port above it".to_string());
        }
        if let Some(port) = text.strip_prefix(':') {
            let port: u16 = port
                .parse()
                .map_err(|_| format!("stun_alternate: {text:?} is not a port"))?;
            return Ok(Some(std::net::SocketAddr::new(primary.ip(), port)));
        }
        text.parse()
            .map(Some)
            .map_err(|_| format!("stun_alternate: {text:?} is not an address:port"))
    }

    /// Determine if the advertise_ip is configured for public use.
    ///
    /// Returns true if advertise_ip represents a public address (not private,
    /// loopback, link-local, or "auto"). Returns false for private addresses
    /// per RFC 1918 (10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16), loopback
    /// (127.0.0.0/8, ::1), link-local (169.254.0.0/16, fe80::/10), and private
    /// unicast (fc00::/7). "auto" counts as public because it will be resolved
    /// to a public address.
    pub fn advertise_ip_is_public(&self) -> bool {
        let addr_str = self.advertise_ip.trim();

        // "auto" is treated as public because it will be resolved to a public address
        if addr_str.eq_ignore_ascii_case("auto") {
            return true;
        }

        // Try to parse as an IP address
        match addr_str.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ipv4)) => {
                // Check for RFC 1918 private ranges
                if ipv4.is_private() {
                    return false;
                }
                // Check for loopback
                if ipv4.is_loopback() {
                    return false;
                }
                // Check for link-local (169.254.0.0/16)
                if ipv4.is_link_local() {
                    return false;
                }
                true
            }
            Ok(std::net::IpAddr::V6(ipv6)) => {
                // Check for loopback
                if ipv6.is_loopback() {
                    return false;
                }
                // Check for link-local
                if ipv6.is_unicast_link_local() {
                    return false;
                }
                // Check for private unicast (fc00::/7)
                if ipv6.is_unique_local() {
                    return false;
                }
                true
            }
            Err(_) => {
                // If it doesn't parse as an IP, treat it as public (conservative
                // approach - don't assume it's safe unless we can verify it's private)
                true
            }
        }
    }

    /// Check if test aids are active in the configuration or environment.
    ///
    /// Returns a list of active test aid names, or an empty list if none are active.
    pub fn active_test_aids(&self) -> Vec<&'static str> {
        let mut aids = Vec::new();

        if std::env::var("PES21_PHANTOMS").is_ok() {
            aids.push("PES21_PHANTOMS");
        }
        if std::env::var("PES21_VARIANT").is_ok() {
            aids.push("PES21_VARIANT");
        }
        if std::env::var("PES21_TEAM_DATA_DIR").is_ok() {
            aids.push("PES21_TEAM_DATA_DIR");
        }
        if self.pes2013.phantom_session_members {
            aids.push("phantom_session_members");
        }

        aids
    }
}

/// What a deployment chooses about the relay.
///
/// The whole thing is off unless `enabled` is set, and an account still has to
/// opt in, so a deployment that fills this in and forgets to flag any account
/// pays for a few bound sockets and nothing else.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct RelayConfig {
    pub enabled: bool,
    /// Address handed to clients as the relay endpoint.
    ///
    /// Empty means the deployment's `advertise_ip`, which is right whenever the
    /// relay and the lobby are the same machine. It is separate because they
    /// need not be: match traffic is the one thing here with real bandwidth cost,
    /// and moving it to a host with the bandwidth to spare is the obvious answer.
    pub advertise_ip: String,
    /// Interface the relay's own sockets bind. Empty means every interface.
    pub bind: String,
    /// UDP ports the relay may use, inclusive.
    ///
    /// Two per relayed pair, so a room of four playing relayed costs six. Sized
    /// as a range rather than a count because an operator has to open these on a
    /// firewall, and a range is what a firewall rule takes.
    pub port_first: u16,
    pub port_last: u16,
    /// Pairs kept bound and ready.
    ///
    /// Allocating binds sockets, which is I/O, and the code that needs an
    /// allocation runs on the World turn, which does none. So they are bound in
    /// advance. A deployment that runs out introduces the players directly and
    /// counts it; see `pes_runtime::relay`.
    pub ready: usize,
    /// Concurrent relayed pairs allowed. Zero means the built-in default.
    pub max_pairs: usize,
    /// Relay a match automatically when a participant's own NAT-type report
    /// says its client would not accept the other side as a peer at all, on
    /// top of any account opted in by hand.
    ///
    /// Still opt-in at the deployment level (`enabled` above has to be set
    /// too), so an operator who has not provisioned relay bandwidth is never
    /// surprised by traffic this flag alone did not ask for. See
    /// `pes_world::model::NtlAddresses::client_would_reject_peer` for what the
    /// decision rests on, and `docs/networking.md` for the title-by-title
    /// caveats.
    pub auto_by_nat_type: bool,
    /// Give a room's relay pairs back when a match in it ends, instead of when
    /// the room closes, a player leaves or the relay's idle sweep reclaims
    /// them. Off by default (CHOSEN): nothing read from a client says it asks
    /// for fresh endpoints before a second match in the same room. See
    /// `pes_runtime::relay::RelayRouter::with_release_on_match_end`.
    pub release_on_match_end: bool,
    /// Hand PES5/PES6 peers the address a player's connection came from
    /// instead of the one its client reported in `0x4202`, where the
    /// connection's address is routable. Off by default. See
    /// `pes_era_fixedbinary::Pes6Profile::with_observed_address`.
    pub observed_address: bool,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            advertise_ip: String::new(),
            bind: String::new(),
            // A block clear of both the registered range and the ephemeral range
            // Linux hands out, so it can be opened on a firewall without
            // colliding with something the machine allocates on its own.
            port_first: 30000,
            port_last: 30999,
            ready: pes_relay::DEFAULT_READY,
            max_pairs: 0,
            auto_by_nat_type: false,
            release_on_match_end: false,
            observed_address: false,
        }
    }
}

/// PES4's pairing service, and the relay pairs it hands out.
///
/// PES4 has no server: two clients talk peer to peer over UDP, the joiner
/// dialling the host's IPv4 address (`docs/pes4-network.md`). The hook in each
/// client (`tools/dnshook`, `[pes4]`) asks this UDP port with a code both
/// players agreed on and its role, and once both have asked each is given one
/// end of a relay pair (`pes_relay::rendezvous`, whose text protocol is
/// CHOSEN). Its own relay and port range, apart from `[relay]`, because the
/// lobby's relay is handed out by the World and this one by a code. Off by
/// default.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Pes4Config {
    pub enabled: bool,
    /// UDP port of the pairing service. No default: it is the one address
    /// every PES4 player's hook config names.
    pub port: u16,
    /// Interface the pairing service and the relay bind. Empty means every
    /// interface.
    pub bind: String,
    /// Address handed out as the relay's. Empty means the deployment's
    /// `advertise_ip`. With `expect_source`, it should be the address players
    /// reach the pairing service at too, since each side is accepted only
    /// from the address it asked from.
    pub advertise_ip: String,
    /// UDP ports the relay may use, inclusive, two per match.
    pub relay_port_first: u16,
    pub relay_port_last: u16,
    /// Accept each side of a pair only from the address that asked for it.
    pub expect_source: bool,
}

impl Default for Pes4Config {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 0,
            bind: String::new(),
            advertise_ip: String::new(),
            // Clear of `[relay]` (30000-30999) and `[turn]` (32000-32199).
            relay_port_first: 31000,
            relay_port_last: 31199,
            expect_source: true,
        }
    }
}

impl Pes4Config {
    /// The pairing service's bind address, the relay's bind address and the
    /// relay's advertised address, or what is wrong. Checked at start-up.
    pub fn resolve(
        &self,
        deployment_advertise: &str,
    ) -> Result<(std::net::SocketAddr, IpAddr, IpAddr), ConfigError> {
        if self.port == 0 {
            return Err(ConfigError::Pes4Port);
        }
        if self.relay_port_first == 0 || self.relay_port_first > self.relay_port_last {
            return Err(ConfigError::Pes4PortRange {
                first: self.relay_port_first,
                last: self.relay_port_last,
            });
        }
        let bind = parse_bind("pes4.bind", &self.bind)?;
        let advertise = if self.advertise_ip.trim().is_empty() {
            deployment_advertise
        } else {
            self.advertise_ip.trim()
        };
        let advertise: IpAddr = advertise.parse().map_err(|_| ConfigError::RelayAddress {
            value: advertise.to_string(),
        })?;
        Ok((std::net::SocketAddr::new(bind, self.port), bind, advertise))
    }
}

/// A diagnostic endpoint for the game relay PES 2021 co-op asks for.
///
/// A co-op group's peer records carry no addresses (the client's co-op pushes
/// never fill them, `docs/pes2021-coop.md`), so its session can only be meant
/// for the relay mode of `CMD_GET_GAMERELAY` (`game_sycom:"SC"`). What the
/// client sends to that relay is not known. With this on, `/gamerelay` answers
/// `SC` for a player in a co-op group or room, naming a UDP port that logs
/// every datagram and echoes nothing, so a run captures the client's first
/// bytes. Off by default; no live client is affected.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
#[derive(Default)]
pub struct RelayProbeConfig {
    pub enabled: bool,
    /// UDP port, advertised to the client and bound here.
    pub port: u16,
    /// Address advertised to the client. Empty means the deployment's
    /// `advertise_ip`.
    pub host: String,
    /// Interface to bind. Empty means every interface.
    pub bind: String,
}

impl RelayProbeConfig {
    /// The advertised host and the address to bind, or what is wrong. Checked
    /// at start-up.
    pub fn resolve(
        &self,
        deployment_advertise: &str,
    ) -> Result<(String, std::net::SocketAddr), ConfigError> {
        if self.port == 0 {
            return Err(ConfigError::RelayProbePort);
        }
        let bind = parse_bind("relay_probe.bind", &self.bind)?;
        let host = if self.host.trim().is_empty() {
            deployment_advertise
        } else {
            self.host.trim()
        };
        Ok((host.to_string(), std::net::SocketAddr::new(bind, self.port)))
    }
}

/// A forwarding relay for the client-server match mode (`game_sycom:"SC"`)
/// of `CMD_GET_GAMERELAY`.
///
/// With it on, `/gamerelay` names, for each PES 2021 co-op player (and with
/// `quick_match` also each quick-match player) whose pairing has been
/// rendered, a UDP port of this server given to that player's match, and the
/// PES 2017 gate's `CMD_GET_GAMERELAY` names one for each player in a Team
/// Play room, the room's (`docs/pes2017-team-play-lobby.md`). With
/// `mode = "terminate"` (the default) the port is the server end of each
/// client's link, read from the client (`docs/konami-game-relay.md`): it
/// answers the key exchange and the connection handshake, hands out the msp
/// member list on `member_list_stream`, and relays msp data between the
/// members. `mode = "forward"` passes every datagram verbatim to the port's
/// other senders, which retail clients reject (both open the connection) and
/// is kept for capturing them. Off by default; with it off, `[relay_probe]`
/// behaves as before.
///
/// The client sends from its game socket bound to its LAN interface, so
/// `host` must be an address that interface reaches, which a container
/// address is not.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct GameRelayConfig {
    pub enabled: bool,
    /// Address advertised to the client as `ip_addr`. Empty means the
    /// deployment's `advertise_ip`.
    pub host: String,
    /// Interface to bind. Empty means every interface.
    pub bind: String,
    /// UDP ports, one per match while it is live.
    pub port_first: u16,
    pub port_last: u16,
    /// Seconds a match's port may go without a datagram before it is freed.
    pub idle_secs: u64,
    /// Also relay quick matches, which otherwise stay peer to peer.
    pub quick_match: bool,
    /// `terminate` or `forward`.
    pub mode: String,
    /// The msp port, which is also its lltcp stream, that the member list
    /// and relayed data go on: 5, READ from the client (the port it opens
    /// with `80 05` on stream 1). A setting only to follow a client build
    /// that opens another port.
    pub member_list_stream: u8,
    /// Seconds an established link may go without a datagram before it is
    /// forgotten with its node and queued items. CHOSEN 20.
    pub link_idle_secs: u64,
    /// Seconds a link that never finished its key exchange, or has closed,
    /// may stay. CHOSEN 10.
    pub half_open_secs: u64,
    /// Links one source address may hold on one match's port; 0 is no
    /// limit. CHOSEN 8.
    pub links_per_ip: usize,
    /// Datagrams a second one open link may send; 0 is no limit. CHOSEN 400
    /// (a client sends 53 to 60).
    pub link_rate: u32,
    /// Datagrams a second one source address may send that belong to no open
    /// link; 0 is no limit. CHOSEN 50.
    pub stray_rate: u32,
}

impl Default for GameRelayConfig {
    /// CHOSEN: 41000-41099 sits beside nothing else this server binds; two
    /// minutes of silence outlasts the client's 30-second relay check and any
    /// pause between the pairing and the first datagram seen so far.
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            bind: String::new(),
            port_first: 41000,
            port_last: 41099,
            idle_secs: 120,
            quick_match: false,
            mode: "terminate".into(),
            member_list_stream: 5,
            link_idle_secs: 20,
            half_open_secs: 10,
            links_per_ip: 8,
            link_rate: 400,
            stray_rate: 50,
        }
    }
}

/// How a match's relay port treats datagrams; see [`GameRelayConfig::mode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameRelayMode {
    Terminate,
    Forward,
}

impl GameRelayConfig {
    /// The configured mode, or what is wrong. Checked at start-up.
    pub fn relay_mode(&self) -> Result<GameRelayMode, ConfigError> {
        match self.mode.trim() {
            "" | "terminate" => {}
            "forward" => return Ok(GameRelayMode::Forward),
            other => return Err(ConfigError::GameRelayMode(other.to_string())),
        }
        if self.member_list_stream > 15 {
            return Err(ConfigError::GameRelayStream(self.member_list_stream));
        }
        Ok(GameRelayMode::Terminate)
    }

    /// The advertised host and the address to bind, or what is wrong. Checked
    /// at start-up.
    pub fn resolve(&self, deployment_advertise: &str) -> Result<(String, IpAddr), ConfigError> {
        if self.port_first == 0 || self.port_first > self.port_last {
            return Err(ConfigError::GameRelayPortRange {
                first: self.port_first,
                last: self.port_last,
            });
        }
        if self.idle_secs == 0 {
            return Err(ConfigError::GameRelayIdle);
        }
        if self.link_idle_secs == 0 || self.half_open_secs == 0 {
            return Err(ConfigError::GameRelayLinkIdle);
        }
        let bind = parse_bind("game_relay.bind", &self.bind)?;
        let host = if self.host.trim().is_empty() {
            deployment_advertise
        } else {
            self.host.trim()
        };
        Ok((host.to_string(), bind))
    }
}

/// A TURN server (RFC 5766, over UDP, TLS and DTLS), for the peer links PES
/// 2021 builds.
///
/// With it on, `CMD_GET_TURN_SERVER_LIST` names this server with a login for
/// the asking player, the client allocates a relayed address here, and
/// `CMD_SEND_TURN_ADDRESS_DATA` carries that address to the room's other
/// players. Co-op members arrive with no peer addresses, so this is the path
/// that needs none; quick match behind a NAT that blocks direct UDP can use it
/// too. Off by default. `docs/konami-turn.md` says what is READ from the client
/// and what a first live run must check.
///
/// The client binds its UDP sockets to its LAN interface, so `host` must be an
/// address that interface reaches, which the container address is not. The
/// client reaches the server over TLS on `tls_port`, then allocates again
/// over DTLS on UDP at the port the TLS reply names, which is `tls_port`
/// (OBSERVED), so keep `tls_port` equal to `port`. The relayed side is UDP
/// from the relay range.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct TurnConfig {
    pub enabled: bool,
    /// Control port, advertised to the client and bound here. 3478 is the
    /// registered TURN port.
    pub port: u16,
    /// TCP port of the TLS listener, advertised as the list's `tls_port`.
    /// 0 means the same number as `port`; TCP and UDP can share it, and
    /// the client's DTLS step needs them to.
    pub tls_port: u16,
    /// PEM certificate chain and private key for the TLS listener. Both empty
    /// means a self-signed certificate generated at start-up for `host`,
    /// which the client accepts (OBSERVED with an RSA one; the generated key
    /// is ECDSA). Set both or neither. DTLS uses the same pair when the key
    /// is ECDSA, and a generated ECDSA certificate otherwise, because its
    /// library cannot sign with RSA.
    pub tls_cert: String,
    pub tls_key: String,
    /// Host advertised to clients, and named in every relayed address. Empty
    /// means the deployment's `advertise_ip`.
    pub host: String,
    /// Interface to bind. Empty means every interface.
    pub bind: String,
    /// UDP ports the relay sockets may use, inclusive. One per allocation.
    pub relay_port_first: u16,
    pub relay_port_last: u16,
    pub realm: String,
    /// Keys the logins handed to players. Empty means a random one per start,
    /// which only costs a player in the middle of a session its allocation.
    pub secret: String,
    /// How long a handed-out login stays valid, seconds.
    pub credential_ttl_secs: u64,
    pub max_allocations: usize,
}

impl Default for TurnConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 3478,
            tls_port: 0,
            tls_cert: String::new(),
            tls_key: String::new(),
            host: String::new(),
            bind: String::new(),
            relay_port_first: 32000,
            relay_port_last: 32199,
            realm: "pes".into(),
            secret: String::new(),
            credential_ttl_secs: 3600,
            max_allocations: 256,
        }
    }
}

impl TurnConfig {
    /// The advertised host, the control address to bind and the interface the
    /// relay sockets bind, or what is wrong. Checked at start-up.
    pub fn resolve(
        &self,
        deployment_advertise: &str,
    ) -> Result<(String, std::net::SocketAddr), ConfigError> {
        if self.port == 0 {
            return Err(ConfigError::TurnPort);
        }
        if self.relay_port_first > self.relay_port_last {
            return Err(ConfigError::TurnPortRange {
                first: self.relay_port_first,
                last: self.relay_port_last,
            });
        }
        if self.tls_cert.trim().is_empty() != self.tls_key.trim().is_empty() {
            return Err(ConfigError::TurnTlsFiles);
        }
        let bind = parse_bind("turn.bind", &self.bind)?;
        let host = if self.host.trim().is_empty() {
            deployment_advertise
        } else {
            self.host.trim()
        };
        Ok((host.to_string(), std::net::SocketAddr::new(bind, self.port)))
    }

    /// The TLS listener's port.
    pub fn tls_port(&self) -> u16 {
        if self.tls_port == 0 {
            self.port
        } else {
            self.tls_port
        }
    }
}

impl Config {
    /// The address every listener binds. See [`Config::bind`].
    pub fn bind_addr(&self) -> Result<IpAddr, ConfigError> {
        parse_bind("bind", &self.bind)
    }

    /// The address the web panel binds. See [`WebConfig::bind`].
    pub fn web_bind_addr(&self) -> Result<IpAddr, ConfigError> {
        if self.web.bind.trim().is_empty() {
            self.bind_addr()
        } else {
            parse_bind("web.bind", &self.web.bind)
        }
    }

    /// The address `/healthz`, `/readyz` and `/metrics` bind.
    /// [`ObservabilityConfig::bind`] defaults to `127.0.0.1`, unlike
    /// [`Self::bind`] and [`WebConfig::bind`], which default to the wildcard -
    /// a deployment that explicitly blanks this out still gets the wildcard,
    /// the same as every other bind address here, but has to say so on
    /// purpose.
    pub fn observability_bind_addr(&self) -> Result<IpAddr, ConfigError> {
        parse_bind("observability.bind", &self.observability.bind)
    }
}

fn parse_bind(key: &'static str, value: &str) -> Result<IpAddr, ConfigError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(IpAddr::from([0, 0, 0, 0]));
    }
    value.parse().map_err(|_| ConfigError::BindAddress {
        key,
        value: value.to_string(),
    })
}

impl RelayConfig {
    /// The address to bind, or an error naming what is wrong.
    ///
    /// Checked at start-up rather than at the first allocation, because a relay
    /// that only fails when somebody needs it fails in front of the player it
    /// exists for.
    pub fn resolve(&self, deployment_advertise: &str) -> Result<(IpAddr, IpAddr), ConfigError> {
        if self.port_first > self.port_last {
            return Err(ConfigError::RelayPortRange {
                first: self.port_first,
                last: self.port_last,
            });
        }
        let bind = if self.bind.is_empty() {
            "0.0.0.0"
        } else {
            &self.bind
        };
        let advertise = if self.advertise_ip.is_empty() {
            deployment_advertise
        } else {
            &self.advertise_ip
        };
        let bind: IpAddr = bind.parse().map_err(|_| ConfigError::RelayAddress {
            value: bind.to_string(),
        })?;
        let advertise: IpAddr = advertise.parse().map_err(|_| ConfigError::RelayAddress {
            value: advertise.to_string(),
        })?;
        Ok((bind, advertise))
    }
}

/// One title, and how this deployment runs it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TitleConfig {
    /// Which game. One of `pes_proto::Title`'s identifiers.
    pub title: String,
    /// Port per service role.
    ///
    /// A role the title expects and this map omits gets the built-in default
    /// where one exists, and is reported as unserved where one does not. Keyed
    /// by role name so a file reads as `lobby = 20200` rather than by position.
    ///
    /// `0` turns a role's default port off, for a title whose hard-coded port
    /// another title already owns. Its clients then reach it on `own_ports`.
    #[serde(default)]
    pub ports: BTreeMap<String, u16>,
    /// Further ports this title alone is served on, beside `ports`.
    ///
    /// Several titles hard-code the same port (PES6 and WE2007 both dial
    /// 10881), and every key-value title posts its discovery request to port
    /// 80. On a shared port the server works out which game is calling where it
    /// can: the discovery request names its title, and an HTTP request carries
    /// its generation in its path or user agent. On a port listed here the
    /// title is known from the port. A client is sent to one with the client
    /// hook's `ports` on its server entry, and a client without the hook keeps using the
    /// default, so both work at once.
    ///
    /// Keyed by role name, plus `http` for the discovery service and `asset`
    /// for the asset service, both key-value era only. An own port is never
    /// advertised in a server list: the list names the default and the hook
    /// moves it, so a hooked and an unhooked client read the same list.
    #[serde(default)]
    pub own_ports: BTreeMap<String, u16>,
    /// Lobbies to create for this title.
    ///
    /// Empty means the built-in set. A lobby belongs to exactly one title:
    /// players of different titles cannot play each other whatever the wire
    /// says, so a shared lobby could only produce matches that desynchronise.
    #[serde(default)]
    pub lobbies: Vec<LobbyConfigFile>,
    /// Answer `CMD_GET_SVRLIST` with real addresses instead of refusing.
    ///
    /// Key-value era only. Still off by default, for a different reason than
    /// when this field was written: the wire format is settled now, confirmed by
    /// a recorded session, and what is left is the deployment's own
    /// addresses. A server that advertises services it does not run sends its
    /// clients nowhere, so turning this on is a statement that the ports below
    /// are right and reachable from where the game runs. See
    /// `pes_era_keyvalue::svrlist`.
    #[serde(default)]
    pub serve_server_list: bool,
    /// The title a shared gate port falls back to when it cannot tell which
    /// game connected. See [`Config::shared_gates`].
    ///
    /// PES 2015 and PES 2016 share TCP 15800, and PES 2017 to PES 2021 share
    /// 10000. Name one title of a group here, or leave all unset to use the
    /// first of the group in this file.
    #[serde(default)]
    pub gate_default: bool,
    /// Off: the title is not served and the panel does not name it, while its
    /// entry stays in the file. See [`Config::disabled_titles`].
    #[serde(default = "enabled_default", skip_serializing_if = "is_enabled")]
    pub enabled: bool,
}

fn enabled_default() -> bool {
    true
}

fn is_enabled(b: &bool) -> bool {
    *b
}

/// Timings for telling the titles of a shared gate port apart. Every value is
/// **chosen**; see `pes_service_gate::gate_detect::DetectConfig`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct GateDetectConfig {
    /// Seconds an HTTP request that names a title identifies the address's
    /// next gate connection.
    pub http_window_secs: u64,
    /// Seconds an identified gate connection identifies the same address's
    /// later connections (account, menu).
    pub session_secs: u64,
    /// A connection within this many seconds of one title's request, and of
    /// no other title's, from the same address is that title's own. With
    /// several titles live on an address and no such request, the group's
    /// default is used.
    pub adjacent_secs: u64,
    /// Seconds a new connection is given to send its first request.
    pub peek_secs: u64,
    /// Seconds a title's note from an address survives after the last
    /// connection noted for it closed.
    pub closed_grace_secs: u64,
}

impl Default for GateDetectConfig {
    fn default() -> Self {
        let d = pes_service_gate::gate_detect::DetectConfig::default();
        Self {
            http_window_secs: d.http_window.as_secs(),
            session_secs: d.session.as_secs(),
            adjacent_secs: d.adjacent.as_secs(),
            peek_secs: d.peek.as_secs(),
            closed_grace_secs: d.closed_grace.as_secs(),
        }
    }
}

impl GateDetectConfig {
    pub fn detect(&self) -> pes_service_gate::gate_detect::DetectConfig {
        use std::time::Duration;
        pes_service_gate::gate_detect::DetectConfig {
            http_window: Duration::from_secs(self.http_window_secs),
            session: Duration::from_secs(self.session_secs),
            adjacent: Duration::from_secs(self.adjacent_secs),
            peek: Duration::from_secs(self.peek_secs.max(1)),
            closed_grace: Duration::from_secs(self.closed_grace_secs),
        }
    }
}

/// One gate port that several titles dial, bound once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedGatePlan {
    pub port: u16,
    pub group: pes_service_gate::gate_detect::Group,
}

/// One account, menu, lobby or chat port that several titles are given, bound
/// once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedServicePlan {
    pub port: u16,
    pub role: ServiceRole,
    pub group: pes_service_gate::gate_detect::Group,
}

/// See [`Config::chat`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct ChatConfig {
    pub banned_words: Vec<String>,
    pub warning: String,
    /// Seconds a `chat_log` row is kept before the scheduled purge deletes
    /// it. Defaults to `pes_storage_sqlite::DEFAULT_CHAT_RETENTION_SECS`,
    /// the same "chosen, not observed" 30-day window `docs/admin.md`
    /// documents.
    pub retention_secs: i64,
    /// How often the scheduled purge runs. Zero turns the schedule off,
    /// leaving `purge_chat_log` reachable only by hand (or not at all in a
    /// deployment with no database); it does not change `retention_secs`,
    /// which still governs what a purge run by other means would delete.
    pub purge_interval_secs: u64,
    /// Seconds the login, disconnect and admin-audit logs are kept, purged
    /// on the same schedule. 180 days; it must exceed the 30 days the disconnect sanctions read.
    /// Zero keeps them forever.
    pub other_logs_retention_secs: i64,
    /// Relay chat lines that are empty or all spaces; off drops them (the default).
    pub relay_empty_lines: bool,
    /// Drop lobby and room lines starting `!` or `#` that no command took;
    /// off relays them (the default).
    pub swallow_commands: bool,
}

impl Default for ChatConfig {
    fn default() -> Self {
        Self {
            banned_words: Vec::new(),
            warning: "Message removed: it contains a banned word".into(),
            retention_secs: pes_storage_sqlite::DEFAULT_CHAT_RETENTION_SECS,
            // Chosen: a chat log large enough to need daily purging rather
            // than hourly is not a deployment this project sizes for, and an
            // hourly purge on top of that is needless churn for a table that
            // is bounded by a whole month's chat either way.
            purge_interval_secs: 24 * 60 * 60,
            other_logs_retention_secs: 180 * 24 * 60 * 60,
            relay_empty_lines: false,
            swallow_commands: false,
        }
    }
}

/// Access rules for the PES5/PES6 era, every one off by default. See `pes_era_fixedbinary::access`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct AccessConfig {
    /// Addresses refused: shown a notice at the gate, disconnected elsewhere.
    pub banned_ips: Vec<String>,
    /// Players online beyond which the gate shows a "full" notice. Zero is
    /// no cap.
    pub max_users: u32,
    /// Refuse a login of an account already online (`ffffff11`).
    pub one_login_per_account: bool,
    /// Let a new login of an account already online replace the old session
    /// instead of being refused: the older connections of that account on the
    /// same title that have a profile chosen are closed. Takes the place of
    /// `one_login_per_account` when both are set, and is what frees a player
    /// whose previous connection died without a close before
    /// `limits.game_idle_secs` (default 120) has noticed. Off by default
    /// (chosen): a title that opens one connection per service would close
    /// its own earlier connection.
    pub replace_duplicate_login: bool,
    /// Seconds two accounts whose pairing failed its connection check are
    /// kept from being paired again. Unset keeps the built-in 120 (chosen).
    pub repair_after_secs: Option<i64>,
    /// Refuse a login that carries no roster hash (`ffffff12`).
    pub require_roster_hash: bool,
    /// Keep two players with different roster hashes from playing each other.
    pub compare_roster_hash: bool,
    /// Refuse a PES5-family challenge between two clients whose lobby list
    /// request (`0x4200`) carries a different game language byte, for PES5,
    /// WE9 and WE9 LE served on one port set.
    pub compare_game_language: bool,
    /// PES 2013/2017/2021's `CMD_CHECK_CHEAT` allowlist: accepted
    /// `entry_check_sum:param_check_sum` pairs, one per entry. Empty means
    /// the check is off and every report is accepted. See
    /// `pes_era_keyvalue::cheat::CheatPolicy`.
    pub cheat_checksum_allowlist: Vec<String>,
    /// Refuse a match between two players whose `CMD_CHECK_CHEAT` entry or
    /// param checksums differ, mirroring `compare_roster_hash` for the
    /// key-value era. Off by default: the mismatch is refused as
    /// `Reject::ChecksumMismatch` on the same command `compare_roster_hash`
    /// refuses on (`CMD_ENTRY_GAME`/`ROOM_PARTICIPATE_TOGGLE`, both routed to
    /// `World::on_set_participation`), and as part of quick-match pairing
    /// itself (`World::find_quick_match`). See `pes_world::World::set_checksum_comparison`.
    pub compare_checksum_before_match: bool,
    /// Pair only players whose `CMD_LOGIN` reported the same game version and
    /// Data Pack (`patch_version`, `dlc_version`), in quick match and in a
    /// room's participation. Off by default: whether two builds can play each
    /// other is not established for every title. A player who reported no
    /// build is let through. See `pes_world::World::set_version_comparison`.
    pub compare_version_before_match: bool,
    /// Pin a fixed-binary account's login to the first address it is seen
    /// logging in from, for as long as this process runs. **Chosen**: PES6's
    /// bearer-token login (see
    /// `docs/security.md`) is replayable by design, so a stolen token still
    /// works from anywhere unless an operator opts into this. A player whose
    /// address changes (a new session on a mobile carrier, a home router
    /// reconnecting) is locked out until the process restarts, which clears
    /// every pin; that trade-off is why this defaults to off.
    pub pin_login_ip: bool,
    /// An operator's page answering `?ip_address=<ip>` with
    /// `username|access`; a game connection from an address with access
    /// below 1 is refused (`crate::auth_hook`). Empty, the default, is off.
    pub auth_url: String,
}

/// What to do with a client whose `CMD_CHECK_CHEAT` digests differ from the
/// reference install's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrityAction {
    /// Log it to the admin errors page and change nothing.
    #[default]
    Flag,
    /// Flag it and refuse the client ranked matchmaking.
    RefuseRanked,
}

/// Reference digests of a stock install, per title. Off unless a digest is
/// set. The client's report carries `entry_check_sum` and `param_check_sum`
/// (PES 2013 and PES 2021 both send them on `CMD_CHECK_CHEAT`); which data each
/// covers is not established, so they are keyed by those names. Take the
/// values from a stock client's `[client error]` lines or its logged report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct IntegrityConfig {
    pub action: IntegrityAction,
    pub pes2013_entry_check_sum: Option<String>,
    pub pes2013_param_check_sum: Option<String>,
    pub pes2021_entry_check_sum: Option<String>,
    pub pes2021_param_check_sum: Option<String>,
}

impl IntegrityConfig {
    /// `base` with the title's reference digests added.
    pub fn apply(
        &self,
        title: Title,
        base: pes_era_keyvalue::cheat::CheatPolicy,
    ) -> pes_era_keyvalue::cheat::CheatPolicy {
        let (entry, param) = match title {
            Title::Pes2013 => (&self.pes2013_entry_check_sum, &self.pes2013_param_check_sum),
            Title::Pes2021 => (&self.pes2021_entry_check_sum, &self.pes2021_param_check_sum),
            _ => return base,
        };
        base.with_reference(
            entry.clone(),
            param.clone(),
            match self.action {
                IntegrityAction::Flag => pes_era_keyvalue::cheat::IntegrityAction::Flag,
                IntegrityAction::RefuseRanked => {
                    pes_era_keyvalue::cheat::IntegrityAction::RefuseRanked
                }
            },
        )
    }
}

impl AccessConfig {
    /// `cheat_checksum_allowlist` parsed into a policy. An entry with no `:`
    /// is skipped and logged, the same way an unparsable banned address is.
    pub fn cheat_policy(&self) -> pes_era_keyvalue::cheat::CheatPolicy {
        pes_era_keyvalue::cheat::CheatPolicy::allowing(
            self.cheat_checksum_allowlist
                .iter()
                .filter_map(|entry| match entry.split_once(':') {
                    Some((entry_check_sum, param_check_sum)) => {
                        Some((entry_check_sum.to_string(), param_check_sum.to_string()))
                    }
                    None => {
                        tracing::warn!(
                            entry,
                            "not \"entry_check_sum:param_check_sum\"; not allowlisted"
                        );
                        None
                    }
                }),
        )
    }

    /// The ban entries that read as one (an address, a prefix or a CIDR
    /// block; see `pes_era_fixedbinary::access::BanRule::parse`); one that
    /// does not is reported and skipped rather than refusing to start.
    pub fn banned(&self) -> Vec<String> {
        self.banned_ips
            .iter()
            .filter_map(|a| match pes_era_fixedbinary::access::BanRule::parse(a) {
                Some(_) => Some(a.trim().to_string()),
                None => {
                    tracing::warn!(address = %a, "not an address, prefix or CIDR block; not banned");
                    None
                }
            })
            .collect()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LobbyConfigFile {
    pub name: String,
    #[serde(default = "default_capacity")]
    pub capacity: u16,
    #[serde(default = "default_max_rooms")]
    pub max_rooms: usize,
    /// Whether matches here count towards players' records. `false` is a
    /// no-stats lobby, shown with type code `0x20`.
    #[serde(default = "default_true")]
    pub stats: bool,
    /// The fixed-binary divisions this lobby admits, from `"A"`, `"3B"`,
    /// `"3A"`, `"2"` and `"1"`; empty admits everyone.
    #[serde(default)]
    pub divisions: Vec<String>,
    /// Whether two players' roster hashes are compared before they play in
    /// this lobby, where `[access] compare_roster_hash` compares them at all.
    #[serde(default = "default_true")]
    pub check_roster_hash: bool,
    /// Whether this lobby's matches are shown on the public stats pages.
    #[serde(default = "default_true")]
    pub show_matches: bool,
    /// Whether lobby chat and other rooms' records skip players in a match
    /// being played. Off: they reach everyone in the lobby.
    #[serde(default)]
    pub quiet_in_match: bool,
    /// The continents whose players may enter (`AF`, `AN`, `AS`, `EU`, `NA`,
    /// `OC`, `SA`), by `[geoip] database`; empty admits everyone. An unknown
    /// code is ignored.
    #[serde(default)]
    pub continents: Vec<String>,
    /// Whether matches here count toward records, ratings and the ladder.
    /// `false` is a training lobby: its matches are still recorded and
    /// shown, unlike a `stats = false` lobby's.
    #[serde(default = "default_true")]
    pub ranked: bool,
}

/// `[ladder]`: each game team id's category, 1 (strongest) to 5, for the
/// ladder's team bonus (`pes_world::ladder`). A team not listed has none.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct LadderConfig {
    pub teams: std::collections::BTreeMap<String, u8>,
}

impl LadderConfig {
    /// The categories by team id; an id that does not read is skipped.
    pub fn categories(&self) -> pes_world::ladder::TeamCategories {
        self.teams
            .iter()
            .filter_map(|(id, c)| Some((id.trim().parse::<u16>().ok()?, *c)))
            .collect()
    }
}

/// `[geoip]`: a table of `first,last,continent` lines. See `crate::geoip`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct GeoIpConfig {
    pub database: String,
}

impl LobbyConfigFile {
    /// This lobby's World switches.
    pub fn flags(&self) -> pes_world::world::LobbyFlags {
        pes_world::world::LobbyFlags {
            check_roster_hash: self.check_roster_hash,
            show_matches: self.show_matches,
            quiet_in_match: self.quiet_in_match,
            ranked: self.ranked,
            continents: self
                .continents
                .iter()
                .filter_map(|c| pes_world::world::continent_bit(c.trim()))
                .fold(0, |mask, bit| mask | bit),
        }
    }
}

fn default_true() -> bool {
    true
}

impl LobbyConfigFile {
    /// The fixed-binary type code this lobby is shown with, or `None` for the
    /// title's own open code: `0x20` without stats, else one bit per admitted
    /// division (`"A"` the lowest).
    pub fn type_code(&self) -> Option<u8> {
        if !self.stats {
            return Some(pes_world::model::LOBBY_TYPE_NO_STATS);
        }
        if self.divisions.is_empty() {
            return None;
        }
        let bit = |d: &str| match d {
            "A" => Some(0),
            "3B" => Some(1),
            "3A" => Some(2),
            "2" => Some(3),
            "1" => Some(4),
            _ => None,
        };
        Some(
            self.divisions
                .iter()
                .filter_map(|d| bit(d.as_str()))
                .fold(0u8, |m, b| m | (1 << b)),
        )
    }
}

fn default_capacity() -> u16 {
    100
}

fn default_max_rooms() -> usize {
    20
}

impl Default for Config {
    /// PES6 on its documented ports, which is what this server did before
    /// configuration existed.
    fn default() -> Self {
        Self {
            advertise_ip: "127.0.0.1".into(),
            advertise_host: String::new(),
            advertise_ip_url: "http://api.ipify.org".into(),
            server_name: "RevoServer".into(),
            bind: String::new(),
            workers: 0,
            argon2_slots: 0,
            blocking_threads: 0,
            sign_outbound: true,
            disabled_titles: Vec::new(),
            titles: vec![TitleConfig {
                title: Title::Pes6.as_str().into(),
                ports: BTreeMap::new(),
                own_ports: BTreeMap::new(),
                lobbies: Vec::new(),
                serve_server_list: false,
                gate_default: false,
                enabled: true,
            }],
            http_port: 0,
            http_bind: String::new(),
            asset_port: 5000,
            pes2021: Pes2021Settings::default(),
            liveupdate: LiveUpdateConfig::default(),
            relay: RelayConfig::default(),
            relay_probe: RelayProbeConfig::default(),
            pes4: Pes4Config::default(),
            game_relay: GameRelayConfig::default(),
            turn: TurnConfig::default(),
            stun_port: 0,
            stun_alternate: String::new(),
            stun_public_ip: String::new(),
            stun_lan_ip: String::new(),
            stun_echo: false,
            stun_rtt_port: 0,
            accounts_file: "pes-accounts.tsv".into(),
            // On, like `accounts_file`: it is where PES 2013 players live, and
            // a player created and lost at a restart is a visible failure.
            database: "pes.db".into(),
            event_log: String::new(),
            web: WebConfig::default(),
            captcha: CaptchaConfig::default(),
            email: EmailConfig::default(),
            notify: NotifyConfig::default(),
            auth: AuthConfig::default(),
            launcher: LauncherConfig::default(),
            limits: LimitsConfig::default(),
            gate_detect: GateDetectConfig::default(),
            cd_keys: Vec::new(),
            divisions: pes_world::standings::DivisionRules::default(),
            seasons: SeasonsConfig::default(),
            ranking: pes_world::records::RankingRules::default(),
            patches: Default::default(),
            rooms: pes_world::world::RoomRules::default(),
            moderation: crate::moderation::ModerationConfig::default(),
            geoip: GeoIpConfig::default(),
            messages: pes_world::texts::ServerTexts::default(),
            ladder: LadderConfig::default(),
            disconnects: pes_world::model::DisconnectPolicy::default(),
            integrity: IntegrityConfig::default(),
            access: AccessConfig::default(),
            chat: ChatConfig::default(),
            show_stats: true,
            store_settings: true,
            events: Vec::new(),
            competitions: Vec::new(),
            efootball_league: Vec::new(),
            matchday: Vec::new(),
            myclub: Default::default(),
            pes2013: Pes2013Config::default(),
            pes6_competition: Pes6CompetitionConfig::default(),
            cups: CupsConfig::default(),
            pes2011: Pes2011Config::default(),
            pes2012: Pes2012Config::default(),
            pes2014: Pes2014Config::default(),
            shutdown_grace_secs: default_shutdown_grace_secs(),
            backup: BackupConfig::default(),
            server: ServerConfig::default(),
            observability: ObservabilityConfig::default(),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ConfigError {
    #[error("unknown title {0:?}; known titles are {1}")]
    UnknownTitle(String, String),
    #[error("unknown service role {0:?} for title {1}")]
    UnknownRole(String, String),
    #[error("{0} is a fixed-binary title and has no server-list reply to configure")]
    ServerListNotInEra(String),
    #[error("title {0} does not have a {1} service")]
    RoleNotInTitle(String, String),
    #[error("port {0} is claimed by both {1} and {2}")]
    PortCollision(u16, String, String),
    #[error("title {0} is configured twice")]
    DuplicateTitle(String),
    #[error("{0} is a fixed-binary title and has no {1} service to give its own port")]
    HttpNotInEra(String, String),
    #[error("relay port range {first}-{last} runs backwards")]
    RelayPortRange { first: u16, last: u16 },
    #[error("relay_probe.enabled needs relay_probe.port")]
    RelayProbePort,
    #[error("pes4.enabled needs pes4.port")]
    Pes4Port,
    #[error("pes4.relay_port_first {first} to pes4.relay_port_last {last} is not a range of non-zero ports")]
    Pes4PortRange { first: u16, last: u16 },
    #[error("game_relay.port_first {first} to game_relay.port_last {last} is not a range of non-zero ports")]
    GameRelayPortRange { first: u16, last: u16 },
    #[error("game_relay.idle_secs must be above zero")]
    GameRelayIdle,
    #[error("game_relay.mode {0:?} is neither \"terminate\" nor \"forward\"")]
    GameRelayMode(String),
    #[error("game_relay.link_idle_secs and game_relay.half_open_secs must be at least 1")]
    GameRelayLinkIdle,
    #[error("game_relay.member_list_stream {0} is not an lltcp stream (0-15)")]
    GameRelayStream(u8),
    #[error("turn.relay_port_first {first} is above turn.relay_port_last {last}")]
    TurnPortRange { first: u16, last: u16 },
    #[error("turn.enabled needs turn.port")]
    TurnPort,
    #[error("turn.tls_cert and turn.tls_key go together: set both or neither")]
    TurnTlsFiles,
    #[error("relay address {value:?} is not an IP address")]
    RelayAddress { value: String },
    #[error("{key} {value:?} is not an IP address")]
    BindAddress { key: &'static str, value: String },
    #[error("unknown auth.mode {0:?}; expected \"open\" or \"registered\"")]
    UnknownAuthMode(String),
    #[error("unknown auth.steam_login {0:?}; expected \"open\", \"linked\" or \"bound\"")]
    UnknownSteamLogin(String),
    #[error("unknown web.steam_verify {0:?}; expected \"openid\", \"none\", \"exists\", or \"profile_code\"")]
    UnknownSteamVerifyMode(String),
    #[error("[divisions]: {0}")]
    Divisions(String),
    #[error("[pes6_competition]: {0}")]
    Pes6Competition(String),
}

/// One listener this deployment should bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub title: Title,
    pub role: ServiceRole,
    pub port: u16,
    /// One of the title's `own_ports`: served like the default, never
    /// advertised. See [`TitleConfig::own_ports`].
    pub own: bool,
}

/// Which HTTP service a title's own port carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpService {
    /// The discovery service, `GateInfo.php` and the info files.
    Discovery,
    /// The asset service: terms, authentication, live data.
    Assets,
    /// PES 2009's web service: `auth.php` and the pages its web list names,
    /// and PES 2008's ranking board. See `pes_service_gate::pes2009_web`.
    Pes2009Web,
}

/// An HTTP listener bound to one title. See [`TitleConfig::own_ports`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnHttpPort {
    pub title: Title,
    pub service: HttpService,
    pub port: u16,
}

impl Config {
    /// Read a configuration file.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        let mut config: Self = toml::from_str(text)?;
        config.disabled_titles = config
            .titles
            .iter()
            .filter(|t| !t.enabled)
            .filter_map(|t| pes_proto::Title::from_str(&t.title))
            .collect();
        config.titles.retain(|t| t.enabled);
        Ok(config)
    }

    /// Whether an `enabled = false` entry turned `title` off.
    pub fn disabled(&self, title: pes_proto::Title) -> bool {
        self.disabled_titles.contains(&title)
    }

    /// Serialize the effective configuration back to TOML, for the admin
    /// page's "download the running configuration" link, with every secret
    /// redacted rather than written out to whoever can reach that page.
    ///
    /// `auth.steam_api_key` is the one field this touches today; anything
    /// else added to this file that is a credential rather than a choice
    /// belongs here too.
    pub fn to_toml_redacted(&self) -> Result<String, toml::ser::Error> {
        let mut redacted = self.clone();
        if !redacted.auth.steam_api_key.is_empty() {
            redacted.auth.steam_api_key = "<set>".into();
        }
        toml::to_string_pretty(&redacted)
    }

    /// Resolve every listener this configuration asks for.
    ///
    /// Validation happens here rather than at bind time so a misconfiguration is
    /// one error message at start-up instead of a listener that quietly did not
    /// come up. A port collision in particular is worth catching: two listeners
    /// racing for a port leaves whichever lost silently absent, and the client
    /// that needed it simply hangs.
    pub fn listeners(&self) -> Result<Vec<Listener>, ConfigError> {
        if let Some(problem) = self.divisions.problem() {
            return Err(ConfigError::Divisions(problem));
        }
        if let Some(problem) = self.pes6_competition.problem() {
            return Err(ConfigError::Pes6Competition(problem));
        }
        let mut out: Vec<Listener> = Vec::new();
        let mut seen_titles: Vec<Title> = Vec::new();

        for entry in &self.titles {
            let title = Title::from_str(&entry.title).ok_or_else(|| {
                let known = Title::ALL
                    .iter()
                    .map(|t| t.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                ConfigError::UnknownTitle(entry.title.clone(), known)
            })?;
            if seen_titles.contains(&title) {
                return Err(ConfigError::DuplicateTitle(entry.title.clone()));
            }
            seen_titles.push(title);

            let spec = title.spec();
            // Setting a key-value-only option on a fixed-binary title is a
            // misunderstanding worth naming, because it would otherwise be
            // silently ignored and the operator would keep waiting for it.
            if entry.serve_server_list && title.era() != Era::KeyValue {
                return Err(ConfigError::ServerListNotInEra(entry.title.clone()));
            }
            // A configured port for a role the title has no service for is
            // almost certainly a typo, and silently ignoring it would leave the
            // operator waiting for a listener that was never going to appear.
            for name in entry.ports.keys().chain(entry.own_ports.keys()) {
                // PES 2009 is fixed-binary and still has a web service of its
                // own, on `http` and `https`; see `HttpService::Pes2009Web`.
                if (title == Title::Pes2009
                    && entry.own_ports.contains_key(name)
                    && matches!(name.as_str(), "http" | "https"))
                    || (title == Title::Pes2008
                        && entry.own_ports.contains_key(name)
                        && name == "http")
                {
                    continue;
                }
                if entry.own_ports.contains_key(name) && matches!(name.as_str(), "http" | "asset") {
                    if title.era() != Era::KeyValue {
                        return Err(ConfigError::HttpNotInEra(entry.title.clone(), name.clone()));
                    }
                    continue;
                }
                let role = role_from_str(name)
                    .ok_or_else(|| ConfigError::UnknownRole(name.clone(), entry.title.clone()))?;
                if !spec.roles.contains(&role) {
                    return Err(ConfigError::RoleNotInTitle(
                        entry.title.clone(),
                        name.clone(),
                    ));
                }
            }

            for role in spec.roles {
                let Some(port) = entry
                    .ports
                    .get(role.as_str())
                    .copied()
                    .or_else(|| default_port(title, *role))
                else {
                    // No default and none configured. Not an error: a title may
                    // legitimately be served without every role while its
                    // profile is unfinished. The operator is told at start-up.
                    continue;
                };
                // Zero turns the default off. See `TitleConfig::ports`.
                if port != 0 {
                    push_listener(
                        &mut out,
                        Listener {
                            title,
                            role: *role,
                            port,
                            own: false,
                        },
                    )?;
                }
            }
        }
        // Own ports after every default, so a lookup that takes the first
        // listener for a role finds the default.
        for entry in &self.titles {
            let Some(title) = Title::from_str(&entry.title) else {
                continue;
            };
            for (name, port) in &entry.own_ports {
                if let Some(role) = role_from_str(name) {
                    push_listener(
                        &mut out,
                        Listener {
                            title,
                            role,
                            port: *port,
                            own: true,
                        },
                    )?;
                }
            }
        }
        // The HTTP own ports are checked against the binary listeners here, so
        // every collision is one error at start-up.
        let mut http: Vec<OwnHttpPort> = Vec::new();
        for own in self.own_http_ports() {
            if let Some(clash) = out.iter().find(|l| l.port == own.port) {
                return Err(ConfigError::PortCollision(
                    own.port,
                    format!("{} {}", clash.title, clash.role.as_str()),
                    format!("{} own {:?}", own.title, own.service),
                ));
            }
            if self.asset_port != 0 && own.port == self.asset_port {
                return Err(ConfigError::PortCollision(
                    own.port,
                    "the asset service".into(),
                    format!("{} own {:?}", own.title, own.service),
                ));
            }
            if let Some(clash) = http.iter().find(|h| h.port == own.port) {
                return Err(ConfigError::PortCollision(
                    own.port,
                    format!("{} own {:?}", clash.title, clash.service),
                    format!("{} own {:?}", own.title, own.service),
                ));
            }
            http.push(own);
        }
        Ok(out)
    }

    /// The gate ports more than one configured title dials, each to be bound
    /// once. The default is the title flagged `gate_default`, else the first
    /// of the group in file order.
    pub fn shared_gates(&self, listeners: &[Listener]) -> Vec<SharedGatePlan> {
        let mut plans: Vec<SharedGatePlan> = Vec::new();
        for l in listeners
            .iter()
            .filter(|l| l.role == ServiceRole::Gate && !l.own)
        {
            let on_port: Vec<Title> = listeners
                .iter()
                .filter(|o| o.role == ServiceRole::Gate && !o.own && o.port == l.port)
                .map(|o| o.title)
                .collect();
            if on_port.len() < 2 || plans.iter().any(|p| p.port == l.port) {
                continue;
            }
            let flagged = self
                .titles
                .iter()
                .filter(|t| t.gate_default)
                .filter_map(|t| Title::from_str(&t.title))
                .find(|t| on_port.contains(t));
            plans.push(SharedGatePlan {
                port: l.port,
                group: pes_service_gate::gate_detect::Group {
                    default: flagged.unwrap_or(on_port[0]),
                    titles: on_port,
                },
            });
        }
        plans
    }

    /// The service ports more than one title is given, each to be bound once.
    ///
    /// Giving titles the same number is the whole configuration: the gate
    /// already tells each client the ports of its own title, so they are told
    /// the shared one. The default for a connection that cannot be identified
    /// is the title flagged `gate_default`, else the first listed.
    pub fn shared_services(&self, listeners: &[Listener]) -> Vec<SharedServicePlan> {
        let mut plans: Vec<SharedServicePlan> = Vec::new();
        for l in listeners
            .iter()
            .filter(|l| l.role != ServiceRole::Gate && !l.own)
        {
            let mut on_port: Vec<Title> = Vec::new();
            for o in listeners
                .iter()
                .filter(|o| o.role == l.role && !o.own && o.port == l.port)
            {
                if !on_port.contains(&o.title) {
                    on_port.push(o.title);
                }
            }
            if on_port.len() < 2 || plans.iter().any(|p| p.port == l.port) {
                continue;
            }
            let flagged = self
                .titles
                .iter()
                .filter(|t| t.gate_default)
                .filter_map(|t| Title::from_str(&t.title))
                .find(|t| on_port.contains(t));
            let default = flagged.unwrap_or(on_port[0]);
            on_port.sort_by_key(|t| *t != default);
            plans.push(SharedServicePlan {
                port: l.port,
                role: l.role,
                group: pes_service_gate::gate_detect::Group {
                    default,
                    titles: on_port,
                },
            });
        }
        plans
    }

    /// The HTTP services a title has a port of its own for.
    pub fn own_http_ports(&self) -> Vec<OwnHttpPort> {
        let mut out = Vec::new();
        for entry in &self.titles {
            let Some(title) = Title::from_str(&entry.title) else {
                continue;
            };
            let services: &[(&str, HttpService)] = if title == Title::Pes2009 {
                // Two ports for one service, because the client hook cannot
                // move 80 and 443 onto one port: a reply's source port is how
                // it tells which one the program dialled.
                &[
                    ("http", HttpService::Pes2009Web),
                    ("https", HttpService::Pes2009Web),
                ]
            } else if title == Title::Pes2008 {
                // PES 2008's ranking board, a POST to the URL its gate's web
                // list names; the same service answers it.
                &[("http", HttpService::Pes2009Web)]
            } else {
                &[
                    ("http", HttpService::Discovery),
                    ("asset", HttpService::Assets),
                ]
            };
            for &(name, service) in services {
                if let Some(port) = entry.own_ports.get(name) {
                    out.push(OwnHttpPort {
                        title,
                        service,
                        port: *port,
                    });
                }
            }
        }
        out
    }

    /// [`Self::http_bind`] parsed, or what is wrong with it. Checked at
    /// start-up.
    pub fn http_bind_addr(&self) -> Result<Option<std::net::SocketAddr>, ConfigError> {
        let value = self.http_bind.trim();
        if value.is_empty() {
            return Ok(None);
        }
        value
            .parse()
            .map(Some)
            .map_err(|_| ConfigError::BindAddress {
                key: "http_bind",
                value: value.to_string(),
            })
    }

    /// The port the HTTP discovery service should bind, if it should.
    ///
    /// Only the key-value era has one, so a PES6-only deployment gets `None` and
    /// never tries to bind a privileged port it has no use for. Takes the
    /// resolved binary listeners so a collision is caught here with the rest of
    /// the validation rather than at bind time.
    pub fn http_port(&self, listeners: &[Listener]) -> Result<Option<u16>, ConfigError> {
        let wanted = match self.http_port {
            0 => {
                let any_keyvalue = self
                    .titles
                    .iter()
                    .filter_map(|t| Title::from_str(&t.title))
                    .any(|t| t.era() == Era::KeyValue);
                if !any_keyvalue {
                    return Ok(None);
                }
                DEFAULT_HTTP_PORT
            }
            port => port,
        };
        if let Some(clash) = listeners.iter().find(|l| l.port == wanted) {
            return Err(ConfigError::PortCollision(
                wanted,
                format!("{} {}", clash.title, clash.role.as_str()),
                "http discovery".into(),
            ));
        }
        if let Some(own) = self.own_http_ports().into_iter().find(|h| h.port == wanted) {
            return Err(ConfigError::PortCollision(
                wanted,
                format!("{} own {:?}", own.title, own.service),
                "http discovery".into(),
            ));
        }
        Ok(Some(wanted))
    }
}

/// Where a key-value-era client posts its discovery request.
///
/// A fact about the client, which resolves a hostname and uses the default HTTP
/// port. Overridable because binding it needs privilege. See
/// [`Config::http_port`].
pub const DEFAULT_HTTP_PORT: u16 = 80;

fn push_listener(out: &mut Vec<Listener>, listener: Listener) -> Result<(), ConfigError> {
    if let Some(clash) = out.iter().find(|l| l.port == listener.port) {
        // Titles of one gate group dial one port and are served by one
        // listener that tells them apart per connection.
        let shared_gate = !clash.own
            && !listener.own
            && clash.role == ServiceRole::Gate
            && listener.role == ServiceRole::Gate
            && clash
                .title
                .shared_gate_group()
                .is_some_and(|group| group.contains(&listener.title));
        // Titles that dial different ports for one role may be given the same
        // one: a shared service port reads each connection's first frame and
        // serves it as its own title (`pes_service_gate::service_detect`).
        let shared_service = !clash.own
            && !listener.own
            && clash.role == listener.role
            && listener.role != ServiceRole::Gate
            && clash.title != listener.title;
        if shared_gate || shared_service {
            out.push(listener);
            return Ok(());
        }
        return Err(ConfigError::PortCollision(
            listener.port,
            format!("{} {}", clash.title, clash.role.as_str()),
            format!("{} {}", listener.title, listener.role.as_str()),
        ));
    }
    out.push(listener);
    Ok(())
}

fn role_from_str(name: &str) -> Option<ServiceRole> {
    ServiceRole::ALL
        .iter()
        .copied()
        .find(|r| r.as_str() == name)
}

/// Monthly seasons for the PES5/PES6 titles: on the last day of each month
/// at 23:58 UTC (chosen: the server keeps no time zone) every player's place
/// is written to the season history, their counts start again (rating and
/// streaks kept), and a new season begins. Off by default.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, default)]
pub struct SeasonsConfig {
    pub enabled: bool,
}

/// When the season after `now` closes: the last day of `now`'s month at
/// 23:58 UTC, or of the next month once that has passed.
pub fn next_season_close(now: i64) -> i64 {
    let days = now.div_euclid(86_400);
    let (y, m, _) = crate::web_content::civil_from_days(days);
    let close_in = |y: i64, m: u32| {
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        crate::web_content::days_from_civil(ny, i64::from(nm), 1) * 86_400 - 120
    };
    let this = close_in(y, m);
    if now < this {
        this
    } else if m == 12 {
        close_in(y + 1, 1)
    } else {
        close_in(y, m + 1)
    }
}

/// The port a role gets when a deployment does not choose one.
///
/// Only the gate is a fact about the game; every other port is discovered from
/// the server list the gate returns, so these are conventions rather than
/// constraints. They are the usual ones, so a deployment moving from
/// an earlier host does not have to rewrite its client-side redirects.
pub(crate) fn default_port(title: Title, role: ServiceRole) -> Option<u16> {
    if role == ServiceRole::Gate {
        return title.spec().gate_port;
    }
    match (title, role) {
        // PES6/WE2007.
        (Title::Pes6, ServiceRole::Lobby) => Some(20200),
        (Title::Pes6, ServiceRole::Menu) => Some(20201),
        (Title::Pes6, ServiceRole::Account) => Some(20202),
        (Title::We2007, ServiceRole::Lobby) => Some(20200),
        (Title::We2007, ServiceRole::Menu) => Some(20201),
        (Title::We2007, ServiceRole::Account) => Some(20203),
        // PES5/WE9/WE9LE. The three 2005 titles share a lobby
        // and a menu and are told apart by their login port, the same way
        // WE2007 is told apart from PES6.
        (Title::Pes5 | Title::We9 | Title::We9Le, ServiceRole::Lobby) => Some(20100),
        (Title::Pes5 | Title::We9 | Title::We9Le, ServiceRole::Menu) => Some(20101),
        (Title::Pes5, ServiceRole::Account) => Some(20102),
        (Title::We9, ServiceRole::Account) => Some(20103),
        (Title::We9Le, ServiceRole::Account) => Some(20104),
        // The ports a recorded session listens on (observed), given roles
        // by the server-list codes it advertises for them (inferred). The
        // client learns these from the server list, so only the gate's is
        // a fact about the game, and which one that is is itself inferred.
        // CHOSEN: PES 2008's client learns these from the server list too.
        (Title::Pes2008, ServiceRole::Account) => Some(pes_proto::ports::LOGIN_PES2008),
        (Title::Pes2008, ServiceRole::Lobby) => Some(pes_proto::ports::MAIN_PES2008),
        (Title::Pes2008, ServiceRole::Menu) => Some(pes_proto::ports::NETWORK_MENU_PES2008),
        (Title::Pes2009, ServiceRole::Account) => Some(pes_proto::ports::LOGIN_PES2009),
        (Title::Pes2009, ServiceRole::Lobby) => Some(pes_proto::ports::MAIN_PES2009),
        (Title::Pes2009, ServiceRole::Menu) => Some(pes_proto::ports::NETWORK_MENU_PES2009),
        _ => None,
    }
}

#[cfg(test)]
mod browser_base_tests {
    use super::*;

    #[test]
    fn the_in_game_browser_base_carries_no_port() {
        let mut config = Config {
            advertise_ip: "192.0.2.7".into(),
            ..Default::default()
        };
        config.web.port = 8080;
        assert_eq!(config.web_browser_base(), "http://192.0.2.7");
        config.web.public_url = "https://pes.example.com:8443/panel/".into();
        assert_eq!(config.web_browser_base(), "http://pes.example.com/panel");
        config.web.public_url = "http://[2001:db8::1]:8080".into();
        assert_eq!(config.web_browser_base(), "http://[2001:db8::1]");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_liveupdate_section_is_off_by_default_and_parses() {
        let off = Config::from_toml("").unwrap();
        assert!(off.liveupdate.pes2021_dir.is_empty());
        assert_eq!(off.liveupdate.pes2021_version, 0);
        let on = Config::from_toml(
            "[liveupdate]\npes2021_dir = \"/srv/pes21-live\"\npes2021_version = 7\n",
        )
        .unwrap();
        assert_eq!(on.liveupdate.pes2021_dir, "/srv/pes21-live");
        assert_eq!(on.liveupdate.pes2021_version, 7);
    }

    #[test]
    fn integrity_is_off_by_default_and_applies_per_title() {
        let c = Config::from_toml(
            "[integrity]\naction = \"refuse_ranked\"\npes2013_param_check_sum = \"AB\"\n",
        )
        .unwrap();
        let base = pes_era_keyvalue::cheat::CheatPolicy::disabled();
        let p13 = c.integrity.apply(Title::Pes2013, base.clone());
        assert!(p13.refuses_ranked() && p13.deviation("x", "cd").is_some());
        assert_eq!(p13.deviation("x", "ab"), None);
        assert_eq!(c.integrity.apply(Title::Pes2021, base.clone()), base);
        assert_eq!(
            Config::default()
                .integrity
                .apply(Title::Pes2013, base.clone()),
            base
        );
    }
    #[test]
    fn the_turn_server_is_off_unless_asked_for_and_checks_its_ports() {
        let config = Config::from_toml("").unwrap();
        assert!(!config.turn.enabled);
        let on = Config::from_toml("[turn]\nenabled = true\nhost = \"10.0.0.2\"\n").unwrap();
        let (host, bind) = on.turn.resolve("1.2.3.4").unwrap();
        assert_eq!((host.as_str(), bind.port()), ("10.0.0.2", 3478));
        assert_eq!(
            Config::from_toml("[turn]\nenabled = true\n")
                .unwrap()
                .turn
                .resolve("1.2.3.4")
                .unwrap()
                .0,
            "1.2.3.4"
        );
        let backwards =
            Config::from_toml("[turn]\nrelay_port_first = 5\nrelay_port_last = 4\n").unwrap();
        assert!(matches!(
            backwards.turn.resolve("x"),
            Err(ConfigError::TurnPortRange { .. })
        ));
        let no_port = Config::from_toml("[turn]\nport = 0\n").unwrap();
        assert!(matches!(
            no_port.turn.resolve("x"),
            Err(ConfigError::TurnPort)
        ));
        assert!(Config::from_toml("[turn]\nbogus = 1\n").is_err());
        assert_eq!(
            on.turn.tls_port(),
            on.turn.port,
            "TLS shares the port number unless told otherwise"
        );
        let tls = Config::from_toml("[turn]\nport = 3478\ntls_port = 5349\n").unwrap();
        assert_eq!(tls.turn.tls_port(), 5349);
        let half = Config::from_toml("[turn]\ntls_cert = \"cert.pem\"\n").unwrap();
        assert!(matches!(
            half.turn.resolve("x"),
            Err(ConfigError::TurnTlsFiles)
        ));
    }

    #[test]
    fn the_game_relay_is_off_unless_asked_for_and_checks_its_range() {
        use super::*;

        let config = Config::from_toml("").unwrap();
        assert!(!config.game_relay.enabled);
        let on = Config::from_toml(
            "[game_relay]\nenabled = true\nhost = \"10.0.0.2\"\nport_first = 42000\nport_last = 42009\nidle_secs = 30\n",
        )
        .unwrap();
        let (host, bind) = on.game_relay.resolve("1.2.3.4").unwrap();
        assert_eq!(host, "10.0.0.2");
        assert_eq!(bind, IpAddr::from([0, 0, 0, 0]));
        assert_eq!(
            (
                on.game_relay.port_first,
                on.game_relay.port_last,
                on.game_relay.idle_secs
            ),
            (42000, 42009, 30)
        );
        assert!(!on.game_relay.quick_match);
        assert_eq!(
            on.game_relay.relay_mode().unwrap(),
            GameRelayMode::Terminate
        );
        assert_eq!(on.game_relay.member_list_stream, 5);
        let forward =
            Config::from_toml("[game_relay]\nenabled = true\nmode = \"forward\"\n").unwrap();
        assert_eq!(
            forward.game_relay.relay_mode().unwrap(),
            GameRelayMode::Forward
        );
        let bad = Config::from_toml("[game_relay]\nenabled = true\nmode = \"echo\"\n").unwrap();
        assert!(bad.game_relay.relay_mode().is_err());
        let stream =
            Config::from_toml("[game_relay]\nenabled = true\nmember_list_stream = 16\n").unwrap();
        assert!(stream.game_relay.relay_mode().is_err());
        let default_host = Config::from_toml("[game_relay]\nenabled = true\n").unwrap();
        assert_eq!(
            default_host.game_relay.resolve("1.2.3.4").unwrap().0,
            "1.2.3.4"
        );
        let backwards = Config::from_toml("[game_relay]\nport_first = 5\nport_last = 4\n").unwrap();
        assert!(matches!(
            backwards.game_relay.resolve(""),
            Err(ConfigError::GameRelayPortRange { .. })
        ));
        let idle = Config::from_toml("[game_relay]\nidle_secs = 0\n").unwrap();
        assert!(matches!(
            idle.game_relay.resolve(""),
            Err(ConfigError::GameRelayIdle)
        ));
        assert!(Config::from_toml("[game_relay]\nbogus = 1\n").is_err());
    }

    #[test]
    fn pes4_pairing_is_off_unless_asked_for_and_needs_a_port() {
        assert!(!Config::default().pes4.enabled);
        let on = Config::from_toml("[pes4]\nenabled = true\nport = 15739\n").unwrap();
        let (pairing, relay_bind, advertise) = on.pes4.resolve("10.0.0.2").unwrap();
        assert_eq!(pairing, "0.0.0.0:15739".parse().unwrap());
        assert_eq!(relay_bind, IpAddr::from([0, 0, 0, 0]));
        assert_eq!(advertise, "10.0.0.2".parse::<IpAddr>().unwrap());
        assert!(on.pes4.expect_source);
        let no_port = Config::from_toml("[pes4]\nenabled = true\n").unwrap();
        assert!(matches!(
            no_port.pes4.resolve("1.2.3.4"),
            Err(ConfigError::Pes4Port)
        ));
        let backwards =
            Config::from_toml("[pes4]\nport = 1\nrelay_port_first = 5\nrelay_port_last = 4\n")
                .unwrap();
        assert!(matches!(
            backwards.pes4.resolve("1.2.3.4"),
            Err(ConfigError::Pes4PortRange { .. })
        ));
        let bad = Config::from_toml("[pes4]\nport = 1\nadvertise_ip = \"x\"\n").unwrap();
        assert!(bad.pes4.resolve("1.2.3.4").is_err());
        assert!(Config::from_toml("[pes4]\nbogus = 1\n").is_err());
    }

    #[test]
    fn the_relay_probe_is_off_unless_asked_for_and_needs_a_port() {
        let config = Config::default();
        assert!(!config.relay_probe.enabled);
        let on =
            Config::from_toml("[relay_probe]\nenabled = true\nport = 3999\nhost = \"10.0.0.2\"\n")
                .unwrap();
        let (host, bind) = on.relay_probe.resolve(&on.advertise_ip).unwrap();
        assert_eq!(host, "10.0.0.2");
        assert_eq!(bind, "0.0.0.0:3999".parse().unwrap());
        let default_host =
            Config::from_toml("[relay_probe]\nenabled = true\nport = 3999\n").unwrap();
        assert_eq!(
            default_host.relay_probe.resolve("1.2.3.4").unwrap().0,
            "1.2.3.4"
        );
        let no_port = Config::from_toml("[relay_probe]\nenabled = true\n").unwrap();
        assert!(matches!(
            no_port.relay_probe.resolve("1.2.3.4"),
            Err(ConfigError::RelayProbePort)
        ));
        assert!(Config::from_toml("[relay_probe]\nbogus = 1\n").is_err());
    }

    #[test]
    fn an_empty_bind_is_every_interface_and_the_panel_follows_it_unless_told() {
        let mut config = Config::default();
        assert_eq!(config.bind_addr(), Ok(IpAddr::from([0, 0, 0, 0])));
        assert_eq!(config.web_bind_addr(), Ok(IpAddr::from([0, 0, 0, 0])));
        config.bind = "10.0.0.5".into();
        assert_eq!(config.web_bind_addr(), Ok(IpAddr::from([10, 0, 0, 5])));
        config.web.bind = "127.0.0.1".into();
        assert_eq!(config.bind_addr(), Ok(IpAddr::from([10, 0, 0, 5])));
        assert_eq!(config.web_bind_addr(), Ok(IpAddr::from([127, 0, 0, 1])));
        config.web.bind = "localhost".into();
        assert!(matches!(
            config.web_bind_addr(),
            Err(ConfigError::BindAddress {
                key: "web.bind",
                ..
            })
        ));
    }

    /// The division rule is read from its own table, any field left out
    /// keeping its default, and a rule that cannot run stops the start.
    #[test]
    fn the_strength_bonus_is_off_unless_configured() {
        let off = Config::from_toml("").unwrap();
        assert_eq!(off.divisions.strength_step, 0);
        let on =
            Config::from_toml("[divisions]\nstrength_step = 5\nstrength_bonus_max = 3\n").unwrap();
        assert_eq!(
            (on.divisions.strength_step, on.divisions.strength_bonus_max),
            (5, 3)
        );
    }

    #[test]
    fn pes6_cup_match_times_default_to_five_and_are_checked() {
        let config = Config::default();
        assert_eq!(config.pes6_competition.match_minutes, 5);
        assert!(config.pes6_competition.cups().is_empty());
        assert!(config.listeners().is_ok());

        let config = Config::from_toml(
            "[pes6_competition]\nmatch_minutes = 10\n[[pes6_competition.cup]]\ncompe = 602\nmatch_minutes = 30\n",
        )
        .unwrap();
        assert_eq!(config.pes6_competition.match_minutes, 10);
        assert_eq!(config.pes6_competition.cups(), vec![(602, 30)]);
        assert!(config.listeners().is_ok());

        for bad in [
            "[pes6_competition]\nmatch_minutes = 7\n",
            "[[pes6_competition.cup]]\ncompe = 602\nmatch_minutes = 12\n",
            "[[pes6_competition.cup]]\ncompe = 999\nmatch_minutes = 5\n",
        ] {
            let config = Config::from_toml(bad).unwrap();
            assert!(
                matches!(config.listeners(), Err(ConfigError::Pes6Competition(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn divisions_are_configured_and_checked() {
        let config =
            Config::from_toml("[divisions]\nseason_matches = 5\npromotion_points = 10\n").unwrap();
        assert_eq!(config.divisions.season_matches, 5);
        assert_eq!(config.divisions.promotion_points, 10);
        assert_eq!(
            config.divisions.divisions,
            pes_world::standings::DivisionRules::default().divisions
        );
        assert!(config.listeners().is_ok());

        let too_many = Config::from_toml("[divisions]\ndivisions = 20\n").unwrap();
        assert!(matches!(
            too_many.listeners(),
            Err(ConfigError::Divisions(_))
        ));
        assert!(
            Config::from_toml("[divisions]\nseasons = 5\n").is_err(),
            "an unknown key is refused"
        );
    }

    /// A PES6-only deployment has no HTTP discovery service and should not try
    /// to bind a privileged port it has no use for.
    #[test]
    fn the_fixed_binary_era_gets_no_http_listener() {
        let config = Config::default();
        let listeners = config.listeners().unwrap();
        assert_eq!(config.http_port(&listeners), Ok(None));
    }

    /// The 2005 titles have their own ports, and a deployment that names one
    /// must get them rather than PES6's.
    ///
    /// This is not decoration. PES5 and PES6 share a framing and disagree on
    /// seven packet ids, so a PES5 client sent to a PES6 port gets answers that
    /// decode and mean the wrong thing. Every one of the five ports below is
    /// hardcoded in a game binary and cannot be remapped on the client side.
    #[test]
    fn pes2009_gets_its_four_ports_and_a_web_port_of_its_own() {
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes2009\"\nown_ports = { http = 20080, https = 20443 }\n",
        )
        .unwrap();
        let mut ports: Vec<(ServiceRole, u16)> = config
            .listeners()
            .unwrap()
            .iter()
            .map(|l| (l.role, l.port))
            .collect();
        ports.sort();
        assert_eq!(
            ports,
            vec![
                (ServiceRole::Gate, 20010),
                (ServiceRole::Account, 20020),
                (ServiceRole::Lobby, 20030),
                (ServiceRole::Menu, 20085),
            ]
        );
        assert_eq!(
            config.own_http_ports(),
            vec![
                OwnHttpPort {
                    title: Title::Pes2009,
                    service: HttpService::Pes2009Web,
                    port: 20080
                },
                OwnHttpPort {
                    title: Title::Pes2009,
                    service: HttpService::Pes2009Web,
                    port: 20443
                },
            ]
        );
        assert_eq!(config.http_port(&config.listeners().unwrap()), Ok(None));
        // An asset port is still the key-value era's alone.
        assert!(matches!(
            Config::from_toml("[[titles]]\ntitle = \"pes2009\"\nown_ports = { asset = 20081 }\n")
                .unwrap()
                .listeners(),
            Err(ConfigError::HttpNotInEra(..))
        ));
        // And `https` is PES 2009's alone.
        assert!(matches!(
            Config::from_toml("[[titles]]\ntitle = \"pes2013\"\nown_ports = { https = 20443 }\n")
                .unwrap()
                .listeners(),
            Err(ConfigError::UnknownRole(..))
        ));
    }

    #[test]
    fn the_2005_titles_get_their_own_ports() {
        use super::*;
        for (title, account) in [("pes5", 20102u16), ("we9", 20103), ("we9le", 20104)] {
            let config = Config::from_toml(&format!("[[titles]]\ntitle = \"{title}\"\n")).unwrap();
            let listeners = config.listeners().unwrap();
            let port =
                |role: ServiceRole| listeners.iter().find(|l| l.role == role).map(|l| l.port);
            assert_eq!(port(ServiceRole::Lobby), Some(20100), "{title}");
            assert_eq!(port(ServiceRole::Menu), Some(20101), "{title}");
            assert_eq!(port(ServiceRole::Account), Some(account), "{title}");
            // And not PES6's, which is the mistake the shared lobby invites.
            assert!(
                listeners.iter().all(|l| l.port < 20200 || l.port > 20203),
                "{title} bound a 2006 port: {listeners:?}",
            );
        }
    }

    /// A title's own port is a second listener for its role, marked so it is
    /// never advertised, and listed after every default so a lookup that takes
    /// the first listener for a role finds the default.
    #[test]
    fn an_own_port_is_a_second_listener_after_the_defaults() {
        use super::*;
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes2013\"\nports = { gate = 15010 }\n\
             own_ports = { gate = 25010, http = 25080, asset = 25001 }\n\
             [[titles]]\ntitle = \"pes2017\"\n",
        )
        .unwrap();
        let listeners = config.listeners().unwrap();
        let gates: Vec<(u16, bool)> = listeners
            .iter()
            .filter(|l| l.title == Title::Pes2013 && l.role == ServiceRole::Gate)
            .map(|l| (l.port, l.own))
            .collect();
        assert_eq!(gates, vec![(15010, false), (25010, true)]);
        let last_default = listeners.iter().rposition(|l| !l.own).unwrap();
        let first_own = listeners.iter().position(|l| l.own).unwrap();
        assert!(last_default < first_own, "{listeners:?}");
        assert_eq!(
            config.own_http_ports(),
            vec![
                OwnHttpPort {
                    title: Title::Pes2013,
                    service: HttpService::Discovery,
                    port: 25080
                },
                OwnHttpPort {
                    title: Title::Pes2013,
                    service: HttpService::Assets,
                    port: 25001
                },
            ],
        );
    }

    /// Giving titles the same number for a role is how a service port is
    /// shared, across eras too: the first frame tells the framing apart.
    #[test]
    fn titles_given_one_service_port_are_one_shared_service() {
        use super::*;
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes5\"\nports = { account = 21000, menu = 21001, lobby = 21002 }\n\
             [[titles]]\ntitle = \"pes6\"\nports = { account = 21000, menu = 21001, lobby = 21002 }\n\
             [[titles]]\ntitle = \"pes2012\"\ngate_default = true\n\
             ports = { account = 21000, menu = 21001, chat = 21003 }\n\
             [[titles]]\ntitle = \"pes2013\"\nports = { account = 21000, menu = 21001, chat = 21003 }\n",
        )
        .unwrap();
        let listeners = config.listeners().expect("a service port may be shared");
        let plans = config.shared_services(&listeners);
        let plan = |port: u16| plans.iter().find(|p| p.port == port).expect("a plan");
        assert_eq!(plans.len(), 4, "{plans:?}");
        assert_eq!(plan(21000).role, ServiceRole::Account);
        assert_eq!(
            plan(21000).group.titles,
            vec![Title::Pes2012, Title::Pes5, Title::Pes6, Title::Pes2013],
            "the flagged default first, then file order",
        );
        assert_eq!(plan(21000).group.default, Title::Pes2012);
        // A port only one title is given is not a plan; PES 2013 and PES 2012
        // share chat, PES5 and PES6 share lobby.
        assert_eq!(plan(21002).group.titles, vec![Title::Pes5, Title::Pes6]);
        assert_eq!(plan(21003).group.default, Title::Pes2012);
    }

    #[test]
    fn a_service_port_is_shared_by_role_and_never_with_a_gate_or_an_own_port() {
        use super::*;
        // One port for two roles of two titles.
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes5\"\nports = { account = 21010 }\n\
             [[titles]]\ntitle = \"pes6\"\nports = { menu = 21010 }\n",
        )
        .unwrap();
        assert!(matches!(
            config.listeners(),
            Err(ConfigError::PortCollision(21010, _, _))
        ));
        // A service port of one title on another title's gate.
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes5\"\n\
             [[titles]]\ntitle = \"pes6\"\nports = { account = 16001 }\n",
        )
        .unwrap();
        assert!(config.listeners().is_err());
        // One title cannot give two of its own roles the same port.
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes6\"\nports = { account = 21012, menu = 21012 }\n",
        )
        .unwrap();
        assert!(config.listeners().is_err());
        // An own port is a hook move for one title, never shared.
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes5\"\nports = { account = 21013 }\n\
             [[titles]]\ntitle = \"pes6\"\nown_ports = { account = 21013 }\n",
        )
        .unwrap();
        assert!(config.listeners().is_err());
    }

    /// The frame check reads a body format per title; the key-value era's own
    /// table is `BodyFormat::of`, and the two must not drift.
    #[test]
    fn the_shared_service_body_kinds_are_the_envelopes_body_formats() {
        use pes_era_keyvalue::envelope::BodyFormat;
        use pes_service_gate::service_detect::{body_kind_of, BodyKind};
        for title in Title::ALL {
            let expected = (title.era() == Era::KeyValue).then(|| match BodyFormat::of(*title) {
                BodyFormat::Text => BodyKind::Text,
                BodyFormat::Json => BodyKind::Json,
                BodyFormat::MessagePack => BodyKind::MessagePack,
            });
            assert_eq!(body_kind_of(*title), expected, "{title}");
        }
    }

    /// Titles of one gate group dial one port. The listener list holds a gate
    /// for each, all on that port, and `shared_gates` names the port once with
    /// the titles it serves and the default it falls back to.
    #[test]
    fn titles_that_dial_one_gate_are_one_shared_gate() {
        use super::*;
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes2017\"\nports = { account = 10002 }\n\
             [[titles]]\ntitle = \"pes2019\"\nports = { account = 10022 }\n\
             [[titles]]\ntitle = \"pes2021\"\ngate_default = true\n\
             [[titles]]\ntitle = \"pes2015\"\n\
             [[titles]]\ntitle = \"pes2016\"\nports = { account = 15811 }\n",
        )
        .unwrap();
        let listeners = config.listeners().expect("one gate group may share a port");
        let gates: Vec<_> = listeners
            .iter()
            .filter(|l| l.role == ServiceRole::Gate)
            .collect();
        assert_eq!(gates.len(), 5);
        let plans = config.shared_gates(&listeners);
        assert_eq!(plans.len(), 2, "{plans:?}");
        let steam = plans.iter().find(|p| p.port == 10000).unwrap();
        assert_eq!(
            steam.group.titles,
            vec![Title::Pes2017, Title::Pes2019, Title::Pes2021]
        );
        assert_eq!(steam.group.default, Title::Pes2021);
        let fifteen = plans.iter().find(|p| p.port == 15800).unwrap();
        assert_eq!(fifteen.group.titles, vec![Title::Pes2015, Title::Pes2016]);
        // Nothing flagged: the first of the group in file order.
        assert_eq!(fifteen.group.default, Title::Pes2015);
    }

    /// A shared port is for titles that dial it. Two others on one gate port
    /// are a mistake, and so is a gate on a port another role holds.
    #[test]
    fn a_gate_port_is_shared_only_within_a_group() {
        use super::*;
        let err = |text: &str| Config::from_toml(text).unwrap().listeners().unwrap_err();
        assert!(matches!(
            err(
                "[[titles]]\ntitle = \"pes2013\"\nports = { gate = 28010 }\n\
                 [[titles]]\ntitle = \"pes2010\"\n"
            ),
            ConfigError::PortCollision(28010, _, _)
        ));
        assert!(matches!(
            err("[[titles]]\ntitle = \"pes2016\"\n\
                 [[titles]]\ntitle = \"pes2017\"\nports = { gate = 15800 }\n"),
            ConfigError::PortCollision(15800, _, _)
        ));
        assert!(matches!(
            err(
                "[[titles]]\ntitle = \"pes2018\"\nports = { account = 10000 }\n\
                 [[titles]]\ntitle = \"pes2019\"\n"
            ),
            ConfigError::PortCollision(10000, _, _)
        ));
        // A group sharing a port of its own choosing is the same thing.
        let moved = Config::from_toml(
            "[[titles]]\ntitle = \"pes2018\"\nports = { gate = 19000, account = 19002 }\n\
             [[titles]]\ntitle = \"pes2019\"\nports = { gate = 19000, account = 19003 }\n",
        )
        .unwrap();
        let listeners = moved.listeners().unwrap();
        assert_eq!(moved.shared_gates(&listeners)[0].port, 19000);
    }

    /// A title alone on its gate is not a shared gate.
    #[test]
    fn one_title_on_a_gate_binds_it_directly() {
        use super::*;
        let config = Config::from_toml("[[titles]]\ntitle = \"pes2021\"\n").unwrap();
        let listeners = config.listeners().unwrap();
        assert!(config.shared_gates(&listeners).is_empty());
    }

    /// An own gate port stays one title's: the hook-moved setups keep working
    /// beside a shared gate.
    #[test]
    fn an_own_gate_port_is_not_part_of_a_shared_gate() {
        use super::*;
        let config = Config::from_toml(
            "[[titles]]\ntitle = \"pes2018\"\nports = { gate = 0 }\nown_ports = { gate = 21000 }\n\
             [[titles]]\ntitle = \"pes2019\"\n",
        )
        .unwrap();
        let listeners = config.listeners().unwrap();
        assert!(config.shared_gates(&listeners).is_empty());
    }

    /// PES6 and WE2007 both hard-code 10881. One owns the default and the
    /// other is served on its own port only, which its hooked clients reach.
    /// Their lobby and menu defaults collide too, but those are not hard-coded:
    /// the client learns them from the server, so they are simply configured.
    #[test]
    fn two_titles_with_one_hardcoded_port_can_share_a_host() {
        use super::*;
        let clash =
            Config::from_toml("[[titles]]\ntitle = \"pes6\"\n[[titles]]\ntitle = \"we2007\"\n")
                .unwrap();
        assert!(matches!(
            clash.listeners(),
            Err(ConfigError::PortCollision(..))
        ));

        let shared = Config::from_toml(
            "[[titles]]\ntitle = \"pes6\"\n\
             [[titles]]\ntitle = \"we2007\"\nports = { gate = 0, lobby = 20300, menu = 20301 }\n\
             own_ports = { gate = 20881 }\n",
        )
        .unwrap();
        let listeners = shared.listeners().unwrap();
        let gate = |title| {
            listeners
                .iter()
                .filter(|l| l.title == title && l.role == ServiceRole::Gate)
                .map(|l| (l.port, l.own))
                .collect::<Vec<_>>()
        };
        assert_eq!(gate(Title::Pes6), vec![(10881, false)]);
        assert_eq!(gate(Title::We2007), vec![(20881, true)]);
    }

    #[test]
    fn own_ports_are_checked_like_every_other_port() {
        use super::*;
        let err = |text: &str| Config::from_toml(text).unwrap().listeners().unwrap_err();
        assert!(matches!(
            err("[[titles]]\ntitle = \"pes2013\"\nports = { gate = 15010 }\nown_ports = { gate = 15010 }\n"),
            ConfigError::PortCollision(15010, ..)
        ));
        assert!(matches!(
            err("[[titles]]\ntitle = \"pes6\"\nown_ports = { http = 25080 }\n"),
            ConfigError::HttpNotInEra(..)
        ));
        assert!(matches!(
            err("[[titles]]\ntitle = \"pes2013\"\nown_ports = { nonsense = 1 }\n"),
            ConfigError::UnknownRole(..)
        ));
        let http = Config::from_toml(
            "http_port = 25080\n[[titles]]\ntitle = \"pes2013\"\nown_ports = { http = 25080 }\n",
        )
        .unwrap();
        let listeners = http.listeners().unwrap();
        assert!(matches!(
            http.http_port(&listeners),
            Err(ConfigError::PortCollision(25080, ..))
        ));
    }

    /// No two listeners may want the same port.
    ///
    /// The default configuration asked for 10881 twice: once as PES6's gate,
    /// which for that era is the news service, and once as an ordinary lobby
    /// listener. The process died at start-up with a bare "address already in
    /// use" naming neither port nor service. Every test passed, because no test
    /// started the server.
    #[test]
    fn no_configuration_asks_for_a_port_twice() {
        use super::*;
        let configs = [
            Config::default(),
            Config::from_toml("[[titles]]\ntitle = \"pes5\"\n").unwrap(),
            Config::from_toml("[[titles]]\ntitle = \"pes2013\"\n").unwrap(),
            Config::from_toml("[[titles]]\ntitle = \"pes6\"\n[[titles]]\ntitle = \"pes5\"\n")
                .unwrap(),
        ];
        for config in configs {
            let listeners = config.listeners().expect("resolves");
            let mut ports: Vec<u16> = listeners.iter().map(|l| l.port).collect();
            ports.sort_unstable();
            let mut unique = ports.clone();
            unique.dedup();
            assert_eq!(ports, unique, "duplicate port in {listeners:?}");
        }
    }

    /// A deployment that names only key-value titles binds none of the
    /// fixed-binary era's ports.
    ///
    /// A PES 2021 configuration used to bind its own four and PES6's four as
    /// well, then announce itself as serving PES6, because the fallback that
    /// exists for an empty configuration triggered on "no fixed-binary titles"
    /// instead.
    #[test]
    fn a_key_value_deployment_binds_nothing_from_the_other_era() {
        use super::*;
        let config =
            Config::from_toml("[[titles]]\ntitle = \"pes2021\"\nports = { gate = 15010 }\n")
                .unwrap();
        let listeners = config.listeners().expect("resolves");
        assert!(!listeners.is_empty(), "the configured gate is bound");
        for listener in &listeners {
            assert_eq!(listener.title, Title::Pes2021, "{listener:?}");
            assert!(
                !(20100..=20203).contains(&listener.port) && listener.port != 10881,
                "bound a fixed-binary port: {listener:?}",
            );
        }
    }

    /// Key-value-only options on a fixed-binary title are named rather than
    /// silently ignored, because the operator would otherwise keep waiting for
    /// an effect that was never coming.
    #[test]
    fn a_server_list_option_on_the_wrong_era_is_an_error() {
        let config =
            Config::from_toml("[[titles]]\ntitle = \"pes6\"\nserve_server_list = true\n").unwrap();
        assert!(matches!(
            config.listeners(),
            Err(ConfigError::ServerListNotInEra(t)) if t == "pes6",
        ));
    }

    /// A key-value title gets one on the port its client actually uses.
    #[test]
    fn a_key_value_title_gets_the_port_its_client_looks_for() {
        let config = Config::from_toml("[[titles]]\ntitle = \"pes2013\"\n").unwrap();
        let listeners = config.listeners().unwrap();
        assert_eq!(config.http_port(&listeners), Ok(Some(DEFAULT_HTTP_PORT)));
    }

    /// Because binding 80 needs privilege this server has no other reason to want.
    #[test]
    fn the_http_bind_differs_from_the_advertised_port() {
        let config = Config::from_toml(
            "http_port = 80\nasset_port = 80\nhttp_bind = \"127.0.0.1:18080\"\n[[titles]]\ntitle = \"pes2013\"\n",
        )
        .unwrap();
        let listeners = config.listeners().unwrap();
        assert_eq!(config.http_port(&listeners), Ok(Some(80)));
        assert_eq!(
            config.http_bind_addr(),
            Ok(Some("127.0.0.1:18080".parse().unwrap()))
        );
        let unset = Config::from_toml("[[titles]]\ntitle = \"pes2013\"\n").unwrap();
        assert_eq!(unset.http_bind_addr(), Ok(None));
        let bad = Config::from_toml("http_bind = \"18080\"\n").unwrap();
        assert!(matches!(
            bad.http_bind_addr(),
            Err(ConfigError::BindAddress {
                key: "http_bind",
                ..
            })
        ));
    }

    #[test]
    fn the_http_port_is_overridable() {
        let config =
            Config::from_toml("http_port = 8080\n[[titles]]\ntitle = \"pes2013\"\n").unwrap();
        assert_eq!(
            config.http_port(&config.listeners().unwrap()),
            Ok(Some(8080))
        );
    }

    /// An override on a fixed-binary deployment is honoured. Nothing serves the
    /// PES6 client over HTTP, but an operator who asked for the listener asked
    /// for it, and refusing would be a surprise with no benefit.
    #[test]
    fn an_explicit_http_port_binds_whatever_the_era() {
        let config = Config::from_toml("http_port = 8080\n").unwrap();
        assert_eq!(
            config.http_port(&config.listeners().unwrap()),
            Ok(Some(8080))
        );
    }

    /// Caught at start-up with the rest of the validation, rather than as a
    /// listener that quietly lost a race and never came up.
    #[test]
    fn an_http_port_that_collides_with_a_service_is_an_error() {
        let config =
            Config::from_toml("http_port = 15010\n[[titles]]\ntitle = \"pes2013\"\n").unwrap();
        let listeners = config.listeners().unwrap();
        assert!(matches!(
            config.http_port(&listeners),
            Err(ConfigError::PortCollision(15010, _, _)),
        ));
    }

    use super::*;

    #[test]
    fn the_default_configuration_serves_pes6_as_it_always_did() {
        // Adding a configuration file must not change what happens without one.
        let listeners = Config::default().listeners().expect("valid");
        let ports: BTreeMap<&str, u16> = listeners
            .iter()
            .map(|l| (l.role.as_str(), l.port))
            .collect();
        assert_eq!(ports["gate"], 10881);
        assert_eq!(ports["lobby"], 20200);
        assert_eq!(ports["menu"], 20201);
        assert_eq!(ports["account"], 20202);
        assert!(listeners.iter().all(|l| l.title == Title::Pes6));
    }

    #[test]
    fn several_titles_run_side_by_side() {
        // The reason for one process rather than one per title.
        let config = Config::from_toml(
            r#"
            advertise_ip = "10.0.0.1"
            [[titles]]
            title = "pes6"
            [[titles]]
            title = "pes5"
            "#,
        )
        .expect("parses");
        let listeners = config.listeners().expect("valid");
        assert!(listeners
            .iter()
            .any(|l| l.title == Title::Pes6 && l.port == 10881));
        assert!(listeners
            .iter()
            .any(|l| l.title == Title::Pes5 && l.port == 16001));
        assert!(listeners
            .iter()
            .any(|l| l.title == Title::Pes5 && l.port == 20100));
    }

    #[test]
    fn a_port_collision_is_refused_at_start_up() {
        // PES6 and WE2007 both hardcode gate port 10881, so this pair cannot run
        // on defaults. Two listeners racing for a port leaves the loser silently
        // absent and the client that needed it hanging.
        let config = Config::from_toml(
            r#"
            [[titles]]
            title = "pes6"
            [[titles]]
            title = "we2007"
            "#,
        )
        .expect("parses");
        assert!(matches!(
            config.listeners(),
            Err(ConfigError::PortCollision(10881, _, _))
        ));
    }

    #[test]
    fn moving_a_port_resolves_the_collision() {
        // Which is the point of the ports being configurable at all.
        let config = Config::from_toml(
            r#"
            [[titles]]
            title = "pes6"
            [[titles]]
            title = "we2007"
            ports = { gate = 10882, lobby = 20210, menu = 20211 }
            "#,
        )
        .expect("parses");
        let listeners = config.listeners().expect("valid");
        assert!(listeners
            .iter()
            .any(|l| l.title == Title::We2007 && l.port == 10882));
    }

    #[test]
    fn a_key_value_title_asks_for_six_listeners() {
        // The generation splits matching and chat out of the lobby, so a
        // configuration that assumed four would silently under-serve it.
        let config = Config::from_toml("[[titles]]\ntitle = \"pes2013\"\n").expect("parses");
        let listeners = config.listeners().expect("valid");
        assert_eq!(
            listeners.len(),
            1,
            "only the gate has a default port so far"
        );
        assert_eq!(listeners[0].port, 15010);
        assert_eq!(Title::Pes2013.spec().roles.len(), 6);
    }

    #[test]
    fn an_unknown_title_names_the_ones_that_exist() {
        let err = Config::from_toml("[[titles]]\ntitle = \"pes2099\"\n")
            .expect("parses")
            .listeners()
            .expect_err("unknown");
        let ConfigError::UnknownTitle(name, known) = err else {
            panic!("{err:?}")
        };
        assert_eq!(name, "pes2099");
        assert!(known.contains("pes6"), "{known}");
    }

    #[test]
    fn a_role_the_title_does_not_have_is_refused_rather_than_ignored() {
        // Silently ignoring it leaves an operator waiting for a listener that
        // was never going to appear.
        let err = Config::from_toml("[[titles]]\ntitle = \"pes6\"\nports = { chat = 20300 }\n")
            .expect("parses")
            .listeners()
            .expect_err("pes6 folds chat into its lobby");
        assert!(matches!(err, ConfigError::RoleNotInTitle(_, _)));
    }

    #[test]
    fn an_unknown_role_name_is_refused() {
        let err = Config::from_toml("[[titles]]\ntitle = \"pes6\"\nports = { lobbies = 20300 }\n")
            .expect("parses")
            .listeners()
            .expect_err("typo");
        assert!(matches!(err, ConfigError::UnknownRole(_, _)));
    }

    #[test]
    fn the_same_title_twice_is_refused() {
        let err = Config::from_toml("[[titles]]\ntitle = \"pes6\"\n[[titles]]\ntitle = \"pes6\"\n")
            .expect("parses")
            .listeners()
            .expect_err("duplicate");
        assert!(matches!(err, ConfigError::DuplicateTitle(_)));
    }

    #[test]
    fn an_unknown_field_is_refused_rather_than_dropped() {
        // A typo in a configuration file that is silently ignored is the same
        // class of failure as a silently dropped packet: everything looks fine
        // and the setting has no effect.
        assert!(Config::from_toml("advertize_ip = \"10.0.0.1\"").is_err());
    }

    #[test]
    fn auth_defaults_to_open_and_the_web_panel_defaults_to_off() {
        let config = Config::default();
        assert_eq!(config.auth_mode(), Ok(pes_identity::AuthMode::Open));
        assert_eq!(config.web.port, 0, "no port opened without being asked");
    }

    #[test]
    fn auth_mode_is_configurable() {
        let config = Config::from_toml("[auth]\nmode = \"registered\"\n").unwrap();
        assert_eq!(config.auth_mode(), Ok(pes_identity::AuthMode::Registered));
    }

    /// the reference deployment admits registered accounts only, for every title.
    #[test]
    fn the_shared_host_configuration_is_registered_and_linked_only() {
        let config = Config::from_toml(include_str!("../../../deploy/revoserver.full.toml"))
            .expect("the deployment configuration parses");
        assert_eq!(config.auth_mode(), Ok(pes_identity::AuthMode::Registered));
        assert_eq!(
            config.steam_auth_mode(),
            Ok(pes_identity::AuthMode::Registered)
        );
        assert_eq!(config.auth.steam_login, "linked");
        // Every title that has a service is configured; MGO2 has none.
        for title in pes_proto::Title::ALL {
            if title.spec().roles.is_empty() {
                continue;
            }
            assert!(
                config.titles.iter().any(|t| t.title == title.spec().id),
                "{} is missing from the deployment configuration",
                title.spec().id
            );
        }
    }

    #[test]
    fn steam_login_follows_the_auth_mode_unless_linked() {
        let open = Config::default();
        assert_eq!(open.steam_auth_mode(), Ok(pes_identity::AuthMode::Open));
        let registered = Config::from_toml("[auth]\nmode = \"registered\"\n").unwrap();
        assert_eq!(
            registered.steam_auth_mode(),
            Ok(pes_identity::AuthMode::Registered)
        );
        let linked = Config::from_toml("[auth]\nsteam_login = \"linked\"\n").unwrap();
        assert_eq!(linked.auth_mode(), Ok(pes_identity::AuthMode::Open));
        assert_eq!(
            linked.steam_auth_mode(),
            Ok(pes_identity::AuthMode::Registered)
        );
        let bound = Config::from_toml("[auth]\nsteam_login = \"bound\"\n").unwrap();
        assert_eq!(
            bound.steam_auth_mode(),
            Ok(pes_identity::AuthMode::Registered)
        );
        assert!(bound.steam_login_bound());
        assert!(!linked.steam_login_bound());
        let typo = Config::from_toml("[auth]\nsteam_login = \"link\"\n").unwrap();
        assert_eq!(
            typo.steam_auth_mode(),
            Err(ConfigError::UnknownSteamLogin("link".into()))
        );
    }

    #[test]
    fn an_unknown_auth_mode_is_named_rather_than_silently_treated_as_open() {
        let config = Config::from_toml("[auth]\nmode = \"strict\"\n").unwrap();
        assert_eq!(
            config.auth_mode(),
            Err(ConfigError::UnknownAuthMode("strict".into()))
        );
    }

    #[test]
    fn lobby_types_and_the_disconnect_policy_are_configurable() {
        let config = Config::from_toml(
            "[disconnects]\nrecord = \"loss\"\nplayer = 0\nopponent = 3\n\n\
             [[titles]]\ntitle = \"pes6\"\n\
             lobbies = [{ name = \"Training\", stats = false }, { name = \"Top\", divisions = [\"2\", \"1\"] }, { name = \"Open\" }]\n",
        )
        .unwrap();
        assert_eq!(
            config.disconnects,
            pes_world::model::DisconnectPolicy::Loss {
                player: 0,
                opponent: 3
            }
        );
        let lobbies = &config.titles[0].lobbies;
        assert_eq!(lobbies[0].type_code(), Some(0x20));
        assert_eq!(lobbies[1].type_code(), Some(0b1_1000));
        assert_eq!(lobbies[2].type_code(), None);
        assert_eq!(
            Config::default().disconnects,
            pes_world::model::DisconnectPolicy::Score
        );
    }

    #[test]
    fn chat_filter_stats_and_settings_are_configurable() {
        let config = Config::from_toml(
            "show_stats = false\nstore_settings = false\n[chat]\nbanned_words = [\"x\"]\nwarning = \"no\"\n",
        )
        .unwrap();
        assert!(!config.show_stats && !config.store_settings);
        assert_eq!(config.chat.banned_words, vec!["x".to_string()]);
        let default = Config::default();
        assert!(
            default.show_stats && default.store_settings && default.chat.banned_words.is_empty()
        );
    }

    #[test]
    fn cup_entrant_expiry_is_off_unless_set() {
        assert_eq!(Config::default().cups.entrant_expiry_secs(), None);
        assert_eq!(
            Config::from_toml("[cups]\nentrant_expiry_hours = 0\n")
                .unwrap()
                .cups
                .entrant_expiry_secs(),
            None
        );
        assert_eq!(
            Config::from_toml("[cups]\nentrant_expiry_hours = 48\n")
                .unwrap()
                .cups
                .entrant_expiry_secs(),
            Some(48 * 3600)
        );
        assert!(Config::from_toml("[cups]\nnonsense = 1\n").is_err());
    }

    #[test]
    fn the_access_rules_are_configurable_and_off_by_default() {
        let config = Config::from_toml(
            "[access]\nbanned_ips = [\"192.0.2.7\", \"nonsense\", \"10.1/16\", \"172.16.\"]\nmax_users = 50\none_login_per_account = true\ncompare_roster_hash = true\n",
        )
        .unwrap();
        assert_eq!(
            config.access.banned(),
            vec!["192.0.2.7", "10.1/16", "172.16."]
        );
        assert_eq!(config.access.max_users, 50);
        assert!(config.access.one_login_per_account && config.access.compare_roster_hash);
        assert!(!config.access.replace_duplicate_login);
        assert_eq!(config.access.repair_after_secs, None);
        assert_eq!(
            Config::from_toml("[access]\nrepair_after_secs = 30\n")
                .unwrap()
                .access
                .repair_after_secs,
            Some(30)
        );
        assert!(
            Config::from_toml("[access]\nreplace_duplicate_login = true\n")
                .unwrap()
                .access
                .replace_duplicate_login
        );
        assert!(!config.access.require_roster_hash);
        assert_eq!(Config::default().access, AccessConfig::default());
    }

    #[test]
    fn a_season_closes_on_the_last_day_of_the_month_at_23_58_utc() {
        // 2026-10-05 12:00 UTC closes 2026-10-31 23:58.
        let oct5 = 1_791_201_600;
        assert_eq!(next_season_close(oct5), 1_793_491_080);
        // Once that minute has passed, the next is 2026-11-30 23:58.
        assert_eq!(next_season_close(1_793_491_080), 1_796_083_080);
        // December rolls into January's end.
        let dec31 = 1_798_761_480 - 60;
        assert_eq!(next_season_close(dec31 + 120), 1_801_439_880);
        assert!(!Config::default().seasons.enabled);
    }

    #[test]
    fn the_non_steam_settings_default_and_are_configurable() {
        assert!(!Config::default().access.compare_version_before_match);
        let config = Config::from_toml("[access]\ncompare_version_before_match = true\n").unwrap();
        assert!(config.access.compare_version_before_match);
        assert_eq!(
            Config::default().auth.nonsteam_window_secs,
            pes_identity::nonsteam::DEFAULT_WINDOW_SECS
        );
        let config = Config::from_toml("[auth]\nnonsteam_window_secs = 120\n").unwrap();
        assert_eq!(config.auth.nonsteam_window_secs, 120);
    }

    #[test]
    fn compare_checksum_before_match_is_off_by_default_and_configurable() {
        assert!(!Config::default().access.compare_checksum_before_match);
        let config = Config::from_toml("[access]\ncompare_checksum_before_match = true\n").unwrap();
        assert!(config.access.compare_checksum_before_match);
    }

    #[test]
    fn smtp_tls_defaults_to_none_and_is_configurable() {
        assert_eq!(Config::default().email.tls, SmtpTls::None);
        let config = Config::from_toml("[email]\ntls = \"starttls\"\n").unwrap();
        assert_eq!(config.email.tls, SmtpTls::Starttls);
        let config = Config::from_toml("[email]\ntls = \"tls\"\n").unwrap();
        assert_eq!(config.email.tls, SmtpTls::Tls);
    }

    #[test]
    fn notify_channels_defaults_to_email_when_configured_and_game_otherwise() {
        let mut config = Config::default();
        assert_eq!(
            config.notify_channels(),
            vec![NotifyChannel::Game],
            "no mail server: game only"
        );
        config.email.enabled = true;
        assert_eq!(
            config.notify_channels(),
            vec![NotifyChannel::Email],
            "mail configured: same as before this existed"
        );
    }

    #[test]
    fn an_explicit_notify_channels_list_is_used_exactly_as_given() {
        let config =
            Config::from_toml("[notify]\nchannels = [\"webhook\", \"game\", \"nonsense\"]\n")
                .unwrap();
        // "webhook" is named but no `webhook_url` is set, so it is dropped;
        // "nonsense" is not a known channel and is also dropped. What is left
        // is exactly the order the operator gave for the rest.
        assert_eq!(config.notify_channels(), vec![NotifyChannel::Game]);

        let with_url =
            Config::from_toml("[notify]\nchannels = [\"webhook\", \"email\"]\nwebhook_url = \"https://example.test/hook\"\n")
                .unwrap();
        assert_eq!(
            with_url.notify_channels(),
            vec![NotifyChannel::Webhook, NotifyChannel::Email]
        );
    }

    #[test]
    fn notify_config_is_off_by_default() {
        assert_eq!(Config::default().notify, NotifyConfig::default());
        assert!(Config::default().notify.channels.is_empty());
        assert!(Config::default().notify.webhook_url.is_empty());
    }

    #[test]
    fn the_web_panel_port_is_configurable() {
        let config = Config::from_toml("[web]\nport = 8000\n").unwrap();
        assert_eq!(config.web.port, 8000);
    }

    #[test]
    fn steam_verify_defaults_to_openid_and_is_configurable() {
        let config = Config::default();
        assert_eq!(config.steam_verify_mode(), Ok(SteamVerifyMode::OpenId));

        let exists = Config::from_toml("[web]\nsteam_verify = \"exists\"\n").unwrap();
        assert_eq!(exists.steam_verify_mode(), Ok(SteamVerifyMode::Exists));

        let none = Config::from_toml("[web]\nsteam_verify = \"none\"\n").unwrap();
        assert_eq!(none.steam_verify_mode(), Ok(SteamVerifyMode::None));

        let code = Config::from_toml("[web]\nsteam_verify = \"profile_code\"\n").unwrap();
        assert_eq!(code.steam_verify_mode(), Ok(SteamVerifyMode::ProfileCode));
    }

    #[test]
    fn the_public_url_is_configured_or_derived_from_the_advertised_address() {
        let set =
            Config::from_toml("[web]\nport = 8080\npublic_url = \"https://pes.example.com/\"\n")
                .unwrap();
        assert_eq!(set.web_public_url(), "https://pes.example.com");

        let derived =
            Config::from_toml("advertise_ip = \"203.0.113.7\"\n[web]\nport = 8080\n").unwrap();
        assert_eq!(derived.web_public_url(), "http://203.0.113.7:8080");

        let v6 = Config::from_toml("advertise_ip = \"2001:db8::7\"\n[web]\nport = 8080\n").unwrap();
        assert_eq!(v6.web_public_url(), "http://[2001:db8::7]:8080");
    }

    #[test]
    fn an_unknown_steam_verify_mode_is_named_rather_than_silently_treated_as_a_default() {
        let config = Config::from_toml("[web]\nsteam_verify = \"strict\"\n").unwrap();
        assert_eq!(
            config.steam_verify_mode(),
            Err(ConfigError::UnknownSteamVerifyMode("strict".into())),
        );
    }

    #[test]
    fn lobbies_are_per_title() {
        let config = Config::from_toml(
            r#"
            [[titles]]
            title = "pes6"
            lobbies = [{ name = "England" }, { name = "Italy", capacity = 50 }]
            "#,
        )
        .expect("parses");
        let lobbies = &config.titles[0].lobbies;
        assert_eq!(lobbies.len(), 2);
        assert_eq!(lobbies[0].capacity, 100, "the default");
        assert_eq!(lobbies[1].capacity, 50);
    }

    #[test]
    fn advertise_ip_is_public_detects_private_addresses() {
        // Loopback IPv4
        let config = Config::from_toml("advertise_ip = \"127.0.0.1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        let config = Config::from_toml("advertise_ip = \"127.255.255.255\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        // RFC 1918 private ranges
        let config = Config::from_toml("advertise_ip = \"10.0.0.1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        let config = Config::from_toml("advertise_ip = \"172.16.0.1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        let config = Config::from_toml("advertise_ip = \"192.168.1.1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        // Link-local
        let config = Config::from_toml("advertise_ip = \"169.254.1.1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        // Loopback IPv6
        let config = Config::from_toml("advertise_ip = \"::1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        // Link-local IPv6
        let config = Config::from_toml("advertise_ip = \"fe80::1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        // Private unicast IPv6 (fc00::/7)
        let config = Config::from_toml("advertise_ip = \"fc00::1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());

        let config = Config::from_toml("advertise_ip = \"fd00::1\"\n").unwrap();
        assert!(!config.advertise_ip_is_public());
    }

    #[test]
    fn advertise_ip_is_public_detects_public_addresses() {
        // Public IPv4
        let config = Config::from_toml("advertise_ip = \"8.8.8.8\"\n").unwrap();
        assert!(config.advertise_ip_is_public());

        let config = Config::from_toml("advertise_ip = \"203.0.113.42\"\n").unwrap();
        assert!(config.advertise_ip_is_public());

        // Public IPv6
        let config = Config::from_toml("advertise_ip = \"2001:db8::1\"\n").unwrap();
        assert!(config.advertise_ip_is_public());

        // "auto" counts as public
        let config = Config::from_toml("advertise_ip = \"auto\"\n").unwrap();
        assert!(config.advertise_ip_is_public());

        let config = Config::from_toml("advertise_ip = \"AUTO\"\n").unwrap();
        assert!(config.advertise_ip_is_public());

        // Unparseable values are treated as public (conservative: don't allow
        // test aids unless proven private)
        let config = Config::from_toml("advertise_ip = \"example.com\"\n").unwrap();
        assert!(config.advertise_ip_is_public());
    }

    #[test]
    fn active_test_aids_detects_environment_variables() {
        // Save original env vars and restore after test
        let saved_phantoms = std::env::var("PES21_PHANTOMS").ok();
        let saved_variant = std::env::var("PES21_VARIANT").ok();
        let saved_team_data = std::env::var("PES21_TEAM_DATA_DIR").ok();

        std::env::set_var("PES21_PHANTOMS", "5");
        let config = Config::default();
        let aids = config.active_test_aids();
        assert!(aids.contains(&"PES21_PHANTOMS"));

        std::env::remove_var("PES21_PHANTOMS");
        std::env::set_var("PES21_VARIANT", "some_variant");
        let config = Config::default();
        let aids = config.active_test_aids();
        assert!(aids.contains(&"PES21_VARIANT"));

        std::env::remove_var("PES21_VARIANT");
        std::env::set_var("PES21_TEAM_DATA_DIR", "/some/dir");
        let config = Config::default();
        let aids = config.active_test_aids();
        assert!(aids.contains(&"PES21_TEAM_DATA_DIR"));

        // Restore original env vars
        std::env::remove_var("PES21_TEAM_DATA_DIR");
        if let Some(v) = saved_phantoms {
            std::env::set_var("PES21_PHANTOMS", v);
        }
        if let Some(v) = saved_variant {
            std::env::set_var("PES21_VARIANT", v);
        }
        if let Some(v) = saved_team_data {
            std::env::set_var("PES21_TEAM_DATA_DIR", v);
        }
    }

    #[test]
    fn active_test_aids_detects_phantom_session_members_config() {
        let config = Config::from_toml("[pes2013]\nphantom_session_members = true\n").unwrap();
        let aids = config.active_test_aids();
        assert!(aids.contains(&"phantom_session_members"));

        let config = Config::from_toml("[pes2013]\nphantom_session_members = false\n").unwrap();
        let aids = config.active_test_aids();
        assert!(!aids.contains(&"phantom_session_members"));
    }

    #[test]
    fn test_aids_allowed_by_config_do_not_prevent_startup() {
        let config =
            Config::from_toml("advertise_ip = \"203.0.113.1\"\n[server]\nallow_test_aids = true\n")
                .unwrap();
        assert!(config.advertise_ip_is_public());
        assert!(config.server.allow_test_aids);
    }
}

#[cfg(test)]
mod stun_alternate_tests {
    use super::*;

    /// With no alternate configured STUN still has the next port, which
    /// PES6's network test needs; `none` turns it off.
    #[test]
    fn the_stun_alternate_defaults_to_the_next_port() {
        let primary: std::net::SocketAddr = "0.0.0.0:3478".parse().unwrap();
        let mut config = Config::default();
        assert_eq!(
            config.alternate(primary),
            Ok(Some("0.0.0.0:3479".parse().unwrap()))
        );
        config.stun_alternate = "none".into();
        assert_eq!(config.alternate(primary), Ok(None));
        config.stun_alternate = ":4000".into();
        assert_eq!(
            config.alternate(primary),
            Ok(Some("0.0.0.0:4000".parse().unwrap()))
        );
    }
}

#[cfg(test)]
mod small_vm_limits {
    use super::*;

    #[test]
    fn the_blocking_pool_and_hash_slots_have_small_defaults_and_parse() {
        let config = Config::default();
        assert_eq!((config.argon2_slots, config.blocking_threads), (0, 0));
        let config = Config::from_toml("argon2_slots = 1\nblocking_threads = 16\n").unwrap();
        assert_eq!((config.argon2_slots, config.blocking_threads), (1, 16));
    }
}
