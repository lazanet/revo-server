//! The HTTP endpoints a PES 2021 client is handed in `CMD_GET_URLLIST`.
//!
//! Seventeen of them, and they are not one kind of thing.
//!
//! **The EULA paths are fetched twice, by two different things, which want
//! different bytes.** The Steam overlay opens them to show a player: that
//! request arrives with a `Valve Steam GameOverlay` user agent followed by a
//! fetch for `/favicon.ico`, and it wants HTML. The game fetches them too, to
//! read rather than display, and it reads what it receives as a C string.
//!
//! The game's side is **observed**, disassembled out of a retail PES 2017 in
//! `docs/pes2017-terms.md`. `TaskGetEura` hands the transaction a 64 KiB buffer
//! embedded in its own heap-allocated task object, the transaction stores the
//! pointer and size and neither clears nor terminates the buffer, and the task
//! then calls `strlen` on it and compares it against `""`. So the length of the
//! document is carried by a terminator inside the body and by nothing else:
//! `Content-Length` is never consulted for it. A document without one sends
//! `strlen` off the end of the buffer into uninitialised heap, and the garbage
//! length that comes back is what asked for 1.79 GiB and killed the client.
//!
//! An earlier revision of this comment said the client "does not render the
//! agreement itself". It does fetch it itself, and serving that fetch a browser
//! document is what killed it.
//!
//! The rest are service endpoints the game reads itself, and nothing
//! establishes what any of them returns.
//!
//! # What this serves and what it does not
//!
//! | Path | Status |
//! |---|---|
//! | `/eula/*`, asked for by the overlay | Served. HTML, from configuration |
//! | `/eula/*`, asked for by the game | Served. The same text, plain and NUL-terminated |
//! | `/ranking/*` | Served from the World's records; see [`crate::rankings`] |
//! | `/myclub/present/receive`, `/konamiid/api`, `/store/link`, `/gamerelay/local`, `/playdata/match` | Served; see [`crate::account_services`] |
//! | `/avatar/service/*` | Served: the avatar the player uploaded, see `AssetService::avatar` |
//! | every other advertised path | Answered with an empty object, and logged |
//! | anything else | 404 |
//!
//! The second row is a seam, not an implementation. Answering is better than
//! refusing because a refusal sends the client down an error branch for a
//! service it has not been told is missing, and an empty object is the smallest
//! defined thing to answer with. What each one should really contain has to come
//! from a capture of a client that gets far enough to use it.

/// Text fields on PES 2017's agreement screen, named `contract_text_0` upwards.
///
/// **Observed**, disassembled: `0x3457305` stores `0xc` into the screen's row
/// count, and the fill loop at `0x3456eef` runs that many times, taking
/// `lines[scroll + i]` each time **without checking the line vector is that
/// long**. The scrolling path at `0x3457278` does check. So a document that
/// wraps to fewer than twelve lines is read past the end of the vector on the
/// first draw, and the client dies before it can be scrolled.
#[allow(dead_code)] // referenced from documentation only
const CONTRACT_ROWS: usize = 12;

/// The shortest document that can be relied on to fill those rows.
///
/// The client wraps on width, not on newlines: `FontStrAnalyze@menucomponent`
/// takes the document as one C string at `0x33d9d09` and nothing in its code
/// compares a byte against `\n`. Padding a short notice with blank lines was
/// tried against a retail client and changed nothing, which is what that
/// predicts. So the floor is a byte count, and it is **chosen**, not observed:
/// twelve rows would have to hold more than 340 characters each before this
/// were too small, and no field on that screen is anywhere near that wide.
const MIN_DOCUMENT_BYTES: usize = 4096;

/// The documents PES 2013's top menu fetches over HTTP, by path.
///
/// Each carries its own `result="NOERR"`. The body is the whole reply the
/// command gets: the scene judges the request by that field and shows "An
/// unexpected problem has occurred" for anything else, and a body with no
/// `result` at all is read as a failure (observed on a retail client, which
/// fetched both documents and still stopped there). The NICKNAME document begins the same way.
///
/// Both say "none": this server runs no competitions, keeps no rankings and
/// awards no nicknames, so every count is zero and every list empty. The
/// competition records (`last_compe`, `compe_notice`, `mlo_*`) and their
/// `error_*` flags are left out rather than invented; the consumer takes its
/// defaults for a field that is not there and goes on (run under emulation).
/// Field names are the consumers' own: FUN_0063e2c0 for TOPMENU, and the
/// command's schema for NICKNAME.
fn top_menu_document(path: &str) -> Option<&'static str> {
    match path {
        "/pes2013/topmenu" => Some(
            "result=\"NOERR\",rank_list_num=0,rank_list=[],\
             div3_rank_list_num=0,div3_rank_list=[],\
             div4_rank_list_num=0,div4_rank_list=[],\
             div5_rank_list_num=0,div5_rank_list=[],\
             ml_popular_rank_num=0,ml_popular_rank_list=[],\
             commu_versus_rank_list_num=0,commu_versus_rank_list=[]",
        ),
        "/pes2012/topmenu" => Some(
            "result=\"NOERR\",div1_rank_list_num=0,div1_rank_list=[],\
             div2_rank_list_num=0,div2_rank_list=[],\
             div3_rank_list_num=0,div3_rank_list=[],\
             div4_rank_list_num=0,div4_rank_list=[],\
             div5_rank_list_num=0,div5_rank_list=[]",
        ),
        "/pes2013/nickname" => Some("result=\"NOERR\",nickname_list_num=0,nickname_list=[]"),
        _ => None,
    }
}

/// A document the game reads as a C string, terminated and not padded.
///
/// The padding [`nul_terminated`] adds is for the terms screen's row count; a
/// record needs only the terminator, and the tokenizer skips spaces anyway.
fn terminated(text: &str) -> Vec<u8> {
    let mut out = text.as_bytes().to_vec();
    out.push(0);
    out
}

/// The bytes of a terms document as the game reads it.
///
/// Two things the game needs that a browser does not. It reads the body as a C
/// string out of a 64 KiB buffer nothing cleared, so the terminator has to be
/// in the body; a leading NUL reads as no document at all and fails the fetch.
/// And its agreement screen indexes [`CONTRACT_ROWS`] rows into the wrapped
/// text whatever the text is, so a document short enough to wrap to fewer rows
/// than that is read past the end of the line vector.
///
/// The padding is spaces because the client wraps on width: a run of them
/// carries width and breaks like any other text, and it shows as nothing.
fn nul_terminated(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let body = &bytes[..end];

    let padding = MIN_DOCUMENT_BYTES.saturating_sub(body.len());

    let mut out = Vec::with_capacity(body.len() + padding + 1);
    out.extend_from_slice(body);
    out.extend(std::iter::repeat_n(b' ', padding));
    out.push(0);
    out
}

/// A configured HTML terms document as plain text, for a client that shows
/// what it is given: the `<title>` element is dropped, every other tag is
/// removed, and a closing `</p>` becomes a blank line.
fn html_to_plain(html: &str) -> String {
    let mut text = html.to_string();
    if let (Some(start), Some(end)) = (text.find("<title>"), text.find("</title>")) {
        if start < end {
            text.replace_range(start..end + "</title>".len(), "");
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    let mut tag = String::new();
    for c in text.chars() {
        match (in_tag, c) {
            (false, '<') => {
                in_tag = true;
                tag.clear();
            }
            (true, '>') => {
                in_tag = false;
                if tag.eq_ignore_ascii_case("/p") || tag.eq_ignore_ascii_case("br") {
                    out.push_str("\n\n");
                }
            }
            (true, _) => tag.push(c),
            (false, _) => out.push(c),
        }
    }
    out.trim().to_string()
}

/// Where PES 2017's endpoints live. Mirrors `gateinfo::PES2017_URL_PREFIX`.
const PES2017_PREFIX: &str = "/pes2017";
/// PES 2014's documents live under this prefix and keep it: its paths are
/// routed by their full name (see [`AssetService::pes2014`]), and its replies
/// are JSON like PES 2017's.
const PES2014_PREFIX: &str = "/pes2014/";
/// Where the url list of PES 2015 and PES 2016 puts their terms documents (`gateinfo::PES2015_EULA_PREFIX` in the key-value era crate).
const PES2015_PREFIX: &str = "/pes2015";
/// PES 2016's player boards (`gateinfo::PES2016_URL_PREFIX`).
const PES2016_PREFIX: &str = "/pes2016";
/// PES 2018's endpoints. PES 2017's dialect (JSON replies, no live data), under
/// its own prefix so its boards list PES 2018 players and not PES 2017's.
/// Mirrors `gateinfo::PES2018_URL_PREFIX`.
const PES2018_PREFIX: &str = "/pes2018";
/// PES 2019's endpoints. Same older-generation treatment as PES 2017's (no
/// live data), but its HTTP replies are MessagePack, not JSON: READ in its
/// image, the body-format global for HTTP (0x1431058e4) is set to 1 at start-up
/// and the HTTP body handler (0x14e87ade0) passes it to the parser.
const PES2019_PREFIX: &str = "/pes2019";
/// PES 2020's endpoints, treated as PES 2019's: MessagePack, and no live data,
/// because the files a deployment holds are PES 2021's. Mirrors
/// `gateinfo::PES2020_URL_PREFIX`.
const PES2020_PREFIX: &str = "/pes2020";

/// Whether `path` is under PES 2019's or PES 2020's prefix: the
/// older-generation treatment (no live data) with MessagePack replies.
fn msgpack_older_generation(path: &str) -> bool {
    let path = normalise(path);
    path.starts_with(PES2019_PREFIX) || path.starts_with(PES2020_PREFIX)
}

/// An empty object in the dialect `path`'s title reads. PES 2019 and PES 2020
/// decode every reply as MessagePack (READ: format globals `0x1431058e0` and
/// `0x1431058e4` set to 1 at `0x1493ba25b`), so `{}` reads as the fixint 123;
/// its decoder (`0x14e86e910`) then walked 123 map entries over the stack and
/// PES 2019 died of an access violation opening myClub VS COM (OBSERVED,
/// `docs/pes2019-vscom-entry.md`). `0x80` is MessagePack's empty map.
fn empty_object(path: &str) -> HttpResponse {
    if msgpack_older_generation(path) {
        HttpResponse::octet_stream(200, vec![0x80])
    } else {
        HttpResponse::json(200, "{}")
    }
}

/// The answer for a request under PES 2019's or PES 2020's prefix that no
/// route took. Their HTTP reply decoder runs on every body whatever the status
/// (INFERRED from the shared body handler; whether it runs on a non-200 status
/// is not read), and a text body such as `not found` would be read as
/// MessagePack. The status stays 404 and the body is the empty map. `None` for
/// every other title, which keeps its plain-text 404.
pub fn unrouted_messagepack_response(path: &str) -> Option<HttpResponse> {
    msgpack_older_generation(path).then(|| HttpResponse::octet_stream(404, vec![0x80]))
}

/// The engine generation PES 2017 reports as, from its own user agent.
const PES2017_GENERATION: u32 = 16;

/// PES 2010's `gameid_auth` form fields (READ: `pes2010.exe` 0x1174750 and
/// 0x117473c). PES 2013 posts `konami_id` and `passwd` to the same url.
const GAME_ID_FIELD: &str = "game_id";
const GAME_ID_PASSWORD_FIELD: &str = "game_id_password";

use pes_proto::kv::KvMessage;
use pes_proto::kv2021;
use std::sync::Arc;

use crate::http::{HttpRequest, HttpResponse};
use crate::livedata::LiveDataSet;

/// The EULA documents, by the path segment that names each.
///
/// `pes`, `myclub` and `privacy-policy` are the three a client is offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EulaDocuments {
    /// Served for any document that has no more specific text.
    pub fallback: String,
    pub by_name: Vec<(String, String)>,
}

impl Default for EulaDocuments {
    /// A short notice rather than a licence.
    ///
    /// A deployment running this is not Konami and cannot offer Konami's terms,
    /// so the honest default says what the server is. It is HTML because a
    /// browser is what reads it.
    fn default() -> Self {
        Self {
            fallback: concat!(
                "<!doctype html><meta charset=\"utf-8\">",
                "<title>Notice</title>",
                "<p>This server is an independent, open-source server. ",
                "It is not affiliated with or endorsed by Konami, and offers no ",
                "terms on Konami's behalf. It is provided for interoperability ",
                "research, without warranty.</p>",
            )
            .to_string(),
            by_name: Vec::new(),
        }
    }
}

impl EulaDocuments {
    pub fn with(mut self, name: &str, html: &str) -> Self {
        self.by_name.push((name.to_string(), html.to_string()));
        self
    }

    fn get(&self, name: &str) -> &str {
        self.by_name
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, html)| html.as_str())
            .unwrap_or(&self.fallback)
    }
}

/// The one operator-editable notice, shared and updatable without a restart.
///
/// `None` means an operator has never saved one through the web panel, and
/// every `/eula/*` document falls back to [`EulaDocuments`] exactly as it did
/// before this existed - including a deployment's own `notice_html`
/// configuration, wired in at start-up. Once an operator saves a notice this
/// wins for every document: the panel edits one text, not three.
///
/// The text is plain, with a blank line between paragraphs; [`notice_html`]
/// and [`notice_plain`] render it for a browser and for the game
/// respectively. See [`crate::assets`]'s module doc for why the two need
/// different bytes.
#[derive(Clone, Default)]
pub struct NoticeFeed(std::sync::Arc<std::sync::RwLock<std::sync::Arc<Option<String>>>>);

impl NoticeFeed {
    pub fn new(text: Option<String>) -> Self {
        Self(Arc::new(std::sync::RwLock::new(Arc::new(text))))
    }

    pub fn snapshot(&self) -> Arc<Option<String>> {
        match self.0.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    pub fn set(&self, text: Option<String>) {
        match self.0.write() {
            Ok(mut guard) => *guard = Arc::new(text),
            Err(poisoned) => *poisoned.into_inner() = Arc::new(text),
        }
    }
}

/// Escape a plain-text notice and turn its blank-line-separated paragraphs
/// into `<p>`s, for a browser: the Steam overlay and anything else that reads
/// `/eula/*` as HTML.
///
/// A single newline inside a paragraph becomes `<br>` rather than a space, so
/// an operator's line breaks survive; a run of blank lines starts a new
/// paragraph rather than an empty one.
pub fn notice_html(text: &str) -> String {
    let paragraphs: String = text
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| format!("<p>{}</p>", html_escape(p).replace('\n', "<br>")))
        .collect();
    format!("<!doctype html><meta charset=\"utf-8\"><title>Notice</title>{paragraphs}")
}

/// The same notice for the game, which reads it as plain text and not HTML.
/// [`nul_terminated`] already pads it to the row count the terms screen
/// indexes and terminates it the way the client's own buffer needs.
pub fn notice_plain(text: &str) -> Vec<u8> {
    nul_terminated(text)
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The endpoints advertised in the URL list, minus the EULA documents.
///
/// Listed so an unrouted request can be told apart from one this project knows
/// about and has not built. The names are the `type` values the client indexes
/// the URL list by.
pub const ADVERTISED_SERVICES: &[&str] = &[
    "/auth/steam",
    "/livedata/LiveDataSetFlow",
    "/livedata/LiveDataSetFlowOnMode",
    "/livedata/LiveDataSetFlowOffMode",
    "/livedata/LiveDataSetFlowExhibition",
    "/livedata/LiveDataSetEditData",
    "/avatar/service/AVATAR",
    "/avatar/service/CMD_GET_AVATAR_HTTP",
    "/gamerelay",
    "/gamerelay/qualitychecklist",
    "/ntl/turn/serverlist",
    "/asset/dmm-top",
    "/asset/weekly-info-banner",
    "/ranking/RANK",
    "/ranking/RANK_BYID",
    "/ranking/DIVISION_RANK",
    "/ranking/DIVISION_RANK_BYID",
    "/ranking/CLAN_RANKING",
    "/ranking/CLAN_RANKING_BYID",
    "/ranking/MYCLUB_RANKING",
    "/ranking/MYCLUB_RANKING_BYID",
    "/ranking/MYCLUB_WEEKLY_RANKING",
    "/ranking/MYCLUB_WEEKLY_RANKING_BYID",
    "/myclub/present/receive",
    "/konamiid/api",
    "/store/link",
    "/gamerelay/local",
    "/playdata/match",
];

/// Told the platform id a client authenticated with.
///
/// The id arrives here, over HTTP, and is wanted by the gate, over TCP, which
/// has no way to learn it. A callback rather than a shared store so this crate
/// does not have to know what the gate keeps or where.
pub type SeenPlatformId = Arc<dyn Fn(&str) + Send + Sync>;

/// Told the Konami ID and the second line of every successful `gameid_auth`
/// reply. The client folds that line into its TCP login hash, which is how the
/// game's own login proves it passed this check (see
/// `pes_era_keyvalue::konami_login`). A callback for the same reason as
/// [`SeenPlatformId`]. The third argument is the account the check resolved,
/// when a gate was configured and found one.
pub type KonamiIssued = Arc<dyn Fn(&str, &str, Option<pes_world::ids::UserId>) + Send + Sync>;

/// The avatar a player uploaded with `CMD_SET_AVATAR`, by the player's `pid`:
/// its fields as they were sent (`avatar_data_size`, `avatar_data`,
/// `avatar_md5`), or `None` for a player who has uploaded none. A callback for
/// the same reason as [`SeenPlatformId`].
pub type AvatarSource = Arc<dyn Fn(i64) -> Option<Vec<(String, String)>> + Send + Sync>;

/// A diagnostic relay endpoint for `CMD_GET_GAMERELAY`: players for whom
/// `applies` is true are told to use the relay (`SC`) at `host:port`.
/// `applies` is a callback for the same reason as [`SeenPlatformId`]: group
/// membership lives in the World.
#[derive(Clone)]
pub struct RelayProbe {
    pub host: String,
    pub port: u16,
    pub applies: Arc<dyn Fn(i64) -> bool + Send + Sync>,
}

/// The forwarding game relay `CMD_GET_GAMERELAY` names when it is on: a
/// player for whom `endpoint` gives a port is told to use the relay (`SC`) at
/// `host:port`, the port its match was given. `endpoint` is a callback because
/// which match a player is in lives in the World and the ports belong to the
/// relay service, neither of which this crate sees. `None` from it leaves the
/// answer to [`RelayProbe`], or peer to peer.
#[derive(Clone)]
pub struct GameRelay {
    pub host: String,
    pub endpoint: Arc<dyn Fn(i64) -> Option<u16> + Send + Sync>,
}

/// The TURN server `CMD_GET_TURN_SERVER_LIST` names, with a login minted for
/// the asking player. `credentials` is a callback because the secret that
/// keys them belongs to the TURN server, not to this crate.
#[derive(Clone)]
pub struct TurnList {
    /// Host the client sends its Allocate to; reachable from the client's
    /// own interface (the client binds its UDP sockets to its LAN address).
    pub host: String,
    pub port: u16,
    /// The TLS-over-TCP port, the one the client connects to.
    pub tls_port: u16,
    /// `(id, pw)` for the player `pid`.
    pub credentials: Arc<dyn Fn(i64) -> (String, String) + Send + Sync>,
}

/// Answers a key-value title's HTTP command from the lobby's own state: given
/// the path and the posted form, the record the command's consumer reads, or
/// `None` for a path it does not serve. A callback because that state lives in
/// the key-value crate, which this one does not depend on.
pub type KeyValueDocuments = Arc<dyn Fn(&str, &[(String, String)]) -> Option<String> + Send + Sync>;

/// Answers a download whose body is bytes, not a key-value record: given the
/// path, the file, or `None` for a path it does not serve. PES 2012's Master
/// League player parameter file.
pub type BinaryDocuments = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

#[derive(Clone, Default)]
pub struct AssetService {
    /// See [`BinaryDocuments`].
    pub binary_documents: Option<BinaryDocuments>,
    /// See [`KeyValueDocuments`]. PES 2013's Master League rankings.
    pub key_value_documents: Option<KeyValueDocuments>,
    pub eula: EulaDocuments,
    pub seen_platform_id: Option<SeenPlatformId>,
    pub konami_issued: Option<KonamiIssued>,
    /// The data files this deployment offers. See [`crate::livedata`].
    pub live_data: LiveDataSet,
    /// Where a client should fetch them, as it will be told in the manifest.
    ///
    /// The same base the url list is built from. The client is told rather than
    /// assuming, so a deployment behind a different address still works.
    pub base_url: String,
    /// The engine generation this listener serves, when it is one title's own
    /// port. `None` on the shared port, where each request's generation is
    /// worked out from its path and user agent. See [`Self::caller_generation`].
    pub generation: Option<u32>,
    /// Where a Konami ID (PES 2013) or a SteamID (PES 2017/2021) is checked
    /// against the account table.
    ///
    /// `None` preserves this crate's behaviour before an identity layer
    /// existed: every login is accepted. With a gate configured, an unknown
    /// credential is either provisioned (`AuthMode::Open`) or refused
    /// (`AuthMode::Registered`), and a banned account is refused either way.
    pub login: Option<pes_identity::LoginGate>,
    /// The gate PES 2017 and PES 2021's `CMD_AUTH_STEAM` is checked against
    /// when it differs from [`Self::login`], so an operator can require a
    /// linked SteamID there without changing the other titles' logins. `None`
    /// uses `login`.
    pub steam_login: Option<pes_identity::LoginGate>,
    /// Checks the ticket a non-Steam client sends in place of a Steam one. See
    /// [`pes_identity::nonsteam`].
    pub nonsteam: pes_identity::nonsteam::TicketChecker,
    /// The web panel's operator-editable notice, read fresh on every
    /// `/eula/*` request. See [`NoticeFeed`].
    pub notice: NoticeFeed,
    /// Bounds on PES 2013's Konami ID login. Clones share their state, so
    /// every listener built from one value enforces one set of limits.
    pub konami_limits: KonamiIdLimits,
    /// The records the ranking boards answer from. `None` answers every
    /// board empty. See [`crate::rankings`].
    pub standings: Option<Arc<dyn crate::rankings::Standings>>,
    /// Where `CMD_GET_AVATAR_HTTP` reads uploaded avatars. `None` answers
    /// every player as having none.
    pub avatars: Option<AvatarSource>,
    /// Off (`None`) answers every `CMD_GET_GAMERELAY` as peer to peer.
    pub relay_probe: Option<RelayProbe>,
    /// Off (`None`) leaves `CMD_GET_GAMERELAY` to `relay_probe`. Asked first
    /// when both are on.
    pub game_relay: Option<GameRelay>,
    /// Off (`None`) answers `CMD_GET_TURN_SERVER_LIST` with no servers.
    pub turn: Option<TurnList>,
    /// What the present box, the Konami ID API and their siblings read. See
    /// [`crate::account_services`].
    pub account: crate::account_services::AccountState,
}

/// How often PES 2013's Konami ID login may be tried, and how fast it may
/// create accounts.
#[derive(Clone, Debug)]
pub struct KonamiIdLimits {
    /// Attempts per address, whatever name they try.
    pub per_ip: crate::limit::RateLimiter<std::net::IpAddr>,
    /// Failures per name, whatever address they come from.
    pub lockout: crate::limit::LoginLockout,
    /// Accounts created by an unknown name in open mode. Share the web
    /// panel's, so the hourly cap is one number for the server.
    pub creation: crate::limit::AccountCreation,
}

impl KonamiIdLimits {
    /// **Chosen.** A client logs in once per session and retries a failure a
    /// few times; ten at once and one every six seconds after that covers a
    /// household behind one address without letting a script guess quickly.
    pub const BURST: u32 = 10;
    pub const PER_SECOND: f64 = 1.0 / 6.0;
}

impl Default for KonamiIdLimits {
    fn default() -> Self {
        Self {
            per_ip: crate::limit::RateLimiter::new(Self::BURST, Self::PER_SECOND),
            lockout: crate::limit::LoginLockout::default(),
            creation: crate::limit::AccountCreation::default(),
        }
    }
}

impl std::fmt::Debug for AssetService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetService")
            .field("eula", &self.eula)
            .field("seen_platform_id", &self.seen_platform_id.is_some())
            .field("live_data", &self.live_data)
            .finish()
    }
}

impl PartialEq for AssetService {
    /// The callback is not compared; two services with the same documents are
    /// the same service as far as any caller here is concerned.
    fn eq(&self, other: &Self) -> bool {
        self.eula == other.eula
            && self.live_data == other.live_data
            && self.generation == other.generation
    }
}

impl Eq for AssetService {}

impl AssetService {
    /// The host part of [`Self::base_url`], which is where this server's STUN
    /// listener is too.
    fn stun_host(&self) -> String {
        let rest = self.base_url.split("://").last().unwrap_or(&self.base_url);
        let authority = rest.split('/').next().unwrap_or(rest);
        authority
            .rsplit_once(':')
            .map_or(authority, |(h, _)| h)
            .to_string()
    }

    /// Answer a request, or `None` if it is not one of these endpoints.
    pub fn route(&self, request: &HttpRequest) -> Option<HttpResponse> {
        let path = normalise(&request.path);
        // PES 2015 and PES 2016 read their terms as plain text, and their user
        // agent is not PES 2017's, so the url list puts those documents under
        // a prefix of their own. OBSERVED: served as HTML the client showed
        // the closing tag as text.
        let under_pes2015_prefix = path.starts_with(PES2015_PREFIX);
        // A game asks under its own prefix, because the gate put it there when
        // it handed out the url list. Everything below routes on the path with
        // the prefix removed, so one set of handlers serves every generation.
        let path = path
            .strip_prefix(PES2017_PREFIX)
            .or_else(|| path.strip_prefix(PES2015_PREFIX))
            .or_else(|| path.strip_prefix(PES2016_PREFIX))
            .or_else(|| path.strip_prefix(PES2018_PREFIX))
            .or_else(|| path.strip_prefix(PES2019_PREFIX))
            .or_else(|| path.strip_prefix(PES2020_PREFIX))
            .map(str::to_string)
            .unwrap_or(path);
        // Which title is asking. The TCP side cannot tell them apart, so this
        // is the only place a deployment serving more than one generation can
        // see who is on the other end.
        tracing::debug!(
            path = %path,
            caller = %crate::caller::describe_request(&request.user_agent, &request.host),
            "asset request",
        );
        if let Some(name) = path.strip_prefix("/eula/") {
            if name.is_empty() || name.contains('/') {
                return None;
            }
            // Two different things fetch these, and they want different bytes.
            // The Steam overlay browser fetches them to show a player, and
            // wants HTML. The game reads its copy as a C string out of a buffer
            // nothing terminated for it, so its copy carries the terminator.
            //
            // The user agent is what separates them, and it is reliable: the
            // game names itself `WinningEleven/<generation>` and the overlay
            // does not.
            let for_the_game = under_pes2015_prefix
                || crate::caller::engine_generation(&request.user_agent).is_some();
            tracing::info!(
                document = name,
                caller = %crate::caller::describe_request(&request.user_agent, &request.host),
                framing = if for_the_game { "nul-terminated" } else { "html" },
                "eula document fetched",
            );
            // An operator's saved notice wins over the static configuration
            // for every document name: the panel edits one text, not three.
            // `None` (nobody has ever saved one) keeps this deployment's own
            // `EulaDocuments`, including whatever `notice_html` it was
            // configured with, exactly as before this feed existed.
            return Some(match self.notice.snapshot().as_ref() {
                Some(text) if for_the_game => HttpResponse::octet_stream(200, notice_plain(text)),
                Some(text) => HttpResponse::html(200, notice_html(text)),
                None if under_pes2015_prefix => HttpResponse::octet_stream(
                    200,
                    nul_terminated(&html_to_plain(self.eula.get(name))),
                ),
                None if for_the_game => {
                    HttpResponse::octet_stream(200, nul_terminated(self.eula.get(name)))
                }
                None => HttpResponse::html(200, self.eula.get(name)),
            });
        }

        if path.starts_with("/auth/") {
            return Some(self.authenticate(request, &path));
        }

        // PES 2019 asks its gate host for a STUN address over plain HTTP
        // before the gate connection, at a path of its own that carries no
        // prefix from the url list (READ, `docs/pes2019-bringup.md`: the query
        // is `platform=...&region=REGION_xx`, the body is stored verbatim in a
        // 512-byte buffer and reported back as `stun_addr`). The format of the
        // body is not read; the bare host of this server is CHOSEN.
        // PES 2020 does the same at `/pes20_x64/stun/get_stun_addr.php` (READ,
        // docs/pes2020-bringup.md; the same query and the same 0x1ff-byte body
        // check).
        if matches!(
            path.as_str(),
            "/pes19_x64/stun/get_stun_addr.php"
                | "/pes19_x64/stun/get_stun_addr"
                | "/pes20_x64/stun/get_stun_addr.php"
                | "/pes20_x64/stun/get_stun_addr"
        ) {
            return Some(HttpResponse::text(200, self.stun_host()));
        }

        if let Some(kind) = path.strip_prefix(PES2014_PREFIX) {
            return Some(self.pes2014(request, kind, &path));
        }

        // PES 2013's Konami ID check. Advertised as `GAMEID_AUTH` in that
        // title's url list and, until now, answered with a 404 by a server that
        // had told the client where to find it.
        let msgpack_title = msgpack_older_generation(&request.path);
        if !msgpack_title && path == "/pes2013/gameid_auth" {
            return Some(self.gameid_auth(request));
        }

        // PES 2010 posts its PC specification (`gameid=...&spec=...`) to the
        // `PC_SPEC` url before it asks for a ranking, and stops at a 404
        // (OBSERVED: Overall Rankings sent nothing else and showed "Not
        // registered."). The spec is not kept; the reply is a bare NOERR
        // (CHOSEN, the client's reader is not read).
        if !msgpack_title && path == "/pes2013/pcspec.bin" && request.method == "POST" {
            return Some(HttpResponse::octet_stream(
                200,
                "result=\"NOERR\"".to_string(),
            ));
        }

        // The two HTTP commands PES 2013's top-menu scene runs after the menu
        // server's own exchange: CMD_GET_TOPMENU_INFO (urltype TOPMENU) and
        // CMD_GET_NICKNAME_COMPE (urltype NICKNAME). A command of this kind that
        // cannot be fetched gets `result="ERR_CLIENT_SENDFAIL"` from the client
        // itself, and the scene at 0x643aa9 answers any result but NOERR or
        // ERR_DATABASE with "An unexpected problem has occurred while
        // communicating with the PES2013 server." (observed on a retail client,
        // traced to the poster at 0x5747c0).
        //
        // The body reaches the command's consumer as is, not wrapped: run under
        // emulation (tools/pes13/emu), FUN_0063e2c0 finds `rank_list_num` in a
        // bare record and nothing in one wrapped as `read_buffer="..."`.
        if let Some(body) = top_menu_document(&path).filter(|_| !msgpack_title) {
            tracing::info!(
                method = %request.method,
                path = %path,
                body = ?request.body,
                "top menu document fetched",
            );
            // A deployment that keeps standings answers the top menu's
            // division rankings from them; the static document is the rest.
            let fields = form_fields(&request.body);
            let kept = self
                .key_value_documents
                .as_ref()
                .and_then(|documents| documents(&path, &fields));
            return Some(HttpResponse::octet_stream(
                200,
                terminated(kept.as_deref().unwrap_or(body)),
            ));
        }

        if let Some(documents) = self.binary_documents.as_ref().filter(|_| !msgpack_title) {
            if let Some(body) = documents(&path) {
                tracing::info!(path = %path, bytes = body.len(), "binary document fetched");
                return Some(HttpResponse::octet_stream(200, body));
            }
        }

        // The same kind of command, answered from what players did: the client
        // POSTs the command's fields as a form, with `msg` naming it
        // (observed, `pid=1&lang=EN&client=NETCLIENT&msg=CMD_GET_NICKNAME_COMPE&url=...`),
        // and reads the body as the reply record.
        if let Some(documents) = self.key_value_documents.as_ref().filter(|_| !msgpack_title) {
            if let Some(body) = documents(&path, &form_fields(&request.body)) {
                tracing::info!(path = %path, "key-value document fetched");
                return Some(HttpResponse::octet_stream(200, terminated(&body)));
            }
        }

        if let Some(name) = path.strip_prefix("/livedata/files/wire/") {
            return Some(match self.live_data.read(name) {
                Some(bytes) => {
                    tracing::info!(file = name, bytes = bytes.len(), "live data file sent");
                    HttpResponse::octet_stream(200, bytes)
                }
                // Named in a manifest this server sent, and then not there.
                None => {
                    tracing::warn!(file = name, "live data file asked for and not held");
                    HttpResponse::text(404, "")
                }
            });
        }

        if let Some(flow) = path
            .strip_prefix("/livedata/")
            .filter(|f| f.starts_with("LiveDataSet"))
        {
            return Some(self.live_data_flow(request, flow));
        }

        if path == "/gamerelay"
            || path == "/gamerelay/qualitychecklist"
            || path == "/ntl/turn/serverlist"
        {
            return Some(self.match_service(request, &path));
        }

        if path == "/avatar/service/AVATAR" || path == "/avatar/service/CMD_GET_AVATAR_HTTP" {
            return Some(self.avatar(request));
        }

        if let Some(board) = path
            .strip_prefix("/ranking/")
            .and_then(crate::rankings::Board::of_kind)
        {
            return Some(self.ranking(request, board));
        }

        if let Some(kind) = crate::account_services::kind_of(&path) {
            let fields = form_fields(&request.body);
            let reply = crate::account_services::answer(kind, &fields, &self.account);
            tracing::info!(
                kind,
                fields = %describe_fields(&request.body),
                result = reply.text("result").unwrap_or(""),
                "account service requested",
            );
            return Some(self.command_reply(request, &reply));
        }

        // PES 2017's competition scene downloads an ad file from this kind
        // of url (see `pes_era_keyvalue::gateinfo::PES2017_EXTRA_URL_KINDS`).
        // None is held, and the client ends the job on a refusal.
        if path == "/asset/adfile" || path == "/asset/agent-banner" {
            return Some(HttpResponse::octet_stream(404, Vec::new()));
        }

        if ADVERTISED_SERVICES.contains(&path.as_str()) {
            // Logged at info because collecting these is the whole point of
            // running them before they are built: the method and the body a
            // real client sends are what would let one be implemented.
            //
            tracing::info!(
                method = %request.method,
                path = %path,
                body = ?request.body,
                "advertised endpoint reached, and this server has no answer for it yet",
            );
            return Some(empty_object(&request.path));
        }

        None
    }
}

impl AssetService {
    /// The two HTTP commands a paired PES 2021 client sends before it connects
    /// to its opponent.
    ///
    /// `CMD_GET_GAMERELAY` (posted to `/gamerelay`) says whether the match runs
    /// peer to peer or through a relay. Its reply is a MessagePack map
    /// (`CmdGetGamerelayResult`, `0x141c51fd0`, read from the client), and a
    /// reply the client cannot read as one leaves its `result` empty: the
    /// client then reports `ER_MATCHING_RETRY` and abandons the attempt
    /// (observed, when this was answered with `{}`). `game_sycom` is `P2P`
    /// unless [`GameRelay`] or [`RelayProbe`] names an endpoint for the
    /// player; the relay fields are read only for `SC`.
    ///
    /// `CMD_GET_TURN_SERVER_LIST` (posted to `/ntl/turn/serverlist`) names the
    /// configured TURN server, or is answered with `result` alone when there is
    /// none: the client then carries on without TURN (read from its session
    /// task).
    fn match_service(&self, request: &HttpRequest, path: &str) -> HttpResponse {
        let fields = form_fields(&request.body);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        let default_msgid = match path {
            "/gamerelay" => "CMD_GET_GAMERELAY",
            "/gamerelay/qualitychecklist" => "CMD_GET_GAMERELAY_QUALITYCHECKLIST",
            _ => "CMD_GET_TURN_SERVER_LIST",
        };
        tracing::info!(path, fields = %describe_fields(&request.body), "match service requested");
        let mut reply = KvMessage::new();
        reply
            .set_text("msgid", get("msgid").unwrap_or(default_msgid))
            .set_num(
                "rqid",
                get("rqid").and_then(|v| v.parse().ok()).unwrap_or(0),
            )
            .set_text("result", "NOERR");
        if path == "/gamerelay" {
            // CHOSEN, diagnostic and off by default: the relay fields are read
            // only for `SC` (`0x141095dd0`), and what the client then sends to
            // `ip_addr:port` is not known; see `RelayProbe`.
            let pid = get("pid").and_then(|v| v.parse::<i64>().ok());
            let relayed = self.game_relay.as_ref().and_then(|r| {
                pid.and_then(|pid| (r.endpoint)(pid))
                    .map(|port| (r.host.as_str(), port))
            });
            let probe = || {
                self.relay_probe
                    .as_ref()
                    .filter(|p| pid.is_some_and(|pid| (p.applies)(pid)))
                    .map(|p| (p.host.as_str(), p.port))
            };
            match relayed.or_else(probe) {
                // CHOSEN: `gamerelay_index` and `grid` are 1. What Konami's
                // values meant (a relay farm's index, a region) is not known,
                // and the client is not seen to act on either before it sends
                // to `ip_addr:port`.
                Some((host, port)) => {
                    tracing::info!(pid, host, port, "game relay issued");
                    reply
                        .set_text("game_sycom", "SC")
                        .set_num("gamerelay_index", 1)
                        .set_text("ip_addr", host)
                        .set_num("port", i64::from(port))
                        .set_num("grid", 1);
                }
                None => {
                    reply.set_text("game_sycom", "P2P");
                }
            }
        }
        if path == "/ntl/turn/serverlist" {
            if let Some(turn) = &self.turn {
                // READ (`0x141e571b0`): each entry is `zone`, `address`,
                // `port` and `tls_port`; `id`, `pw` and `origin` are read
                // from the top level, one login for every server, and the
                // reply handler (`0x141218540`) stores them beside the list.
                // An empty `id` or `pw` makes the client treat the list as
                // stale (`0x1411e7d50`): it clears and refetches it, and its
                // TURN client (`0x1411f83e0`) never allocates. The list store
                // (`0x14123ec10`) keeps an entry only when `port` and
                // `tls_port` are both non-zero. OBSERVED: given such an entry
                // the client connects over TCP to `tls_port` and speaks TLS
                // 1.2, never UDP to `port`, and with `server_certificate`
                // empty it accepts a self-signed certificate.
                let pid = get("pid").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                let (id, pw) = (turn.credentials)(pid);
                let mut server = KvMessage::new();
                server
                    .set_num("zone", 0)
                    .set_text("address", &turn.host)
                    .set_num("port", i64::from(turn.port))
                    .set_num("tls_port", i64::from(turn.tls_port));
                reply
                    .set_list("turn_server_list", vec![server])
                    .set_text("id", &id)
                    .set_text("pw", &pw)
                    .set_text("origin", "")
                    .set_text("server_certificate", "")
                    .set_num("server_certificate_data_size", 0);
                tracing::info!(pid, host = %turn.host, port = turn.port, tls_port = turn.tls_port, "turn server list issued");
            }
        }
        // No relays, so nothing to rate: both lists empty. The client reads
        // `result` first (command schema), and without it shows
        // `C_IBJL_0008_200` on the Online Divisions screen (observed, both
        // clients, when this was answered with `{}`).
        if path == "/gamerelay/qualitychecklist" {
            reply
                .set_num("quality_check_data_num", 0)
                .set_list("quality_check_data_list", Vec::new())
                .set_num("quality_list_num", 0)
                .set_list("quality_list", Vec::new());
        }
        self.command_reply(request, &reply)
    }

    /// `CMD_GET_AVATAR_HTTP`: the avatar the player named by `pid` uploaded.
    ///
    /// The request is `msgid`, `rqid`, `urltype` (`AVATAR`, the default its
    /// request class installs), `client` and `pid` (observed, both schemas).
    /// The reply's `avatar_data_size` is a number and `avatar_data` and
    /// `avatar_md5` are text (observed, PES 2021's document decoder at
    /// `0x141bb7220` and PES 2017's HTTP row), and each goes back as the
    /// uploader sent it, which is the type these same decoders' `CMD_SET_AVATAR`
    /// encoder wrote it in (`0x141bbfb50`).
    ///
    /// A player with no avatar gets an empty object, the answer every
    /// advertised path without an implementation gets. **Observed**, PES 2017,
    /// 2026-09-30: answered instead with `NOERR` and `avatar_data_size` zero,
    /// four clients in a row exited within a second of the reply, as the main
    /// menu loaded; with the empty object, earlier runs of both PES 2017 and
    /// PES 2021 carried on through the same menu. What a recorded session said for
    /// a player with no avatar is not known.
    fn avatar(&self, request: &HttpRequest) -> HttpResponse {
        let fields = form_fields(&request.body);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        let pid = get("pid").and_then(|v| v.parse::<i64>().ok());
        let stored = pid
            .zip(self.avatars.as_ref())
            .and_then(|(pid, source)| source(pid));
        tracing::info!(pid, found = stored.is_some(), "avatar requested");
        let stored = stored.unwrap_or_default();
        let field = |name: &str| {
            stored
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        let (Some(size), Some(data)) = (
            field("avatar_data_size").and_then(|v| v.parse::<i64>().ok()),
            field("avatar_data"),
        ) else {
            return empty_object(&request.path);
        };
        let mut reply = KvMessage::new();
        reply
            .set_text("msgid", get("msgid").unwrap_or("CMD_GET_AVATAR_HTTP"))
            .set_num(
                "rqid",
                get("rqid").and_then(|v| v.parse().ok()).unwrap_or(0),
            )
            .set_text("result", "NOERR")
            .set_num("avatar_data_size", size)
            .set_text("avatar_data", data)
            .set_text("avatar_md5", field("avatar_md5").unwrap_or(""));
        self.command_reply(request, &reply)
    }

    /// PES 2014's HTTP commands, by the path its URL list gave each kind.
    ///
    /// READ (`docs/pes2014-bringup.md`, "HTTP rankings and URL kinds"): the
    /// reply decoders are JSON document readers, as PES 2017's. `avatar`
    /// answers `CMD_GET_AVATAR_HTTP`, whose decoder reads the same three
    /// fields as PES 2017's; `flow` answers `CMD_GET_DLC_FILELIST` with no
    /// file to download (the decoder reads `dlcfile_list_count` and the list);
    /// everything else is built from the World's records by the callback, since
    /// that state lives in the key-value crate.
    fn pes2014(&self, request: &HttpRequest, kind: &str, path: &str) -> HttpResponse {
        let fields = form_fields(&request.body);
        match kind {
            "avatar" => self.avatar(request),
            "flow" => {
                let get = |name: &str| {
                    fields
                        .iter()
                        .find(|(k, _)| k == name)
                        .map(|(_, v)| v.as_str())
                };
                let mut reply = KvMessage::new();
                reply
                    .set_text("msgid", get("msgid").unwrap_or("CMD_GET_DLC_FILELIST"))
                    .set_num(
                        "rqid",
                        get("rqid").and_then(|v| v.parse().ok()).unwrap_or(0),
                    )
                    .set_text("result", "NOERR")
                    .set_num("dlcfile_list_count", 0)
                    .set_list("dlcfile_list", Vec::new());
                self.command_reply(request, &reply)
            }
            // The Sign Player scene downloads this as a zlib stream (READ,
            // `crate::ml_player_params` in the key-value crate), not a JSON
            // document.
            "ml/playerparam" => match self
                .binary_documents
                .as_ref()
                .and_then(|documents| documents(path))
            {
                Some(body) => {
                    tracing::info!(path = %path, bytes = body.len(), "PES 2014 binary document fetched");
                    HttpResponse::octet_stream(200, body)
                }
                None => empty_object(&request.path),
            },
            _ => match self
                .key_value_documents
                .as_ref()
                .and_then(|documents| documents(path, &fields))
            {
                Some(body) => {
                    tracing::info!(path = %path, "PES 2014 document fetched");
                    HttpResponse::json(200, body)
                }
                None => empty_object(&request.path),
            },
        }
    }

    /// One ranking board, in the caller's dialect. See [`crate::rankings`].
    fn ranking(&self, request: &HttpRequest, board: crate::rankings::Board) -> HttpResponse {
        let fields = form_fields(&request.body);
        let dialect = if self.caller_generation(request) == Some(PES2017_GENERATION)
            && !msgpack_older_generation(&request.path)
        {
            crate::rankings::Dialect::Pes2017
        } else {
            crate::rankings::Dialect::Pes2021
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        // The board lists the asking title's players and clans only.
        let path = normalise(&request.path);
        let title = [
            (PES2017_PREFIX, "pes2017"),
            (PES2015_PREFIX, "pes2015"),
            (PES2016_PREFIX, "pes2016"),
            (PES2018_PREFIX, "pes2018"),
            (PES2019_PREFIX, "pes2019"),
            (PES2020_PREFIX, "pes2020"),
        ]
        .iter()
        .find(|(prefix, _)| path.starts_with(prefix))
        .map_or("pes2021", |(_, title)| title);
        let scoped: Option<Arc<dyn crate::rankings::Standings>> =
            self.standings.as_ref().map(|s| {
                Arc::new(crate::rankings::ForTitle(s.clone(), title.to_string()))
                    as Arc<dyn crate::rankings::Standings>
            });
        let reply = crate::rankings::answer(board, &fields, scoped.as_ref(), dialect, now);
        tracing::info!(
            ?board,
            fields = %describe_fields(&request.body),
            rows = reply.list("rank_list").or_else(|| reply.list("clan_ranking")).map_or(0, <[_]>::len),
            "ranking board requested",
        );
        self.command_reply(request, &reply)
    }

    /// Answer a live-data flow with "there is nothing to download".
    ///
    /// The client posts `CMD_GET_DLC_FILELIST` here before it will treat the
    /// online service as available, and reads `status` and `maintenance` out of
    /// the answer. Given no answer it shows `VMEO_0006` and never opens a
    /// connection to anything, which is a client-side decision no amount of
    /// work on the gate can undo.
    ///
    /// Every field here is observed, from the recorded session's reply to exactly this
    /// request. What is **chosen** is saying there is no update: that server had
    /// files to send and said so, and this one has none, so the file lists are
    /// empty and their counts are zero. A count without a list is the shape that
    /// crashes this client elsewhere, so both are always written.
    fn live_data_flow(&self, request: &HttpRequest, flow: &str) -> HttpResponse {
        let fields = form_fields(&request.body);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };

        tracing::info!(
            path = %flow,
            fields = %describe_fields(&request.body),
            files = self.live_data.dlc().count() + self.live_data.variations().count(),
            "live data flow requested",
        );

        let mut reply = KvMessage::new();
        reply
            .set_text("msgid", get("msgid").unwrap_or("CMD_GET_DLC_FILELIST"))
            .set_num(
                "rqid",
                get("rqid").and_then(|v| v.parse().ok()).unwrap_or(0),
            )
            .set_text("result", "NOERR")
            .set_text("flow", flow)
            .set_text("urltype", flow)
            // Booleans, not zero and one. A client told an integer where it
            // expects `maintenance` reads the service as under maintenance and
            // answers every online mode with VMEO_0006, whose own text says
            // "the server may be undergoing maintenance" (observed).
            .set_bool("ok", true)
            .set_text("status", "online")
            .set_bool("maintenance", false)
            .set_text("server_env_mode", "ok");

        // Whether there is anything to fetch. A deployment with no files of its
        // own says so and the client goes straight on; one with files says so
        // and the client downloads them, showing "Downloading new data assets"
        // while it does. Both are observed states of a recorded session.
        // The files held are PES 2021's (`[liveupdate] pes2021_dir`). PES 2017's
        // generation, which asks under its own prefix, is told there is nothing:
        // offered them, a PES 2018 client went no further than a loading
        // spinner (OBSERVED, 2026-10-20), and serving them to PES 2017 was
        // noted earlier as crashing it.
        let older_generation = self.caller_generation(request) == Some(PES2017_GENERATION);
        let has_files = !older_generation && !self.live_data.is_empty();
        reply
            .set_bool("no_update", !has_files)
            .set_bool("update_required", has_files)
            .set_text(
                "live_update_status",
                if has_files {
                    "update_available"
                } else {
                    "no_update"
                },
            );

        // The same build the gate advertises. They are read together and a
        // client told two different versions has no reason to prefer either.
        for field in ["game_version", "display_version", "exe_version"] {
            reply.set_text(field, "1.07.02");
        }
        reply
            .set_text("data_pack_version", "DP07")
            .set_text("data_pack_number", "7.00");

        let dlc: Vec<KvMessage> = self
            .live_data
            .dlc()
            .filter(|_| has_files)
            .map(|f| self.manifest_entry(f))
            .collect();
        let variations: Vec<KvMessage> = self
            .live_data
            .variations()
            .filter(|_| has_files)
            .map(|f| self.manifest_entry(f))
            .collect();
        for (list, count, entries) in [
            ("dlcfile_list", "dlcfile_list_count", dlc),
            (
                "variation_file_list",
                "variation_file_list_count",
                variations,
            ),
            // Nothing observed ever put anything in this one.
            ("extra_file_list", "extra_file_list_count", Vec::new()),
        ] {
            reply.set_num(count, entries.len() as i64);
            reply.set_list(list, entries);
        }

        self.command_reply(request, &reply)
    }

    /// One file, as the manifest describes it.
    ///
    /// Every field is observed from the recorded session's manifest. `dlc_version` is
    /// the number the client compares with the one it recorded at its last
    /// install and installs only when greater (READ), so it is the file's own
    /// version (see `LiveDataSet::version_of`), not a constant. `required_program_version` is a constant there
    /// and nothing establishes what varies it.
    fn manifest_entry(&self, file: &crate::livedata::LiveDataFile) -> KvMessage {
        let mut entry = KvMessage::new();
        entry
            .set_text("name", &file.name)
            .set_num("size", file.size as i64)
            .set_text(
                "url",
                &format!("{}/livedata/files/wire/{}", self.base_url, file.name),
            )
            .set_text("hash", &file.hash)
            .set_text("dlc_version", &self.live_data.version_of(file))
            .set_num("required_program_version", 0);
        entry
    }

    /// Answer the Steam authentication endpoint.
    ///
    /// The request is form-encoded and speaks the same vocabulary as the gate:
    /// `msgid`, `rqid`, `urltype`, `package_type`, plus a `steamid` and a
    /// `ticket` (observed). The reply is not symmetric with it. A recorded session
    /// answers with bare MessagePack under `application/octet-stream` - a
    /// three-entry map of `msgid`, `rqid` and `result`, with `rqid` an integer
    /// rather than the string the request spelled it as (observed, byte for
    /// byte). A form-encoded reply is accepted by the HTTP layer and then
    /// rejected by the client with `C_GKCC_0008_200`, the `_200` naming the
    /// status that did arrive: the transport was fine and the body was not.
    ///
    /// **This does not authenticate.** The ticket is not checked against
    /// anything, because nothing here can check it: validating a Steam ticket
    /// needs a publisher key from Steamworks, which an independent server does not
    /// have. What this establishes is whether the client accepts the reply's
    /// shape. Anything relying on the answer being *true* has to wait for an
    /// identity story; see `pes-identity`.
    /// PES 2013's `GAMEID_AUTH`: the Konami ID the client just collected.
    ///
    /// **The reply is line-oriented, not form-encoded**, and every part of that
    /// is observed from the client's own parser in a memory dump of the retail
    /// executable. `0x12d3eb0` reads the response body with `sscanf(body,
    /// "%d")` and branches on the number alone:
    ///
    /// ```text
    /// 1      -> read three more lines, then accept
    /// -102   -> ERR_AUTHGID_AUTH, the credentials were refused
    /// other  -> retry, then give up
    /// ```
    ///
    /// On `1` it skips the rest of the status line and copies the next three
    /// lines, stripping `\r`, into three strings on the connection object at
    /// `+0x240`, `+0x224` and `+0x25c`. It accepts only if **all three are
    /// non-empty**; any empty one sends it down the same path as a transport
    /// failure. Those three offsets are what the accessors at `0x464440`,
    /// `0x464400` and `0x464480` return, and `0x10f1bd0` publishes their values
    /// to the rest of the game under the names `loginid`, `loginid_password`
    /// and `aes_password`, beside a literal `result=NOERR`. So the line order
    /// is loginid, then loginid_password, then aes_password.
    ///
    /// An earlier version of this answered `result=NOERR&loginid=...` as a form
    /// body, because those names were read off the *publishing* side and
    /// mistaken for the wire format. The client rejected it with "Server
    /// certificate verification error", which names the wrong thing: the TLS
    /// handshake completed and the body was delivered, and the verdict came
    /// from this parser refusing the body's shape.
    ///
    /// **Checks the password against the account table when [`Self::login`]
    /// is configured; otherwise every login succeeds**, which is what this
    /// endpoint did before an identity layer existed and still does for a
    /// deployment that has not wired one up.
    ///
    /// The Konami ID **is** the account's own username and `passwd` its own
    /// password: [`pes_identity::LoginGate::check_konami_id`] checks them the
    /// same way the web panel's login does, so the credentials typed in game
    /// are the credentials that work on the website too. `passwd` is
    /// **INFERRED** to arrive as plain bytes rather than a digest - this
    /// endpoint has always compared it directly, and nothing in the client's
    /// own parser above suggests otherwise, but no capture has confirmed it
    /// against a client that sends a non-ASCII password.
    ///
    /// The body lands in a 512-byte buffer on the client, so the three success
    /// lines have to stay short.
    fn gameid_auth(&self, request: &HttpRequest) -> HttpResponse {
        let fields = form_fields(&request.body);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        if let (Some(game_id), Some(digest)) = (get(GAME_ID_FIELD), get(GAME_ID_PASSWORD_FIELD)) {
            return self.gameid_auth_pes2010(request, game_id, digest);
        }
        let konami_id = get("konami_id").unwrap_or_default();
        let password = get("passwd").unwrap_or_default();

        tracing::info!(
            konami_id = konami_id,
            fields = %describe_fields(&request.body),
            checked = self.login.is_some(),
            "konami id authentication",
        );

        if konami_id.is_empty() {
            // -102 is the client's own token for refused credentials, and is
            // the only rejection it renders as a login failure rather than as a
            // connection problem.
            return HttpResponse::text(200, "-102\n");
        }

        let mut resolved = None;
        if let Some(gate) = &self.login {
            let limits = &self.konami_limits;
            // Not -102: that tells the player their password is wrong. A
            // status the client does not recognise is retried, then shown as
            // a connection problem, which is the truer of the two.
            if request.peer.is_some_and(|ip| !limits.per_ip.check(&ip)) {
                return HttpResponse::text(429, "too many attempts\n");
            }
            if limits.lockout.check(konami_id).is_err() {
                return HttpResponse::text(200, "-102\n");
            }
            let name_rule_refused = std::cell::Cell::new(false);
            let resolution = gate.check_konami_id_with(konami_id, password, |name| {
                match pes_identity::username::validate(name) {
                    Err(why) => {
                        // Only the length rule is waived: any other refusal (spaces,
                        // control characters) stays one.
                        name_rule_refused.set(
                            (1..3).contains(&name.chars().count())
                                && name
                                    .chars()
                                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                        );
                        tracing::info!(
                            konami_id = name,
                            why,
                            "not registering an unknown konami id"
                        );
                        false
                    }
                    Ok(()) if !limits.creation.allow(request.peer) => {
                        tracing::warn!(
                            konami_id = name,
                            "account creation rate limit reached; not registering"
                        );
                        false
                    }
                    Ok(()) => true,
                }
            });
            match resolution {
                pes_identity::Resolution::Ok(account) => {
                    limits.lockout.record_success(konami_id);
                    resolved = Some(account.id);
                }
                pes_identity::Resolution::Refused(_) => return HttpResponse::text(200, "-102\n"),
                // CHOSEN: in open mode a Login ID the panel's username rule
                // refuses (PES 2014 has two-character ones) still plays; no
                // panel account is created for it, and the Login ID is kept
                // for the login identity below. Registered mode refuses it.
                pes_identity::Resolution::Unknown
                    if name_rule_refused.get() && gate.mode() == pes_identity::AuthMode::Open => {}
                pes_identity::Resolution::Unknown => {
                    limits.lockout.record_failure(konami_id);
                    return HttpResponse::text(200, "-102\n");
                }
            }
        }

        // All three values must be non-empty or the client treats the reply as
        // a failure, so the password line carries a placeholder rather than
        // nothing when the request sent none. `aes_password` is the request's
        // own `passwd` as well: with "Save KONAMI ID Password" on, PES 2012's
        // next login in the same session sends a one-character `passwd`, the
        // length of the `-` this line used to carry, and was refused
        // (OBSERVED 2026-10-20, three accounts). With this line the same
        // relogin sends the 32-character value and is accepted (OBSERVED), so
        // the client sends `aes_password` back; its code was not read.
        let password = if password.is_empty() { "-" } else { password };
        if let Some(issued) = &self.konami_issued {
            issued(konami_id, password, resolved);
        }
        let body = format!("1\n{konami_id}\n{password}\n{password}\n");
        HttpResponse::text(200, body)
    }

    /// PES 2010's `gameid_auth`: the same url, a different request and reply.
    ///
    /// The request is `game_id=<GAME ID>&game_id_password=<md5>` (READ: the
    /// literals at `pes2010.exe` 0x1174750 and 0x117473c, built at 0x1060770;
    /// OBSERVED from a retail client, 2026-10-08: seven and 32 characters),
    /// the password the lower-case hex MD5 of what was typed, as PES 2009's
    /// `auth.php` takes it. [`pes_identity::LoginGate::check_konami_id_md5`]
    /// checks the pair the same way.
    ///
    /// The reply is read by 0x10602b0 (READ): `sscanf("%d")` on the body;
    /// `1` skips the rest of that line and copies the next two lines,
    /// stripping `\r`, into the strings at +0x224 and +0x240 of the auth
    /// object; **`102`, positive**, is a refusal (state 3, which 0x726cb0
    /// turns into the wrong-password dialog's code); any other number is a
    /// transport failure, "An error has occurred." (OBSERVED for `-102`).
    /// +0x240 is what 0x446400 hands the game as `loginid` (0x726cb0 passes
    /// it to the `loginid` setter 0x756110, the setter 0x72c1d7 calls for
    /// the `loginid` key), so the **second** line is the login id, the first
    /// the password line, the reverse of PES 2013's order. The password
    /// line is the digest the client posted, kept as PES 2013's
    /// `loginid_password` is, for the TCP login to prove.
    fn gameid_auth_pes2010(
        &self,
        request: &HttpRequest,
        game_id: &str,
        digest: &str,
    ) -> HttpResponse {
        tracing::info!(
            game_id,
            fields = %describe_fields(&request.body),
            checked = self.login.is_some(),
            "pes2010 konami id authentication",
        );
        const REFUSED: &str = "102\n";
        let mut resolved = None;
        if let Some(gate) = &self.login {
            let limits = &self.konami_limits;
            if request.peer.is_some_and(|ip| !limits.per_ip.check(&ip)) {
                return HttpResponse::text(429, "too many attempts\n");
            }
            if limits.lockout.check(game_id).is_err() {
                return HttpResponse::text(200, REFUSED);
            }
            match gate.check_konami_id_md5(game_id, digest) {
                pes_identity::Resolution::Ok(account) => {
                    limits.lockout.record_success(game_id);
                    resolved = Some(account.id);
                }
                pes_identity::Resolution::Refused(_) | pes_identity::Resolution::Unknown => {
                    limits.lockout.record_failure(game_id);
                    return HttpResponse::text(200, REFUSED);
                }
            }
        }
        if let Some(issued) = &self.konami_issued {
            issued(game_id, digest, resolved);
        }
        HttpResponse::text(200, format!("1\n{digest}\n{game_id}\n"))
    }

    /// A command reply, in the dialect the caller reads.
    ///
    /// **PES 2017's HTTP replies are JSON and PES 2021's are MessagePack**, and
    /// the difference is the whole reason the two are separate titles. It
    /// applies to every command answered over HTTP, not to the one endpoint it
    /// was first found on: the codec that parses them is the same one whatever
    /// the command, and it parses format zero. See [`pes_proto::kv_json`].
    fn command_reply(&self, request: &HttpRequest, reply: &KvMessage) -> HttpResponse {
        if self.caller_generation(request) == Some(PES2017_GENERATION)
            && !msgpack_older_generation(&request.path)
        {
            return HttpResponse::json(200, pes_proto::kv_json::encode(reply));
        }
        HttpResponse::octet_stream(200, kv2021::encode_messagepack_inline(reply))
    }

    /// Which generation is asking.
    ///
    /// **From the path first**, because that is the only thing these requests
    /// reliably carry. The game sends its `CMD_AUTH_STEAM` POST as
    /// `POST //auth/steam HTTP/1.0` with no `User-Agent`, no `Host` and no
    /// version - observed on the wire - so the url list the gate handed out
    /// is where the generation has to be recorded, and it is recorded in the
    /// url. The user agent is still read when there is one, because the Steam
    /// overlay and the game's own terms fetch both send one.
    fn caller_generation(&self, request: &HttpRequest) -> Option<u32> {
        if self.generation.is_some() {
            return self.generation;
        }
        let path = normalise(&request.path);
        if path.starts_with(PES2017_PREFIX)
            || path.starts_with(PES2015_PREFIX)
            || path.starts_with(PES2016_PREFIX)
            || path.starts_with(PES2018_PREFIX)
            || path.starts_with(PES2014_PREFIX)
            || msgpack_older_generation(&path)
        {
            return Some(PES2017_GENERATION);
        }
        crate::caller::engine_generation(&request.user_agent)
    }

    fn authenticate(&self, request: &HttpRequest, path: &str) -> HttpResponse {
        let fields = form_fields(&request.body);
        let get = |name: &str| {
            fields
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        let steamid = get("steamid").unwrap_or("none");

        tracing::info!(
            method = %request.method,
            path = %path,
            steamid,
            body_len = request.body.len(),
            fields = %describe_fields(&request.body),
            checked = self.login.is_some(),
            "authentication request; the ticket itself is not validated - see pes_identity::TicketValidator",
        );

        let msgid = get("msgid").unwrap_or("CMD_AUTH_STEAM").to_string();
        let rqid: i64 = get("rqid").and_then(|v| v.parse().ok()).unwrap_or(1);

        // Resolved on the SteamID the request names, unvalidated: nothing here
        // can tell a genuine ticket from a copied one without a Steam Web API
        // call this workspace has no HTTP client to make (see
        // `pes_server::config::AuthConfig::steam_api_key`). A gate still
        // decides whether that SteamID may play at all - unknown in
        // `AuthMode::Registered`, or banned in either mode.
        let gate = self.steam_login.as_ref().or(self.login.as_ref());
        // An id from the range the panel issues non-Steam identities in is
        // accepted only with a ticket made from that identity's secret, in open
        // mode as well as linked: the id says nothing by itself.
        let nonsteam = steamid
            .parse::<u64>()
            .ok()
            .filter(|id| pes_identity::nonsteam::is_nonsteam_id(*id));
        let refused = |this: &Self| {
            let mut reply = KvMessage::new();
            reply
                .set_text("msgid", &msgid)
                .set_num("rqid", rqid)
                .set_text(
                    "result",
                    // OBSERVED 2026-10-13 on a retail client: any refusal here
                    // shows "An unexpected problem has occurred while
                    // communicating with the PES 2021 server." with the
                    // command's code (`C_GKCC_0096_200` for `ERR_REFUSED`,
                    // `C_GKCC_0039_200` for `ERR_INVALID_TICKET`), not the
                    // "Account verification failed" a read predicted. No
                    // result name gives a clearer dialog at this step, so the
                    // one the client's table lists for this command is sent.
                    "ERR_INVALID_TICKET",
                );
            this.command_reply(request, &reply)
        };
        if let Some(id) = nonsteam {
            let Some(gate) = gate else {
                return refused(self);
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let secret = gate.nonsteam_secret(steamid);
            if let Err(why) = self.nonsteam.verify(
                get("ticket").unwrap_or(""),
                id,
                secret.as_deref(),
                now,
                request.peer,
            ) {
                tracing::warn!(steamid, ?why, "non-Steam ticket refused");
                return refused(self);
            }
            match gate.lookup(&pes_identity::Credential::NonSteam(steamid.to_string())) {
                pes_identity::Resolution::Ok(_) => {}
                _ => return refused(self),
            }
        } else if let Some(gate) = gate {
            // A ticket in the signed format belongs to a non-Steam copy
            // reporting its account's linked Steam id. It must verify against
            // that account's game files secret; the Steam id then resolves
            // exactly as it does with a real Steam ticket, so both reach the
            // same profile. A `NSID2` ticket must verify against a key bound
            // to the id. Anything else is a Steam ticket, handled as before.
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let claimed = steamid.parse::<u64>().unwrap_or(0);
            let mut signed = false;
            let signed_text = get("ticket").and_then(pes_identity::signed::decode_field);
            if let Some(text) = signed_text {
                let checker = self.nonsteam.signed();
                if pes_identity::signed::is_first_use(&text) {
                    // First-use binding: the key rides in the ticket. The
                    // account table decides whether the id may take it.
                    let bound = checker
                        .verify_first_use(&text, claimed, now)
                        .ok()
                        .and_then(|key| gate.bind_first_key(steamid, &key, now));
                    match bound {
                        Some(key) => {
                            gate.note_key_used(key, now);
                            signed = true;
                        }
                        None => {
                            tracing::warn!(steamid, "first-use signed login ticket refused");
                            return refused(self);
                        }
                    }
                } else {
                    let keys = gate.bound_keys(steamid);
                    match checker.verify(&text, claimed, &keys, now) {
                        Ok(key) => {
                            gate.note_key_used(key, now);
                            signed = true;
                        }
                        Err(why) => {
                            tracing::warn!(steamid, ?why, "signed login ticket refused");
                            return refused(self);
                        }
                    }
                }
            } else if let Some(field) =
                get("ticket").filter(|t| pes_identity::nonsteam::decode_field(t).is_some())
            {
                let secret = gate.linked_steam_secret(steamid);
                if let Err(why) =
                    self.nonsteam
                        .verify(field, claimed, secret.as_deref(), now, request.peer)
                {
                    tracing::warn!(steamid, ?why, "signed game files ticket refused");
                    return refused(self);
                }
                signed = true;
            }
            // `bound` mode refuses a plain claim; so does every mode once the
            // id has an active key, until its owner removes the key.
            if !signed && (gate.is_bound() || !gate.bound_keys(steamid).is_empty()) {
                tracing::warn!(
                    steamid,
                    "plain Steam id claim refused: a signed login is required"
                );
                return refused(self);
            }
            let credential = pes_identity::Credential::Serial(steamid.to_string());
            match gate.check(&credential, steamid) {
                pes_identity::Resolution::Ok(_) => {}
                pes_identity::Resolution::Refused(_) | pes_identity::Resolution::Unknown => {
                    return refused(self);
                }
            }
        }

        // The gate answers CMD_GET_PLAYER_DATA with this id and has no other
        // way to learn it. Only recorded once the login above has passed, so a
        // refused SteamID does not get treated as the account signed in.
        if let (Some(id), Some(seen)) = (get("steamid"), self.seen_platform_id.as_ref()) {
            seen(id);
        }

        // PES 2017 and PES 2021 want different bodies here, and PES 2017's is
        // read out of its own code rather than guessed at.
        //
        // `NclHttpThread` parses the HTTP response itself: it searches the raw
        // bytes for the header break (the needle at `0x21ce6e4`, used at
        // `0x3b880d8`) and takes everything after it as the message, so the
        // codec receives this body verbatim with nothing stripped or added.
        // `NclHttpCodec` then passes a format selector to `0x3b84c1a`; this
        // path passes zero, and the zero case NUL-terminates the body, calls
        // `strlen` and hands it to the parser at `0x2b8414c` - the one
        // carrying "A valid JSON document must be either an array or an object
        // value." So the body is JSON text.
        //
        // The fields are certain too: `CMD_AUTH_STEAM`'s reply vocabulary at
        // `0x223c5a0` is `msgid`, `rqid`, `result`, and the command requires
        // `result` to read back as `NOERR` (`0x35b223e`).
        let mut reply = KvMessage::new();
        reply
            .set_text("msgid", &msgid)
            .set_num("rqid", rqid)
            .set_text("result", "NOERR");
        self.command_reply(request, &reply)
    }
}

/// Split a form body into its pairs, values included.
///
/// Kept separate from [`describe_fields`], which deliberately drops values, so
/// that the one place needing them is obvious.
pub(crate) fn form_fields(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Name the fields of a form body without recording their values.
///
/// The authentication request carries a Steam ticket, which belongs to the
/// player and not to the protocol. The field *names* and their sizes are the
/// protocol, and they are what says how a reply should be shaped, so those are
/// kept and the values are not.
pub(crate) fn describe_fields(body: &str) -> String {
    if body.is_empty() {
        return "none".into();
    }
    let looks_like_form = body.contains('=') && !body.trim_start().starts_with('{');
    if !looks_like_form {
        let kind = if body.trim_start().starts_with('{') {
            "json"
        } else {
            "opaque"
        };
        return format!("{kind}, {} bytes", body.len());
    }
    body.split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, value)) => format!("{name}[{}]", value.len()),
            None => format!("{pair}[no value]"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Collapse repeated slashes, and guarantee a leading one.
///
/// A real client posts to `//auth/steam` rather than `/auth/steam` (observed).
/// Whether it builds that from the advertised url or appends a separator does
/// not matter: the two name the same resource, and a server that answers only
/// one of them returns a 404 the client reports as `C_GKCC_0002_404`.
fn normalise(path: &str) -> String {
    let mut out = String::with_capacity(path.len() + 1);
    out.push('/');
    let mut last_was_slash = true;
    for c in path.chars() {
        if c == '/' {
            if !last_was_slash {
                out.push(c);
            }
            last_was_slash = true;
        } else {
            out.push(c);
            last_was_slash = false;
        }
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pes2019_asks_for_a_stun_address_at_its_own_path() {
        let service = AssetService {
            base_url: "http://10.0.0.1:5000".into(),
            ..AssetService::default()
        };
        let mut request = get("/pes19_x64/stun/get_stun_addr.php");
        request.query = "platform=steam&region=REGION_EU".into();
        let response = service.route(&request).expect("answered");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"10.0.0.1");
    }

    #[test]
    fn pes2020_asks_for_a_stun_address_at_its_own_path() {
        let service = AssetService {
            base_url: "http://10.0.0.1:5000".into(),
            ..AssetService::default()
        };
        let mut request = get("/pes20_x64/stun/get_stun_addr.php");
        request.query = "platform=steam&region=REGION_US".into();
        let response = service.route(&request).expect("answered");
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"10.0.0.1");
    }

    #[test]
    fn pes2020_gets_messagepack_on_pes2021s_paths() {
        // READ: the HTTP body selector (0x143705664) is 1 in the image, as in
        // PES 2021, so no prefix of its own is needed.
        let service = AssetService::default();
        let mut request = get("/auth/steam");
        request.method = "POST".into();
        request.body = "msgid=CMD_AUTH_STEAM&rqid=1".into();
        let reply = service.route(&request).expect("routes");
        assert!(reply.content_type.starts_with("application/octet-stream"));
        assert_eq!(reply.body[0], 0x83, "{:02x?}", reply.body);
    }

    fn get(path: &str) -> HttpRequest {
        HttpRequest {
            method: "GET".into(),
            path: path.into(),
            query: String::new(),
            host: "127.0.0.1:5000".into(),
            user_agent: "Valve Steam GameOverlay".into(),
            cookie: String::new(),
            body: String::new(),
            peer: None,
            forwarded_for: None,
            forwarded_chain: Vec::new(),
        }
    }

    /// PES 2014's HTTP kinds are routed under their own prefix and answered as
    /// JSON documents: the callback's body goes out as it is (no terminator),
    /// the flow has no file to offer, and an avatar nobody uploaded is `{}`.
    #[test]
    fn pes2014_documents_are_json_under_their_own_prefix() {
        let service = AssetService {
            key_value_documents: Some(Arc::new(|path: &str, _: &[(String, String)]| {
                (path == "/pes2014/rank").then(|| "{\"result\":\"NOERR\"}".to_string())
            })),
            ..Default::default()
        };
        let post = |path: &str, body: &str| {
            let mut request = get(path);
            request.method = "POST".into();
            request.body = body.into();
            service.route(&request).expect("routed")
        };
        let rank = post("/pes2014/rank", "rqid=3&urltype=RANK");
        assert_eq!(rank.status, 200);
        assert_eq!(rank.content_type, "application/json; charset=utf-8");
        assert_eq!(rank.body, b"{\"result\":\"NOERR\"}");
        let flow = post("/pes2014/flow", "rqid=4&urltype=FLOW&file_type=ALL");
        let flow: serde_json::Value = serde_json::from_slice(&flow.body).expect("JSON");
        assert_eq!(flow["rqid"], 4);
        assert_eq!(flow["result"], "NOERR");
        assert_eq!(flow["dlcfile_list_count"], 0);
        assert_eq!(flow["dlcfile_list"], serde_json::json!([]));
        assert_eq!(post("/pes2014/avatar", "pid=7").body, b"{}");
        // A kind nothing builds is an empty object, not a 404 the client
        // would read as a failure of the command.
        assert_eq!(post("/pes2014/unknown", "").body, b"{}");
    }

    #[test]
    fn a_key_value_document_gets_the_posted_form_and_goes_out_terminated() {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let service = AssetService {
            key_value_documents: Some({
                let seen = seen.clone();
                Arc::new(move |path: &str, form: &[(String, String)]| {
                    seen.lock().unwrap().push((path.to_string(), form.to_vec()));
                    (path == "/pes2013/ml/ranking").then(|| "result=\"NOERR\"".to_string())
                })
            }),
            ..Default::default()
        };
        let mut request = get("/pes2013/ml/ranking");
        request.method = "POST".into();
        request.body = "start_index=1&msg=CMD_GET_ML_RANKING".into();
        let reply = service.route(&request).expect("routed");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, b"result=\"NOERR\"\0");
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen[0].1,
            vec![
                ("start_index".into(), "1".into()),
                ("msg".into(), "CMD_GET_ML_RANKING".into())
            ]
        );
        drop(seen);
        assert!(service
            .route(&get("/pes2013/ml/unknown"))
            .is_none_or(|r| r.status == 404));
    }

    #[test]
    fn pes2013s_konami_id_check_is_answered_rather_than_404d() {
        // The url list advertises this path, so a 404 here is a server telling
        // a client where to go and then refusing it. The field names come out
        // of pes2013.exe; see `gameid_auth`.
        let service = AssetService::default();
        let mut request = get("/pes2013/gameid_auth");
        request.method = "POST".into();
        request.body = "konami_id=somebody&passwd=abc&type=0".into();

        let reply = service.route(&request).expect("routed");
        assert_eq!(reply.status, 200);
        let body = String::from_utf8(reply.body).expect("utf-8");
        // The names are the client's own, read out of the routine that parses
        // this reply. It compares `result` against `NOERR` and then reads
        // `loginid`; the `gameid`/`password_type` spelling this once used came
        // from the client's outgoing request and was never what it reads back.
        // Line-oriented, because that is what the client's parser reads: a
        // status number, then loginid, loginid_password and aes_password, and
        // it refuses the reply if any of the three lines is empty.
        let lines: Vec<&str> = body.lines().collect();
        assert_eq!(lines[0], "1", "{body}");
        assert_eq!(lines[1], "somebody", "{body}");
        assert_eq!(lines.len(), 4, "{body}");
        assert!(lines[2..].iter().all(|l| !l.is_empty()), "{body}");
        // What a saved-password login sends back as `passwd`.
        assert_eq!(lines[3], "abc", "{body}");
    }

    #[test]
    fn a_refused_konami_id_gets_the_clients_own_rejection_number() {
        let service = AssetService::default();
        let mut request = get("/pes2013/gameid_auth");
        request.method = "POST".into();
        request.body = "konami_id=&passwd=abc&type=0".into();

        let reply = service.route(&request).expect("routed");
        let body = String::from_utf8(reply.body).expect("utf-8");
        assert_eq!(body.lines().next(), Some("-102"), "{body}");
    }

    /// PES 2010 posts `game_id`/`game_id_password` and reads the password line
    /// first and the login id second, with a positive 102 for a refusal
    /// (READ, `pes2010.exe` 0x10602b0; see `gameid_auth_pes2010`).
    #[test]
    fn pes2010s_gameid_auth_answers_password_then_login_id() {
        let service = AssetService::default();
        let digest = "0123456789abcdef0123456789abcdef";
        let reply = service
            .route(&gameid_auth_request(
                &format!("game_id=alice10&game_id_password={digest}"),
                [192, 0, 2, 9],
            ))
            .unwrap();
        assert_eq!(
            String::from_utf8(reply.body).unwrap(),
            format!("1\n{digest}\nalice10\n")
        );

        let service = AssetService {
            login: Some(login_gate(pes_identity::AuthMode::Registered)),
            ..Default::default()
        };
        let reply = service
            .route(&gameid_auth_request(
                &format!("game_id=nobody&game_id_password={digest}"),
                [192, 0, 2, 9],
            ))
            .unwrap();
        assert_eq!(first_line(reply), (200, "102".to_string()));
    }

    fn login_gate(mode: pes_identity::AuthMode) -> pes_identity::LoginGate {
        struct Memory(pes_identity::provider::MemoryIdentity, u32);
        impl pes_identity::LoginBackend for Memory {
            fn login(
                &mut self,
                credential: &pes_identity::Credential,
                mode: pes_identity::AuthMode,
                default_name: &str,
            ) -> Result<pes_identity::Resolution, pes_identity::IdentityError> {
                use pes_identity::provider::IdentityProvider;
                match self.0.resolve(credential)? {
                    pes_identity::Resolution::Unknown if mode == pes_identity::AuthMode::Open => {
                        let account = pes_identity::provider::Account {
                            id: pes_world::ids::UserId(self.1),
                            display_name: pes_world::model::Name::new(default_name),
                            external_id: None,
                            status: pes_identity::AccountStatus::Active,
                            relay: pes_world::model::RelayPolicy::Direct,
                        };
                        self.1 += 1;
                        self.0.insert(credential.clone(), account.clone());
                        Ok(pes_identity::Resolution::Ok(account))
                    }
                    other => Ok(other),
                }
            }
        }
        pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(Memory(Default::default(), 1))),
            mode,
        )
    }

    fn gameid_auth_request(body: &str, peer: [u8; 4]) -> HttpRequest {
        let mut request = get("/pes2013/gameid_auth");
        request.method = "POST".into();
        request.body = body.into();
        request.peer = Some(std::net::IpAddr::from(peer));
        request
    }

    fn first_line(reply: HttpResponse) -> (u16, String) {
        let status = reply.status;
        (
            status,
            String::from_utf8(reply.body)
                .unwrap()
                .lines()
                .next()
                .unwrap_or("")
                .to_string(),
        )
    }

    /// One address past its burst is refused with a status the client retries,
    /// and another address is unaffected.
    #[test]
    fn gameid_auth_is_rate_limited_per_address() {
        let service = AssetService {
            login: Some(login_gate(pes_identity::AuthMode::Open)),
            ..Default::default()
        };
        for _ in 0..KonamiIdLimits::BURST {
            let reply = service
                .route(&gameid_auth_request(
                    "konami_id=someone&passwd=a",
                    [192, 0, 2, 1],
                ))
                .unwrap();
            assert_eq!(first_line(reply).0, 200);
        }
        let limited = service
            .route(&gameid_auth_request(
                "konami_id=someone&passwd=a",
                [192, 0, 2, 1],
            ))
            .unwrap();
        assert_eq!(limited.status, 429);
        let other = service
            .route(&gameid_auth_request(
                "konami_id=someone&passwd=a",
                [192, 0, 2, 2],
            ))
            .unwrap();
        assert_eq!(first_line(other), (200, "1".into()));
    }

    /// Repeated failures against one name lock it, even for the right
    /// password, and from any address.
    #[test]
    fn gameid_auth_locks_a_name_after_repeated_failures() {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        identity.register("alice", "correct horse").unwrap();
        let gate = pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(identity)),
            pes_identity::AuthMode::Registered,
        );
        let service = AssetService {
            login: Some(gate),
            ..Default::default()
        };
        for i in 0..=crate::limit::LoginLockout::FREE_FAILURES {
            let reply = service
                .route(&gameid_auth_request(
                    "konami_id=alice&passwd=wrong",
                    [192, 0, 2, i as u8],
                ))
                .unwrap();
            assert_eq!(first_line(reply), (200, "-102".into()));
        }
        let right = service
            .route(&gameid_auth_request(
                "konami_id=alice&passwd=correct horse",
                [198, 51, 100, 1],
            ))
            .unwrap();
        assert_eq!(
            first_line(right),
            (200, "-102".into()),
            "locked, so refused"
        );
    }

    /// Open mode's auto-registration applies the username rules and the
    /// account creation limit; an existing name is unaffected by either.
    #[test]
    fn gameid_auth_registers_only_valid_names_within_the_creation_limit() {
        let identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        let gate = pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(identity)),
            pes_identity::AuthMode::Open,
        );
        let service = AssetService {
            login: Some(gate),
            ..Default::default()
        };
        let bad = service
            .route(&gameid_auth_request(
                "konami_id=a%20b&passwd=pw",
                [192, 0, 2, 1],
            ))
            .unwrap();
        assert_eq!(
            first_line(bad),
            (200, "-102".into()),
            "a name with a space is not registered"
        );
        let short = service
            .route(&gameid_auth_request(
                "konami_id=ab&passwd=pw",
                [192, 0, 2, 1],
            ))
            .unwrap();
        // Too short for a panel username, so no account is created, but the
        // Login ID plays in open mode (PES 2014 has two-character ones).
        assert_eq!(first_line(short), (200, "1".into()));

        let per_ip = crate::limit::AccountCreation::PER_IP_PER_HOUR;
        for i in 0..per_ip {
            let body = format!("konami_id=player{i}&passwd=pw");
            let reply = service
                .route(&gameid_auth_request(&body, [192, 0, 2, 1]))
                .unwrap();
            assert_eq!(first_line(reply), (200, "1".into()), "player{i}");
        }
        let over = service
            .route(&gameid_auth_request(
                "konami_id=onemore&passwd=pw",
                [192, 0, 2, 1],
            ))
            .unwrap();
        assert_eq!(
            first_line(over),
            (200, "-102".into()),
            "the address has created its share this hour"
        );
        let existing = service
            .route(&gameid_auth_request(
                "konami_id=player0&passwd=pw",
                [192, 0, 2, 1],
            ))
            .unwrap();
        assert_eq!(
            first_line(existing),
            (200, "1".into()),
            "logging in creates nothing"
        );
    }

    /// With a gate wired in `AuthMode::Registered`, a Konami ID nobody linked
    /// is refused the same way an empty one already was.
    #[test]
    fn registered_mode_refuses_an_unlinked_konami_id() {
        let service = AssetService {
            login: Some(login_gate(pes_identity::AuthMode::Registered)),
            ..Default::default()
        };
        let mut request = get("/pes2013/gameid_auth");
        request.method = "POST".into();
        request.body = "konami_id=nobody&passwd=abc&type=0".into();

        let reply = service.route(&request).expect("routed");
        let body = String::from_utf8(reply.body).expect("utf-8");
        assert_eq!(body.lines().next(), Some("-102"), "{body}");
    }

    /// Against the real account table in registered mode: a Konami ID no
    /// panel account holds is refused on PES 2010-2012's digest form, PES
    /// 2013's form and with a two-character Login ID, and the table gains no
    /// row. The panel account of that name still logs in.
    #[test]
    fn registered_mode_creates_no_account_for_any_konami_id_form() {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        identity.register("alice", "correct horse").unwrap();
        let db = std::sync::Arc::new(std::sync::Mutex::new(identity));
        let service = AssetService {
            login: Some(pes_identity::LoginGate::new(
                db.clone(),
                pes_identity::AuthMode::Registered,
            )),
            ..Default::default()
        };
        let digest = "0123456789abcdef0123456789abcdef";
        for (body, refused) in [
            (format!("game_id=ghost&game_id_password={digest}"), "102"),
            ("konami_id=ghost&passwd=abc&type=0".to_string(), "-102"),
            ("konami_id=gh&passwd=abc&type=0".to_string(), "-102"),
        ] {
            let mut request = gameid_auth_request(&body, [192, 0, 2, 7]);
            request.method = "POST".into();
            let reply = service.route(&request).expect("routed");
            assert_eq!(first_line(reply), (200, refused.to_string()), "{body}");
        }
        assert_eq!(db.lock().unwrap().account_count().unwrap(), 1);
        let reply = service
            .route(&gameid_auth_request(
                "konami_id=alice&passwd=correct horse&type=0",
                [192, 0, 2, 8],
            ))
            .unwrap();
        assert_eq!(first_line(reply), (200, "1".into()));
    }

    /// With a gate wired in the default `AuthMode::Open`, an unrecognised
    /// Konami ID still succeeds, because open mode provisions it.
    #[test]
    fn open_mode_still_succeeds_with_a_gate_wired_in() {
        let service = AssetService {
            login: Some(login_gate(pes_identity::AuthMode::Open)),
            ..Default::default()
        };
        let mut request = get("/pes2013/gameid_auth");
        request.method = "POST".into();
        request.body = "konami_id=somebody&passwd=abc&type=0".into();

        let reply = service.route(&request).expect("routed");
        let body = String::from_utf8(reply.body).expect("utf-8");
        assert_eq!(body.lines().next(), Some("1"), "{body}");
    }

    /// The Konami ID is the account's own username: with a real
    /// `SqliteIdentity` gate wired in, an unknown one in `Open` mode
    /// auto-registers a web account under that username and password, and the
    /// same credentials then work through `verify_login`.
    #[test]
    fn open_mode_konami_id_login_provisions_a_web_account() {
        let identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        let gate = pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(identity)),
            pes_identity::AuthMode::Open,
        );
        let service = AssetService {
            login: Some(gate.clone()),
            ..Default::default()
        };
        let mut request = get("/pes2013/gameid_auth");
        request.method = "POST".into();
        request.body = "konami_id=newplayer&passwd=hunter2&type=0".into();

        let reply = service.route(&request).expect("routed");
        let body = String::from_utf8(reply.body).expect("utf-8");
        assert_eq!(body.lines().next(), Some("1"), "{body}");

        assert_eq!(
            gate.check_konami_id("newplayer", "hunter2"),
            gate.check_konami_id("newplayer", "hunter2"),
            "the same credentials resolve the same account on a second login",
        );
    }

    /// A two-character Login ID fails the panel's username rule. In open mode
    /// it still plays and its post is recorded for the login identity; in
    /// registered mode it is refused and nothing is recorded.
    #[test]
    fn a_login_id_the_panel_refuses_is_still_recorded_in_open_mode_only() {
        for (mode, recorded) in [
            (pes_identity::AuthMode::Open, true),
            (pes_identity::AuthMode::Registered, false),
        ] {
            let identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
            let gate = pes_identity::LoginGate::new(
                std::sync::Arc::new(std::sync::Mutex::new(identity)),
                mode,
            );
            let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let sink = seen.clone();
            let service = AssetService {
                login: Some(gate),
                konami_issued: Some(std::sync::Arc::new(move |id: &str, _: &str, _| {
                    sink.lock().unwrap().push(id.to_string())
                })),
                ..Default::default()
            };
            let mut request = get("/pes2013/gameid_auth");
            request.method = "POST".into();
            request.body = "konami_id=pe&passwd=0123456789abcdef0123456789abcdef&type=0".into();
            let reply = service.route(&request).expect("routed");
            let body = String::from_utf8(reply.body).expect("utf-8");
            assert_eq!(
                body.lines().next() == Some("1"),
                recorded,
                "{mode:?}: {body}"
            );
            assert_eq!(
                *seen.lock().unwrap(),
                if recorded {
                    vec!["pe".to_string()]
                } else {
                    vec![]
                }
            );
        }
    }

    /// The account the check resolved reaches the callback with the Konami ID
    /// exactly as typed, whatever its capitalization, and a refused check
    /// reaches it with none.
    #[test]
    fn the_resolved_account_reaches_the_callback_with_the_spelling_typed() {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        let kon = identity.register("kon", "konpass123").unwrap();
        let gate = pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(identity)),
            pes_identity::AuthMode::Registered,
        );
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = seen.clone();
        let service = AssetService {
            login: Some(gate),
            konami_issued: Some(std::sync::Arc::new(move |id: &str, _: &str, account| {
                sink.lock().unwrap().push((id.to_string(), account))
            })),
            ..Default::default()
        };
        for (typed, password) in [("KoN", "konpass123"), ("kon", "wrongpass1")] {
            let mut request = get("/pes2013/gameid_auth");
            request.method = "POST".into();
            request.body = format!("konami_id={typed}&passwd={password}&type=0");
            service.route(&request).expect("routed");
        }
        assert_eq!(*seen.lock().unwrap(), vec![("KoN".to_string(), Some(kon))]);
    }

    /// In `Registered` mode, a Konami ID matching an already-registered
    /// username and password logs in; the wrong password for that same
    /// username is refused rather than silently accepted.
    #[test]
    fn registered_mode_konami_id_login_checks_the_accounts_own_password() {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        identity.register("alice", "correct horse").unwrap();
        let gate = pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(identity)),
            pes_identity::AuthMode::Registered,
        );
        let service = AssetService {
            login: Some(gate),
            ..Default::default()
        };

        let mut ok = get("/pes2013/gameid_auth");
        ok.method = "POST".into();
        ok.body = "konami_id=alice&passwd=correct horse&type=0".into();
        let reply = service.route(&ok).expect("routed");
        assert_eq!(
            String::from_utf8(reply.body).unwrap().lines().next(),
            Some("1")
        );

        let mut wrong = get("/pes2013/gameid_auth");
        wrong.method = "POST".into();
        wrong.body = "konami_id=alice&passwd=wrong&type=0".into();
        let reply = service.route(&wrong).expect("routed");
        assert_eq!(
            String::from_utf8(reply.body).unwrap().lines().next(),
            Some("-102")
        );
    }

    /// `/auth/steam` refuses a SteamID a registered-mode gate does not know,
    /// with `result` carrying something other than `NOERR`.
    #[test]
    fn registered_mode_refuses_an_unlinked_steam_id() {
        let service = AssetService {
            login: Some(login_gate(pes_identity::AuthMode::Registered)),
            ..Default::default()
        };
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_AUTH_STEAM&rqid=7&steamid=76561198000000000".into(),
            ..get("//auth/steam")
        };
        let reply = service.route(&request).expect("routed");
        assert!(
            !windows_contain(&reply.body, b"NOERR"),
            "{}",
            String::from_utf8_lossy(&reply.body)
        );
    }

    /// A steam gate in registered mode refuses an unlinked id even when the
    /// service-wide gate is open, and creates nothing for it.
    #[test]
    fn a_registered_steam_gate_overrides_an_open_login_gate() {
        let service = AssetService {
            login: Some(login_gate(pes_identity::AuthMode::Open)),
            steam_login: Some(login_gate(pes_identity::AuthMode::Registered)),
            ..Default::default()
        };
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_AUTH_STEAM&rqid=7&steamid=76561198000000000".into(),
            ..get("//auth/steam")
        };
        let reply = service.route(&request).expect("routed");
        assert!(!windows_contain(&reply.body, b"NOERR"));
        assert!(windows_contain(&reply.body, b"ERR_INVALID_TICKET"));
    }

    /// A gate over a real account table with one account holding a non-Steam
    /// identity, in `mode`. Returns the service, the id and the secret.
    fn nonsteam_service(mode: pes_identity::AuthMode) -> (AssetService, String, String) {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        let account = identity.create_account("alice", None).unwrap();
        let (id, secret) = identity.issue_nonsteam_identity(account, false).unwrap();
        let gate = pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(identity)),
            mode,
        );
        let service = AssetService {
            login: Some(gate.clone()),
            steam_login: Some(gate),
            ..Default::default()
        };
        (service, id, secret)
    }

    fn nonsteam_auth(
        service: &AssetService,
        id: &str,
        ticket: &str,
        peer: [u8; 4],
    ) -> HttpResponse {
        let request = HttpRequest {
            method: "POST".into(),
            body: format!("msgid=CMD_AUTH_STEAM&rqid=7&ticket={ticket}&steamid={id}"),
            peer: Some(std::net::IpAddr::from(peer)),
            ..get("//auth/steam")
        };
        service.route(&request).expect("routed")
    }

    fn unix_now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    /// A non-Steam id with a ticket made from its secret logs in, in open mode
    /// and in linked mode alike.
    #[test]
    fn a_non_steam_id_with_a_valid_ticket_is_accepted_in_both_modes() {
        for mode in [
            pes_identity::AuthMode::Open,
            pes_identity::AuthMode::Registered,
        ] {
            let (service, id, secret) = nonsteam_service(mode);
            let ticket = pes_identity::nonsteam::build_ticket(
                id.parse().unwrap(),
                &secret,
                unix_now(),
                "0123456789abcdef",
            );
            let reply = nonsteam_auth(&service, &id, &ticket, [192, 0, 2, 1]);
            assert!(
                windows_contain(&reply.body, b"NOERR"),
                "{mode:?}: {}",
                String::from_utf8_lossy(&reply.body)
            );
        }
    }

    /// The client's refusal is the one every other bad login gets, and a
    /// wrong secret, a missing ticket, a stale one and one for another id all
    /// reach it.
    #[test]
    fn a_non_steam_id_without_a_valid_ticket_is_refused_in_both_modes() {
        for mode in [
            pes_identity::AuthMode::Open,
            pes_identity::AuthMode::Registered,
        ] {
            let (service, id, secret) = nonsteam_service(mode);
            let numeric: u64 = id.parse().unwrap();
            let now = unix_now();
            let nonce = "0123456789abcdef";
            let wrong = pes_identity::nonsteam::build_ticket(numeric, "not the secret", now, nonce);
            let stale =
                pes_identity::nonsteam::build_ticket(numeric, &secret, now - 100_000, nonce);
            let other = pes_identity::nonsteam::build_ticket(numeric + 1, &secret, now, nonce);
            for ticket in [wrong.as_str(), stale.as_str(), other.as_str(), "", "aabbcc"] {
                let reply = nonsteam_auth(&service, &id, ticket, [192, 0, 2, 1]);
                assert!(!windows_contain(&reply.body, b"NOERR"), "{mode:?} {ticket}");
                assert!(windows_contain(&reply.body, b"ERR_INVALID_TICKET"));
            }
        }
    }

    /// An id in the range nobody was issued is refused even with a ticket made
    /// from a made-up secret, and no account is created for it.
    #[test]
    fn a_non_steam_id_nobody_was_issued_is_refused_and_creates_nothing() {
        let (service, _, _) = nonsteam_service(pes_identity::AuthMode::Open);
        let id = ((pes_identity::nonsteam::PREFIX << 32) | 0xC123_4567).to_string();
        let ticket = pes_identity::nonsteam::build_ticket(
            id.parse().unwrap(),
            "guess",
            unix_now(),
            "0123456789abcdef",
        );
        let reply = nonsteam_auth(&service, &id, &ticket, [192, 0, 2, 1]);
        assert!(windows_contain(&reply.body, b"ERR_INVALID_TICKET"));
        let gate = service.login.as_ref().unwrap();
        assert!(matches!(
            gate.lookup(&pes_identity::Credential::NonSteam(id.clone())),
            pes_identity::Resolution::Unknown
        ));
        assert!(matches!(
            gate.lookup(&pes_identity::Credential::Serial(id)),
            pes_identity::Resolution::Unknown
        ));
    }

    /// A ticket seen from one address is refused from another.
    #[test]
    fn a_non_steam_ticket_is_refused_from_a_different_address() {
        let (service, id, secret) = nonsteam_service(pes_identity::AuthMode::Open);
        let ticket = pes_identity::nonsteam::build_ticket(
            id.parse().unwrap(),
            &secret,
            unix_now(),
            "0123456789abcdef",
        );
        assert!(windows_contain(
            &nonsteam_auth(&service, &id, &ticket, [192, 0, 2, 1]).body,
            b"NOERR"
        ));
        assert!(windows_contain(
            &nonsteam_auth(&service, &id, &ticket, [192, 0, 2, 1]).body,
            b"NOERR"
        ));
        assert!(windows_contain(
            &nonsteam_auth(&service, &id, &ticket, [198, 51, 100, 7]).body,
            b"ERR_INVALID_TICKET"
        ));
    }

    /// A banned account's identity is refused with a good ticket.
    #[test]
    fn a_banned_accounts_non_steam_identity_is_refused() {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        let account = identity.create_account("alice", None).unwrap();
        let (id, secret) = identity.issue_nonsteam_identity(account, false).unwrap();
        identity.set_ban(account, Some("test")).unwrap();
        let gate = pes_identity::LoginGate::new(
            std::sync::Arc::new(std::sync::Mutex::new(identity)),
            pes_identity::AuthMode::Open,
        );
        let service = AssetService {
            login: Some(gate),
            ..Default::default()
        };
        let ticket = pes_identity::nonsteam::build_ticket(
            id.parse().unwrap(),
            &secret,
            unix_now(),
            "0123456789abcdef",
        );
        let reply = nonsteam_auth(&service, &id, &ticket, [192, 0, 2, 1]);
        assert!(windows_contain(&reply.body, b"ERR_INVALID_TICKET"));
    }

    const LINKED: &str = "76561198000000042";

    /// A gate over an account with `LINKED` as its Steam id and a game files
    /// secret. Returns the service, the shared table, the account and secret.
    fn linked_service() -> (
        AssetService,
        std::sync::Arc<std::sync::Mutex<pes_storage_sqlite::SqliteIdentity>>,
        pes_world::ids::UserId,
        String,
    ) {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        let account = identity.create_account("alice", None).unwrap();
        identity
            .add_credential(account, &pes_identity::Credential::Serial(LINKED.into()))
            .unwrap();
        let secret = identity.ensure_game_files_secret(account, false).unwrap();
        let shared = std::sync::Arc::new(std::sync::Mutex::new(identity));
        let gate = pes_identity::LoginGate::new(shared.clone(), pes_identity::AuthMode::Registered);
        let service = AssetService {
            login: Some(gate.clone()),
            steam_login: Some(gate),
            ..Default::default()
        };
        (service, shared, account, secret)
    }

    fn signed(secret: &str, nonce: &str) -> String {
        pes_identity::nonsteam::build_ticket(LINKED.parse().unwrap(), secret, unix_now(), nonce)
    }

    /// A real Steam ticket (anything not in the signed format) and the signed
    /// ticket for the same Steam id are both accepted and reach one account.
    #[test]
    fn a_steam_ticket_and_a_signed_ticket_for_one_steam_id_reach_the_same_profile() {
        let (service, _, account, secret) = linked_service();
        let steam = nonsteam_auth(&service, LINKED, "140000006a8f2b7d", [192, 0, 2, 1]);
        assert!(windows_contain(&steam.body, b"NOERR"));
        let ticket = signed(&secret, "0123456789abcdef");
        let copy = nonsteam_auth(&service, LINKED, &ticket, [192, 0, 2, 1]);
        assert!(windows_contain(&copy.body, b"NOERR"));
        let gate = service.login.as_ref().unwrap();
        match gate.lookup(&pes_identity::Credential::Serial(LINKED.into())) {
            pes_identity::Resolution::Ok(found) => assert_eq!(found.id, account),
            other => panic!("{other:?}"),
        }
    }

    /// After a reset the old secret fails the MAC and the new one passes.
    #[test]
    fn a_reset_secret_makes_old_signed_tickets_fail_the_mac() {
        let (service, shared, account, old) = linked_service();
        let fresh = shared
            .lock()
            .unwrap()
            .ensure_game_files_secret(account, true)
            .unwrap();
        assert_ne!(fresh, old);
        let stale = nonsteam_auth(
            &service,
            LINKED,
            &signed(&old, "aaaaaaaaaaaaaaaa"),
            [192, 0, 2, 1],
        );
        assert!(windows_contain(&stale.body, b"ERR_INVALID_TICKET"));
        let ok = nonsteam_auth(
            &service,
            LINKED,
            &signed(&fresh, "bbbbbbbbbbbbbbbb"),
            [192, 0, 2, 1],
        );
        assert!(windows_contain(&ok.body, b"NOERR"));
        let checker = pes_identity::nonsteam::TicketChecker::default();
        assert_eq!(
            checker.verify(
                &signed(&old, "cccccccccccccccc"),
                LINKED.parse().unwrap(),
                Some(&fresh),
                unix_now(),
                None
            ),
            Err(pes_identity::nonsteam::TicketError::BadMac)
        );
    }

    /// A signed ticket for a Steam id no account has linked is refused, in
    /// open mode too, and creates no account.
    #[test]
    fn a_signed_ticket_for_an_unlinked_steam_id_is_refused() {
        let (service, _, _, secret) = linked_service();
        let other = "76561198000000099";
        let ticket = pes_identity::nonsteam::build_ticket(
            other.parse().unwrap(),
            &secret,
            unix_now(),
            "0123456789abcdef",
        );
        let reply = nonsteam_auth(&service, other, &ticket, [192, 0, 2, 1]);
        assert!(windows_contain(&reply.body, b"ERR_INVALID_TICKET"));
    }

    const SEED: [u8; 32] = [7; 32];

    /// A gate over a table with `LINKED` linked to one account (when
    /// `linked`), in `mode`, with `bound` as `[auth] steam_login = "bound"`.
    fn signed_service(
        mode: pes_identity::AuthMode,
        bound: bool,
        linked: bool,
    ) -> (
        AssetService,
        std::sync::Arc<std::sync::Mutex<pes_storage_sqlite::SqliteIdentity>>,
        pes_world::ids::UserId,
    ) {
        let mut identity = pes_storage_sqlite::SqliteIdentity::in_memory().unwrap();
        let account = identity.create_account("alice", None).unwrap();
        if linked {
            identity
                .add_credential(account, &pes_identity::Credential::Serial(LINKED.into()))
                .unwrap();
        }
        let shared = std::sync::Arc::new(std::sync::Mutex::new(identity));
        let gate = pes_identity::LoginGate::new(shared.clone(), mode).with_bound(bound);
        let service = AssetService {
            login: Some(gate.clone()),
            steam_login: Some(gate),
            ..Default::default()
        };
        (service, shared, account)
    }

    fn bind(
        shared: &std::sync::Arc<std::sync::Mutex<pes_storage_sqlite::SqliteIdentity>>,
        account: pes_world::ids::UserId,
        seed: &[u8; 32],
    ) {
        let public =
            pes_identity::signed::b64url_encode(&pes_identity::signed::public_key_of(seed));
        shared
            .lock()
            .unwrap()
            .bind_launcher_key(account, LINKED, &public, "test", 1)
            .unwrap();
    }

    fn nsid2(seed: &[u8; 32], nonce: &str) -> String {
        pes_identity::signed::build_ticket(seed, LINKED.parse().unwrap(), unix_now(), nonce)
    }

    fn accepted(reply: &HttpResponse) -> bool {
        windows_contain(&reply.body, b"NOERR")
    }

    fn refused_reply(reply: &HttpResponse) -> bool {
        windows_contain(&reply.body, b"ERR_INVALID_TICKET")
    }

    #[test]
    fn a_signed_ticket_for_a_bound_id_is_accepted_and_a_replay_is_refused() {
        let (service, shared, account) = signed_service(pes_identity::AuthMode::Open, false, true);
        bind(&shared, account, &SEED);
        let ticket = nsid2(&SEED, "0123456789abcdef");
        assert!(accepted(&nonsteam_auth(
            &service,
            LINKED,
            &ticket,
            [192, 0, 2, 1]
        )));
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &ticket,
            [192, 0, 2, 1]
        )));
        let keys = shared.lock().unwrap().launcher_keys(account).unwrap();
        assert!(keys[0].last_used > 0);
    }

    #[test]
    fn a_signed_ticket_with_the_wrong_key_or_stale_time_is_refused() {
        let (service, shared, account) = signed_service(pes_identity::AuthMode::Open, false, true);
        bind(&shared, account, &SEED);
        let wrong = nsid2(&[9; 32], "0123456789abcdef");
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &wrong,
            [192, 0, 2, 1]
        )));
        let stale = pes_identity::signed::build_ticket(
            &SEED,
            LINKED.parse().unwrap(),
            unix_now() - 301,
            "fedcba9876543210",
        );
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &stale,
            [192, 0, 2, 1]
        )));
    }

    #[test]
    fn a_signed_ticket_for_an_unbound_id_is_refused_in_open_mode() {
        let (service, _, _) = signed_service(pes_identity::AuthMode::Open, false, true);
        let ticket = nsid2(&SEED, "0123456789abcdef");
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &ticket,
            [192, 0, 2, 1]
        )));
    }

    #[test]
    fn a_revoked_key_verifies_nothing() {
        let (service, shared, account) = signed_service(pes_identity::AuthMode::Open, false, true);
        bind(&shared, account, &SEED);
        shared
            .lock()
            .unwrap()
            .revoke_all_launcher_keys(account)
            .unwrap();
        let ticket = nsid2(&SEED, "0123456789abcdef");
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &ticket,
            [192, 0, 2, 1]
        )));
    }

    #[test]
    fn bound_mode_refuses_a_plain_claim_and_accepts_a_signed_login() {
        let (service, shared, account) =
            signed_service(pes_identity::AuthMode::Registered, true, true);
        let plain = nonsteam_auth(&service, LINKED, "140000006a8f2b7d", [192, 0, 2, 1]);
        assert!(refused_reply(&plain));
        bind(&shared, account, &SEED);
        let ticket = nsid2(&SEED, "0123456789abcdef");
        assert!(accepted(&nonsteam_auth(
            &service,
            LINKED,
            &ticket,
            [192, 0, 2, 1]
        )));
    }

    #[test]
    fn open_and_linked_modes_accept_a_plain_claim_for_an_id_with_no_key() {
        let (open, _, _) = signed_service(pes_identity::AuthMode::Open, false, false);
        assert!(accepted(&nonsteam_auth(
            &open,
            LINKED,
            "140000006a8f2b7d",
            [192, 0, 2, 1]
        )));
        let (linked, _, _) = signed_service(pes_identity::AuthMode::Registered, false, true);
        assert!(accepted(&nonsteam_auth(
            &linked,
            LINKED,
            "140000006a8f2b7d",
            [192, 0, 2, 1]
        )));
    }

    #[test]
    fn a_plain_claim_is_refused_once_a_key_is_bound_and_accepted_after_revoke() {
        for mode in [
            pes_identity::AuthMode::Open,
            pes_identity::AuthMode::Registered,
        ] {
            let (service, shared, account) = signed_service(mode, false, true);
            assert!(accepted(&nonsteam_auth(
                &service,
                LINKED,
                "140000006a8f2b7d",
                [192, 0, 2, 1]
            )));
            bind(&shared, account, &SEED);
            assert!(refused_reply(&nonsteam_auth(
                &service,
                LINKED,
                "140000006a8f2b7d",
                [192, 0, 2, 1]
            )));
            shared
                .lock()
                .unwrap()
                .revoke_all_launcher_keys(account)
                .unwrap();
            assert!(accepted(&nonsteam_auth(
                &service,
                LINKED,
                "140000006a8f2b7d",
                [192, 0, 2, 1]
            )));
        }
    }

    #[test]
    fn a_game_files_ticket_still_passes_for_an_id_with_a_bound_key() {
        let (service, shared, account, secret) = linked_service();
        bind(&shared, account, &SEED);
        let ticket = signed(&secret, "0123456789abcdef");
        assert!(accepted(&nonsteam_auth(
            &service,
            LINKED,
            &ticket,
            [192, 0, 2, 1]
        )));
    }

    fn first_use(seed: &[u8; 32], nonce: &str) -> String {
        pes_identity::signed::build_first_use_ticket(
            seed,
            LINKED.parse().unwrap(),
            unix_now(),
            nonce,
        )
    }

    #[test]
    fn a_first_use_ticket_binds_once_for_a_linked_id() {
        let (service, shared, account) = signed_service(pes_identity::AuthMode::Open, false, true);
        let first = first_use(&SEED, "0123456789abcdef");
        assert!(accepted(&nonsteam_auth(
            &service,
            LINKED,
            &first,
            [192, 0, 2, 1]
        )));
        assert_eq!(
            shared
                .lock()
                .unwrap()
                .active_launcher_keys(account)
                .unwrap(),
            1
        );
        // A second one, from another key, is refused while a key exists.
        let second = first_use(&[9; 32], "fedcba9876543210");
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &second,
            [192, 0, 2, 1]
        )));
        assert_eq!(
            shared
                .lock()
                .unwrap()
                .active_launcher_keys(account)
                .unwrap(),
            1
        );
        // The plain ticket then works, and a plain claim does not.
        let plain = nsid2(&SEED, "00112233445566aa");
        assert!(accepted(&nonsteam_auth(
            &service,
            LINKED,
            &plain,
            [192, 0, 2, 1]
        )));
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            "140000006a8f2b7d",
            [192, 0, 2, 1]
        )));
    }

    #[test]
    fn a_first_use_ticket_for_an_unlinked_id_is_refused() {
        let (service, shared, account) = signed_service(pes_identity::AuthMode::Open, false, false);
        let ticket = first_use(&SEED, "0123456789abcdef");
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &ticket,
            [192, 0, 2, 1]
        )));
        assert_eq!(
            shared
                .lock()
                .unwrap()
                .active_launcher_keys(account)
                .unwrap(),
            0
        );
    }

    #[test]
    fn a_first_use_ticket_with_a_tampered_public_key_is_refused() {
        let (service, shared, account) = signed_service(pes_identity::AuthMode::Open, false, true);
        let ticket = first_use(&SEED, "0123456789abcdef");
        let public =
            pes_identity::signed::b64url_encode(&pes_identity::signed::public_key_of(&SEED));
        let other =
            pes_identity::signed::b64url_encode(&pes_identity::signed::public_key_of(&[9; 32]));
        let tampered = ticket.replace(&public, &other);
        assert!(refused_reply(&nonsteam_auth(
            &service,
            LINKED,
            &tampered,
            [192, 0, 2, 1]
        )));
        assert_eq!(
            shared
                .lock()
                .unwrap()
                .active_launcher_keys(account)
                .unwrap(),
            0
        );
    }

    #[test]
    fn pes2019_gets_messagepack_under_its_own_prefix() {
        let service = AssetService::default();
        let mut request = get("/pes2019/auth/steam");
        request.method = "POST".into();
        request.body = "msgid=CMD_AUTH_STEAM&rqid=1".into();
        let reply = service.route(&request).expect("the prefix routes");
        assert!(
            reply.content_type.starts_with("application/octet-stream"),
            "{}",
            reply.content_type
        );
        // A map of three members: msgid, rqid, result.
        assert_eq!(reply.body[0], 0x83, "{:02x?}", reply.body);
        // Its other endpoints still get the older generation's treatment.
        let mut live = get("/pes2019/livedata/LiveDataSetFlow");
        live.method = "POST".into();
        assert!(service.route(&live).is_some());
    }

    #[test]
    fn a_games_own_prefix_routes_and_picks_its_reply() {
        // The gate hands PES 2017 urls under its own prefix precisely so these
        // requests can be told apart, since they carry nothing else.
        let service = AssetService::default();
        let mut request = get("/pes2017/eula/pes");
        request.method = "POST".into();
        request.path = "/pes2017/auth/steam".into();
        request.body = "msgid=CMD_AUTH_STEAM&rqid=0".into();

        let reply = service.route(&request).expect("the prefix routes");
        assert_eq!(reply.status, 200);
        assert!(
            reply.content_type.starts_with("application/json"),
            "{}",
            reply.content_type
        );
        let body = String::from_utf8(reply.body).expect("utf-8");
        assert!(body.contains("\"result\":\"NOERR\""), "{body}");

        // And the unprefixed path is still the 2021 generation's MessagePack.
        let mut other = get("/auth/steam");
        other.method = "POST".into();
        other.body = "msgid=CMD_AUTH_STEAM&rqid=0".into();
        let reply = service.route(&other).expect("routed");
        assert!(
            reply.content_type.starts_with("application/octet-stream"),
            "{}",
            reply.content_type
        );
    }

    #[test]
    fn pes2015_gets_its_terms_as_plain_text_under_its_own_prefix() {
        let service = AssetService::default();
        let reply = service.route(&get("/pes2015/eula/pes")).expect("routed");
        let text = String::from_utf8_lossy(&reply.body);
        assert!(!text.contains('<') && !text.contains("</p>"), "{text}");
        assert!(text.contains("independent, open-source"), "{text}");
        assert_eq!(reply.body.last(), Some(&0));
    }

    /// The game reads the same document, and it is not a browser. Given HTML
    /// it takes offset 0x0c as a length and allocates over a gigabyte; a
    /// retail PES 2017 died on every non-empty document this server sent until
    /// this branch existed.
    #[test]
    fn the_game_gets_a_terminated_document_where_the_overlay_gets_html() {
        let service = AssetService::default();
        let mut request = get("/eula/pes");
        request.user_agent = "WinningEleven/16.0".into();

        let reply = service.route(&request).expect("routed");
        assert_eq!(reply.status, 200);
        assert_ne!(
            reply.body.first(),
            Some(&0),
            "a leading NUL reads as no document at all"
        );
        assert_eq!(
            reply.body.last(),
            Some(&0),
            "the game finds the end with strlen"
        );
        assert_eq!(
            reply.body.iter().filter(|b| **b == 0).count(),
            1,
            "an interior NUL would truncate the document",
        );
        assert!(
            reply.body.len() < 64 * 1024,
            "the client's buffer is 64 KiB"
        );
        assert!(
            reply.body.len() > MIN_DOCUMENT_BYTES,
            "the agreement screen reads {CONTRACT_ROWS} rows whether they are there or not",
        );

        // And the overlay is unaffected, which is the whole reason the two are
        // told apart rather than one format being chosen for both.
        let overlay = service.route(&get("/eula/pes")).expect("routed");
        assert!(
            overlay.content_type.starts_with("text/html"),
            "{}",
            overlay.content_type
        );
    }

    #[test]
    fn a_eula_document_is_html_because_a_browser_reads_it() {
        let service = AssetService::default();
        let reply = service.route(&get("/eula/pes")).expect("routed");
        assert_eq!(reply.status, 200);
        assert!(
            reply.content_type.starts_with("text/html"),
            "{}",
            reply.content_type
        );
        assert!(!reply.body.is_empty());
    }

    /// With nothing saved, an operator's `NoticeFeed` changes nothing: every
    /// document is exactly the static `EulaDocuments` as before this feed
    /// existed.
    #[test]
    fn an_unset_notice_feed_leaves_the_static_documents_untouched() {
        let service = AssetService::default();
        let reply = service.route(&get("/eula/pes")).expect("routed");
        assert_eq!(reply.body, service.eula.get("pes").as_bytes());
    }

    /// Once an operator saves a notice, it wins over every document name, and
    /// the same text reaches both the browser (HTML, paragraphs from blank
    /// lines) and the game (plain, padded and NUL-terminated), matching the
    /// same split the static documents already made.
    #[test]
    fn a_saved_notice_replaces_every_document_and_is_reachable_live() {
        let notice = NoticeFeed::default();
        let service = AssetService {
            notice: notice.clone(),
            ..Default::default()
        };

        // Not yet saved: the static default still answers.
        let before = service.route(&get("/eula/myclub")).expect("routed");
        assert_ne!(before.body, b"<p>Scheduled downtime Sunday.</p>".to_vec());

        notice.set(Some("Scheduled downtime\n\nSunday 14:00 UTC.".to_string()));

        let browser = service.route(&get("/eula/myclub")).expect("routed");
        assert!(
            browser.content_type.starts_with("text/html"),
            "{}",
            browser.content_type
        );
        let html = String::from_utf8(browser.body).unwrap();
        assert!(html.contains("<p>Scheduled downtime</p>"), "{html}");
        assert!(html.contains("<p>Sunday 14:00 UTC.</p>"), "{html}");

        let mut game_request = get("/eula/pes");
        game_request.user_agent = "WinningEleven/16.0".into();
        let game = service.route(&game_request).expect("routed");
        let plain = String::from_utf8(game.body.iter().take_while(|b| **b != 0).copied().collect())
            .unwrap();
        assert!(plain.starts_with("Scheduled downtime"), "{plain}");
        assert_eq!(game.body.last(), Some(&0));
    }

    /// A `<`, `&` or `"` in an operator's plain text must not become live
    /// markup in the browser's copy.
    #[test]
    fn a_saved_notice_is_escaped_before_it_becomes_html() {
        let notice = NoticeFeed::new(Some("<script>alert(1)</script> & \"quotes\"".to_string()));
        let service = AssetService {
            notice,
            ..Default::default()
        };
        let reply = service.route(&get("/eula/pes")).expect("routed");
        let html = String::from_utf8(reply.body).unwrap();
        assert!(!html.contains("<script>"), "{html}");
        assert!(html.contains("&lt;script&gt;"), "{html}");
        assert!(html.contains("&amp;"), "{html}");
        assert!(html.contains("&quot;quotes&quot;"), "{html}");
    }

    /// On a title's own port the generation is known, so a request that
    /// carries neither the prefix nor a user agent is still answered in that
    /// title's dialect.
    #[test]
    fn a_known_generation_decides_the_dialect_without_the_prefix() {
        let shared = AssetService::default();
        let own = AssetService {
            generation: Some(PES2017_GENERATION),
            ..Default::default()
        };
        let request = HttpRequest {
            method: "POST".into(),
            ..get("//auth/steam")
        };
        assert_eq!(shared.caller_generation(&request), None);
        assert_eq!(own.caller_generation(&request), Some(PES2017_GENERATION));
    }

    #[test]
    fn each_document_can_be_given_its_own_text() {
        let service = AssetService {
            eula: EulaDocuments::default().with("privacy-policy", "<p>specific</p>"),
            ..Default::default()
        };
        let specific = service.route(&get("/eula/privacy-policy")).expect("routed");
        assert_eq!(specific.body, b"<p>specific</p>");
        let fallback = service.route(&get("/eula/pes")).expect("routed");
        assert_ne!(fallback.body, b"<p>specific</p>");
    }

    /// PES 2017 reads an ad file from its own prefix and ends the job on a
    /// refusal; no file is held.
    #[test]
    fn the_ad_file_is_refused() {
        let service = AssetService::default();
        for path in [
            "/pes2017/asset/adfile",
            "/pes2018/asset/adfile",
            "/pes2019/asset/adfile",
            "/asset/adfile",
            "/pes2019/asset/agent-banner",
            "/pes2020/asset/agent-banner",
        ] {
            let reply = service.route(&get(path)).expect("routed");
            assert_eq!(reply.status, 404, "{path}");
            assert!(reply.body.is_empty());
        }
    }

    /// Every path the URL list advertises answers, so a client is never sent to
    /// an endpoint this server refuses without having said so.
    #[test]
    fn every_advertised_endpoint_answers() {
        let service = AssetService::default();
        for path in ADVERTISED_SERVICES {
            let reply = service
                .route(&get(path))
                .unwrap_or_else(|| panic!("{path} unrouted"));
            assert_eq!(reply.status, 200, "{path}");
        }
    }

    /// The form a real client actually posts.
    #[test]
    fn a_doubled_slash_names_the_same_endpoint() {
        let service = AssetService::default();
        let reply = service
            .route(&HttpRequest {
                method: "POST".into(),
                ..get("//auth/steam")
            })
            .expect("a doubled slash must route");
        assert_eq!(reply.status, 200);
        // And so does a trailing one, for the same reason.
        assert!(service.route(&get("//eula//pes")).is_some());
        assert_eq!(normalise("//auth/steam"), "/auth/steam");
        assert_eq!(normalise("/gamerelay/"), "/gamerelay");
        assert_eq!(normalise("auth/steam"), "/auth/steam");
    }

    /// The names are the protocol; the values are the player's.
    #[test]
    fn a_form_body_is_described_without_its_values() {
        let described = describe_fields("ticket=deadbeefcafe&id=12345");
        assert!(described.contains("ticket[12]"), "{described}");
        assert!(described.contains("id[5]"), "{described}");
        assert!(
            !described.contains("deadbeef"),
            "a value leaked: {described}"
        );
        assert_eq!(describe_fields(""), "none");
        assert!(describe_fields("{\"a\":1}").starts_with("json"));
    }

    /// The two fields a client reads before it will go online, and the lists it
    /// walks, which must never be a count without a list.
    #[test]
    fn the_live_data_flow_says_the_service_is_up_and_has_nothing_to_send() {
        let service = AssetService::default();
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_GET_DLC_FILELIST&rqid=0&urltype=FLOW\
&file_type=LIVEDATA&region=REGION_ALL&pid=0"
                .into(),
            ..get("//livedata/LiveDataSetFlow")
        };
        let reply = service.route(&request).expect("routed");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.content_type, "application/octet-stream");

        let body = reply.body;
        for field in [
            "status",
            "maintenance",
            "CMD_GET_DLC_FILELIST",
            "LiveDataSetFlow",
        ] {
            assert!(
                windows_contain(&body, field.as_bytes()),
                "{field} is missing"
            );
        }
        // Every list is written beside its count. A count without a list is
        // what the client walks off the end of.
        for list in ["dlcfile_list", "variation_file_list", "extra_file_list"] {
            assert!(windows_contain(&body, list.as_bytes()), "{list} is missing");
            let count = format!("{list}_count");
            assert!(
                windows_contain(&body, count.as_bytes()),
                "{count} is missing"
            );
        }
    }

    /// The manifest carries the digest and the version computed from the
    /// operator's files, and nothing else about them.
    #[test]
    fn the_manifest_carries_the_computed_digest_and_version() {
        let dir = std::env::temp_dir().join(format!("pes-assets-digest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        std::fs::write(dir.join("LIVE00000000"), b"abc").unwrap();
        let service = AssetService {
            live_data: crate::livedata::LiveDataSet::from_dir_versioned(&dir, 4242),
            base_url: "http://10.0.0.1:5000".into(),
            ..Default::default()
        };
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_GET_DLC_FILELIST&rqid=0".into(),
            ..get("//livedata/LiveDataSetFlow")
        };
        let body = service.route(&request).expect("routed").body;
        for expected in [
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "dlc_version",
            "4242",
        ] {
            assert!(
                windows_contain(&body, expected.as_bytes()),
                "{expected} is missing"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// With files to offer, the manifest lists them and says an update is
    /// available; with none it says there is nothing to fetch. Both are states
    /// a recorded session was observed in.
    #[test]
    fn pes2017s_generation_is_offered_no_live_data_files() {
        let dir = std::env::temp_dir().join(format!("pes-assets-2017-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        std::fs::write(dir.join("LIVE00000000"), b"live").unwrap();
        let service = AssetService {
            live_data: crate::livedata::LiveDataSet::from_dir(&dir),
            base_url: "http://10.0.0.1:5000".into(),
            ..Default::default()
        };
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_GET_DLC_FILELIST&rqid=0".into(),
            ..get("/pes2017/livedata/LiveDataSetFlow")
        };
        let body = service.route(&request).expect("routed").body;
        assert!(!windows_contain(&body, b"LIVE00000000"));
        assert!(windows_contain(&body, b"no_update"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pes2020_is_offered_no_live_data_and_answered_in_messagepack() {
        let dir = std::env::temp_dir().join(format!("pes-assets-2020-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        std::fs::write(dir.join("LIVE00000000"), b"live").unwrap();
        let service = AssetService {
            live_data: crate::livedata::LiveDataSet::from_dir(&dir),
            base_url: "http://10.0.0.1:5000".into(),
            ..Default::default()
        };
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_GET_DLC_FILELIST&rqid=0".into(),
            ..get("/pes2020/livedata/LiveDataSetFlow")
        };
        let body = service.route(&request).expect("routed").body;
        assert!(!windows_contain(&body, b"LIVE00000000"));
        assert!(windows_contain(&body, b"no_update"));
        let auth = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_AUTH_STEAM&rqid=1&steamid=76561198000000001".into(),
            ..get("/pes2020/auth/steam")
        };
        let body = service.route(&auth).expect("routed").body;
        assert_eq!(
            body.first().map(|b| b & 0xf0),
            Some(0x80),
            "a MessagePack map"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_manifest_lists_whatever_the_deployment_holds() {
        let dir = std::env::temp_dir().join(format!("pes-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        std::fs::write(dir.join("LIVE00000000"), b"live").unwrap();
        std::fs::write(dir.join("VARIATION0000000000"), b"variation").unwrap();

        let service = AssetService {
            live_data: crate::livedata::LiveDataSet::from_dir(&dir),
            base_url: "http://10.0.0.1:5000".into(),
            ..Default::default()
        };
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_GET_DLC_FILELIST&rqid=0".into(),
            ..get("//livedata/LiveDataSetFlow")
        };
        let body = service.route(&request).expect("routed").body;
        for expected in [
            "update_available",
            "LIVE00000000",
            "VARIATION0000000000",
            "http://10.0.0.1:5000/livedata/files/wire/LIVE00000000",
        ] {
            assert!(
                windows_contain(&body, expected.as_bytes()),
                "{expected} is missing"
            );
        }

        // And the files themselves are served at the url the manifest gave.
        let file = service
            .route(&get("/livedata/files/wire/LIVE00000000"))
            .expect("routed");
        assert_eq!(file.status, 200);
        assert_eq!(file.body, b"live");

        // A name this deployment does not hold is a 404, not a path to read.
        assert_eq!(
            service
                .route(&get("/livedata/files/wire/../secret"))
                .unwrap()
                .status,
            404
        );

        let empty = AssetService::default();
        let body = empty.route(&request).expect("routed").body;
        assert!(
            windows_contain(&body, b"no_update"),
            "an empty deployment says so"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    /// Byte for byte what a recorded session answers the same request with.
    ///
    /// Taken from a probe of a running PES 2021 server, which is the only place
    /// this shape exists: a three-entry MessagePack map, `rqid` an integer, no
    /// inner header and no form encoding anywhere in it.
    #[test]
    fn the_auth_reply_matches_a_live_servers_bytes() {
        let service = AssetService::default();
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_AUTH_STEAM&rqid=7&urltype=AUTH_STEAM\
&ticket=aabbcc&steamid=76561198000000000&package_type=DEFAULT"
                .into(),
            ..get("//auth/steam")
        };
        let reply = service.route(&request).expect("routed");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.content_type, "application/octet-stream");

        // A recorded session sends 41 bytes for this request. Ours differ only in
        // the order the three entries appear, because this encoder sorts keys
        // and theirs emits them in insertion order. MessagePack maps carry no
        // order, and the client already accepts every sorted reply the gate
        // sends over TCP, so the length and the encodings are what is asserted.
        assert_eq!(
            reply.body.len(),
            41,
            "the recorded session's reply to this request is 41 bytes"
        );
        assert_eq!(reply.body[0], 0x83, "a three-entry fixmap");
        assert!(
            windows_contain(&reply.body, &[0xa4, b'r', b'q', b'i', b'd', 0x07]),
            "rqid is echoed as an integer, not as the string the request spelled it",
        );
        assert!(windows_contain(&reply.body, b"CMD_AUTH_STEAM"));
        assert!(windows_contain(&reply.body, b"NOERR"));

        // The player's ticket is not echoed back into anything.
        assert!(
            !windows_contain(&reply.body, b"aabbcc"),
            "the ticket leaked"
        );
    }

    fn windows_contain(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    /// The relay question is answered as a MessagePack map with `result` and
    /// `game_sycom`, which is what the client's decoder reads; `{}` left its
    /// result empty and the match was abandoned.
    #[test]
    fn the_gamerelay_question_is_answered_peer_to_peer_in_messagepack() {
        let service = AssetService::default();
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_GET_GAMERELAY&rqid=0&urltype=GET_GAMERELAY&pid=141458799".into(),
            ..get("//gamerelay")
        };
        let reply = service.route(&request).expect("routed");
        assert_eq!(reply.content_type, "application/octet-stream");
        // A MessagePack fixmap (0x80..0x8f), not JSON's `{`.
        assert_eq!(
            reply.body[0] & 0xf0,
            0x80,
            "{:02x?}",
            &reply.body[..8.min(reply.body.len())]
        );
        let has = |needle: &[u8]| reply.body.windows(needle.len()).any(|w| w == needle);
        for needle in [
            &b"CMD_GET_GAMERELAY"[..],
            b"result",
            b"NOERR",
            b"game_sycom",
            b"P2P",
        ] {
            assert!(has(needle), "{}", String::from_utf8_lossy(needle));
        }
    }

    /// The relay quality list is answered with `result` and empty lists, not
    /// `{}`, which the Online Divisions screen reports as `C_IBJL_0008_200`.
    #[test]
    fn the_relay_quality_list_is_answered_empty_with_a_result() {
        let service = AssetService::default();
        let request = HttpRequest {
            method: "POST".into(),
            body: "msgid=CMD_GET_GAMERELAY_QUALITYCHECKLIST&rqid=0&urltype=GET_GAMERELAY_QUALITYCHECKLIST&pid=1".into(),
            ..get("//gamerelay/qualitychecklist")
        };
        let reply = service.route(&request).expect("routed");
        let has = |needle: &[u8]| reply.body.windows(needle.len()).any(|w| w == needle);
        for needle in [
            &b"CMD_GET_GAMERELAY_QUALITYCHECKLIST"[..],
            b"result",
            b"NOERR",
            b"quality_list_num",
        ] {
            assert!(has(needle), "{}", String::from_utf8_lossy(needle));
        }
    }

    /// A board answers with the ranked players, best first, in each title's
    /// dialect: JSON for PES 2017 under its prefix, MessagePack for PES 2021.
    #[test]
    fn a_ranking_board_carries_the_ranked_players_in_order() {
        use crate::rankings::{ClanStanding, Standings};
        use pes_world::records::{PlayerStats, RankEntry};
        struct Two;
        impl Standings for Two {
            fn players(&self, _: Option<&str>) -> Vec<RankEntry> {
                [(1, 7, "Ben", 3), (2, 4, "Ana", 1)]
                    .into_iter()
                    .map(|(rank, p, name, won)| RankEntry {
                        rank,
                        profile: pes_world::ProfileId(p),
                        name: name.into(),
                        stats: PlayerStats {
                            played: won,
                            won,
                            ..Default::default()
                        },
                    })
                    .collect()
            }
            fn clans(&self) -> Vec<(u32, ClanStanding)> {
                Vec::new()
            }
        }
        let service = AssetService {
            standings: Some(Arc::new(Two)),
            ..Default::default()
        };
        let post = |path: &str, body: &str| HttpRequest {
            method: "POST".into(),
            body: body.into(),
            user_agent: String::new(),
            ..get(path)
        };

        let reply = service
            .route(&post(
                "//pes2017/ranking/RANK",
                "msgid=CMD_GET_RANKING&rqid=9&urltype=RANK&start_index=0&sort=0&order=0",
            ))
            .expect("routed");
        let json: serde_json::Value =
            serde_json::from_slice(&reply.body).expect("PES 2017 reads JSON");
        assert_eq!(json["result"], "NOERR");
        assert_eq!(json["rqid"], 9);
        assert_eq!(json["total_rank_num"], 2);
        let rows = json["rank_list"].as_array().expect("a list");
        let names: Vec<&str> = rows
            .iter()
            .map(|r| r["user"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["Ben", "Ana"]);
        assert_eq!(rows[0]["rank"], 1);
        assert_eq!(rows[0]["user"]["pid"], 7);
        assert_eq!(rows[0]["user"]["match_record"]["win_count"], 3);

        let reply = service
            .route(&post("//ranking/DIVISION_RANK", "msgid=CMD_GET_DIVISION_RANKING&rqid=2&urltype=DIVISION_RANK&start_index=0&view_num=50&division=D12"))
            .expect("routed");
        let at = |needle: &[u8]| reply.body.windows(needle.len()).position(|w| w == needle);
        assert!(
            serde_json::from_slice::<serde_json::Value>(&reply.body).is_err(),
            "PES 2021 reads MessagePack"
        );
        assert!(
            at(b"pname").is_some(),
            "PES 2021 names a player with its name record"
        );
        assert!(at(b"Ben").unwrap() < at(b"Ana").unwrap(), "best first");
    }

    /// PES 2018 reads JSON under its own prefix and its ranking lists PES 2018
    /// players only; PES 2017's board is unchanged.
    #[test]
    fn pes2018_ranking_is_json_and_scoped_to_its_own_players() {
        use crate::rankings::Standings;
        use pes_world::records::{PlayerStats, RankEntry};
        struct Tagged;
        impl Standings for Tagged {
            fn players(&self, _: Option<&str>) -> Vec<RankEntry> {
                self.players_in(None, "")
            }
            fn players_in(&self, _: Option<&str>, title: &str) -> Vec<RankEntry> {
                let name = match title {
                    "pes2018" => "Eighteen",
                    "pes2017" => "Seventeen",
                    "pes2015" => "Fifteen",
                    "pes2016" => "Sixteen",
                    _ => "Other",
                };
                vec![RankEntry {
                    rank: 1,
                    profile: pes_world::ProfileId(1),
                    name: name.into(),
                    stats: PlayerStats::default(),
                }]
            }
            fn clans(&self) -> Vec<(u32, crate::rankings::ClanStanding)> {
                Vec::new()
            }
        }
        let service = AssetService {
            standings: Some(Arc::new(Tagged)),
            ..Default::default()
        };
        let ask = |prefix: &str| {
            let reply = service
                .route(&HttpRequest {
                    method: "POST".into(),
                    body: "msgid=CMD_GET_RANKING&rqid=9&urltype=RANK&start_index=0&sort=0&order=0"
                        .into(),
                    user_agent: String::new(),
                    ..get(&format!("//{prefix}/ranking/RANK"))
                })
                .expect("routed");
            let json: serde_json::Value = serde_json::from_slice(&reply.body).expect("JSON");
            assert_eq!(json["result"], "NOERR");
            json["rank_list"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["user"]["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ask("pes2018"), ["Eighteen"]);
        assert_eq!(ask("pes2017"), ["Seventeen"]);
        // PES 2015 and PES 2016 take PES 2017's dialect (their decoders read
        // the same keys) but each lists its own players.
        assert_eq!(ask("pes2015"), ["Fifteen"]);
        assert_eq!(ask("pes2016"), ["Sixteen"]);
    }

    /// The account services answer in the caller's dialect, each from its own
    /// kind's path, and the myClub board is a ranking path like the others.
    #[test]
    fn the_account_services_and_the_myclub_boards_route() {
        let post = |path: &str, body: &str| HttpRequest {
            method: "POST".into(),
            body: body.into(),
            user_agent: String::new(),
            ..get(path)
        };
        let service = AssetService {
            account: crate::account_services::AccountState {
                efootball_points: Some(Arc::new(|_| 30)),
                ..Default::default()
            },
            ..Default::default()
        };
        let reply = service
            .route(&post(
                "//konamiid/api",
                "msgid=CMD_GET_E_FOOTBALL_POINT&rqid=3&urltype=KONAMIID_API&pid=5",
            ))
            .expect("routed");
        assert!(
            serde_json::from_slice::<serde_json::Value>(&reply.body).is_err(),
            "PES 2021 reads MessagePack"
        );
        assert!(windows_contain(&reply.body, b"e_football_point_num"));
        let reply = service
            .route(&post(
                "//playdata/match",
                "msgid=CMD_SET_PLAYDATA_MATCH&rqid=8&urltype=PLAYDATA_MATCH&pid=5&play_data=x",
            ))
            .expect("routed");
        assert!(windows_contain(&reply.body, b"NOERR"));
        let reply = service
            .route(&post(
                "//pes2017/ranking/MYCLUB_RANKING",
                "msgid=CMD_GET_MYCLUB_RANKING&rqid=1&urltype=MYCLUB_RANKING",
            ))
            .expect("routed");
        let json: serde_json::Value =
            serde_json::from_slice(&reply.body).expect("PES 2017 reads JSON");
        assert_eq!(json["result"], "NOERR");
        assert_eq!(json["total_rank_num"], 0);
    }

    /// An uploaded avatar comes back as it was sent; a player with none gets
    /// the empty object, which the client carries on through (observed), and
    /// not a zero-size avatar, which it exits on (observed).
    #[test]
    fn an_avatar_is_read_back_by_its_owners_pid() {
        let source: AvatarSource = Arc::new(|pid| {
            (pid == 141458799).then(|| {
                vec![
                    ("avatar_data_size".to_string(), "4".to_string()),
                    ("avatar_data".to_string(), "QUJD".to_string()),
                    ("avatar_md5".to_string(), "abc".to_string()),
                ]
            })
        });
        let service = AssetService {
            avatars: Some(source),
            ..Default::default()
        };
        let ask = |pid: &str| {
            let reply = service
                .route(&HttpRequest {
                    method: "POST".into(),
                    body: format!("msgid=CMD_GET_AVATAR_HTTP&rqid=4&urltype=AVATAR&client=NETCLIENT&pid={pid}"),
                    user_agent: String::new(),
                    ..get("//pes2017/avatar/service/AVATAR")
                })
                .expect("routed");
            serde_json::from_slice::<serde_json::Value>(&reply.body).expect("PES 2017 reads JSON")
        };
        let found = ask("141458799");
        assert_eq!(found["result"], "NOERR");
        assert_eq!(found["avatar_data_size"], 4);
        assert_eq!(found["avatar_data"], "QUJD");
        assert_eq!(found["avatar_md5"], "abc");
        let none = ask("5");
        assert_eq!(none, serde_json::json!({}));
    }

    /// PES 2019 and PES 2020 read every reply as MessagePack, so a player with
    /// no avatar, and an advertised endpoint with no answer yet, get the empty
    /// map `0x80`; `{}` read as an integer and crashed PES 2019 (observed).
    #[test]
    fn the_messagepack_titles_get_an_empty_map_and_not_json() {
        let service = AssetService::default();
        for prefix in ["/pes2019", "/pes2020"] {
            let reply = service
                .route(&HttpRequest {
                    method: "POST".into(),
                    body: "msgid=CMD_GET_AVATAR_HTTP&rqid=4&urltype=AVATAR&pid=5".into(),
                    ..get(&format!("/{prefix}/avatar/service/AVATAR"))
                })
                .expect("routed");
            assert_eq!(reply.body, vec![0x80], "{prefix}");
            assert_eq!(reply.content_type, "application/octet-stream");
        }
        let reply = service
            .route(&HttpRequest {
                method: "POST".into(),
                body: "msgid=CMD_GET_AVATAR_HTTP&rqid=4&urltype=AVATAR&pid=5".into(),
                ..get("//avatar/service/AVATAR")
            })
            .expect("routed");
        assert_eq!(
            reply.body,
            b"{}".to_vec(),
            "PES 2021 keeps the empty object"
        );
    }

    /// Every advertised endpoint, under both MessagePack titles, answers with a
    /// body whose first byte is a map header, never `{` (0x7b), text or HTML.
    #[test]
    fn every_advertised_endpoint_of_the_messagepack_titles_is_a_messagepack_map() {
        let service = AssetService::default();
        for prefix in ["/pes2019", "/pes2020"] {
            for endpoint in ADVERTISED_SERVICES {
                let reply = service
                    .route(&HttpRequest {
                        method: "POST".into(),
                        body: "msgid=CMD_X&rqid=3&pid=5&urltype=X".into(),
                        ..get(&format!("{prefix}{endpoint}"))
                    })
                    .unwrap_or_else(|| panic!("{prefix}{endpoint} routed"));
                let first = reply.body.first().copied().unwrap_or(0);
                assert_eq!(reply.status, 200, "{prefix}{endpoint}");
                assert!(
                    (0x80..=0x8f).contains(&first) || first == 0xde || first == 0xdf,
                    "{prefix}{endpoint} starts {first:#x}"
                );
                assert_eq!(reply.content_type, "application/octet-stream");
            }
        }
    }

    #[test]
    fn the_messagepack_titles_skip_the_pes2013_era_documents() {
        let service = AssetService {
            key_value_documents: Some(std::sync::Arc::new(|_, _| Some("a=1".to_string()))),
            binary_documents: Some(std::sync::Arc::new(|path| {
                path.contains("topmenu").then(|| b"text".to_vec())
            })),
            ..Default::default()
        };
        for path in [
            "/pes2019/pes2013/gameid_auth",
            "/pes2020/pes2013/pcspec.bin",
            "/pes2019/pes2013/topmenu.bin",
            "/pes2020/anything/else",
        ] {
            let reply = service.route(&HttpRequest {
                method: "POST".into(),
                ..get(path)
            });
            assert!(
                reply.as_ref().is_none_or(|r| r.body.first() == Some(&0x80)),
                "{path}"
            );
        }
        let other = service.route(&HttpRequest {
            method: "POST".into(),
            ..get("/anything/else")
        });
        assert_eq!(other.expect("kept for others").body, b"a=1\0".to_vec());
    }

    #[test]
    fn an_unrouted_path_of_the_messagepack_titles_is_a_404_with_an_empty_map() {
        for prefix in ["/pes2019", "/pes2020"] {
            let reply = unrouted_messagepack_response(&format!("{prefix}/nothing"))
                .expect("a messagepack title");
            assert_eq!((reply.status, reply.body), (404, vec![0x80]));
        }
        assert!(unrouted_messagepack_response("/pes2017/nothing").is_none());
        assert!(unrouted_messagepack_response("/nothing").is_none());
        let gate = crate::http::HttpGate::default();
        assert_eq!(gate.route(&get("/pes2019/nothing")).body, vec![0x80]);
        assert_eq!(gate.route(&get("/nothing")).body, b"not found\n".to_vec());
    }

    #[test]
    fn the_messagepack_titles_answer_rankings_and_account_services_in_messagepack() {
        let service = AssetService::default();
        for path in [
            "/pes2019/ranking/RANK",
            "/pes2020/ranking/CLAN_RANKING_BYID",
            "/pes2019/gamerelay",
            "/pes2020/gamerelay/qualitychecklist",
            "/pes2019/ntl/turn/serverlist",
            "/pes2020/livedata/LiveDataSetFlow",
            "/pes2019/auth/steam",
        ] {
            let reply = service
                .route(&HttpRequest {
                    method: "POST".into(),
                    body: "msgid=CMD_X&rqid=1&pid=1&steamid=76561198000000001".into(),
                    ..get(path)
                })
                .expect("routed");
            assert!(
                matches!(reply.body.first(), Some(0x80..=0x8f | 0xde | 0xdf)),
                "{path}: {:02x?}",
                &reply.body[..reply.body.len().min(4)]
            );
        }
    }

    #[test]
    fn something_that_was_never_advertised_is_not_claimed() {
        let service = AssetService::default();
        assert!(service.route(&get("/nothing/here")).is_none());
        // A traversal attempt is not a document name.
        assert!(service.route(&get("/eula/../secret")).is_none());
    }

    /// With the diagnostic relay on, a player the callback names is told to
    /// use the relay (`SC`) at the probe's endpoint; every other player, and
    /// every player with it off, is told peer to peer.
    #[test]
    fn the_relay_probe_switches_gamerelay_to_sc_for_the_players_it_names() {
        let ask = |service: &AssetService, pid: i64| {
            let request = HttpRequest {
                method: "POST".into(),
                body: format!("msgid=CMD_GET_GAMERELAY&rqid=0&urltype=GET_GAMERELAY&pid={pid}"),
                ..get("//gamerelay")
            };
            service.route(&request).expect("routed").body
        };
        let off = AssetService::default();
        assert!(windows_contain(&ask(&off, 7), b"P2P"));

        let on = AssetService {
            relay_probe: Some(RelayProbe {
                host: "192.0.2.9".into(),
                port: 3999,
                applies: Arc::new(|pid| pid == 7),
            }),
            ..Default::default()
        };
        let sc = ask(&on, 7);
        for needle in [
            &b"SC"[..],
            b"gamerelay_index",
            b"ip_addr",
            b"192.0.2.9",
            b"port",
            b"grid",
            b"NOERR",
        ] {
            assert!(
                windows_contain(&sc, needle),
                "{}",
                String::from_utf8_lossy(needle)
            );
        }
        assert!(!windows_contain(&sc, b"P2P"));
        assert!(
            windows_contain(&ask(&on, 8), b"P2P"),
            "a player outside the callback stays peer to peer"
        );
    }

    /// The forwarding relay names the port its callback gives for the player,
    /// in the decoded reply's own fields, and is asked before the probe; a
    /// player it has no port for falls through to the probe, then to P2P.
    #[test]
    fn the_game_relay_answers_sc_with_the_match_endpoint() {
        let ask = |service: &AssetService, pid: i64| {
            let request = HttpRequest {
                method: "POST".into(),
                body: format!("msgid=CMD_GET_GAMERELAY&rqid=0&urltype=GET_GAMERELAY&pid={pid}"),
                ..get("//gamerelay")
            };
            service.route(&request).expect("routed").body
        };
        // MessagePack: a fixstr key, then its value.
        let pair = |key: &str, value: &[u8]| {
            let mut out = vec![0xa0 | key.len() as u8];
            out.extend_from_slice(key.as_bytes());
            out.extend_from_slice(value);
            out
        };
        let text = |v: &str| {
            let mut out = vec![0xa0 | v.len() as u8];
            out.extend_from_slice(v.as_bytes());
            out
        };
        let service = AssetService {
            game_relay: Some(GameRelay {
                host: "192.0.2.20".into(),
                endpoint: Arc::new(|pid| (pid == 7).then_some(41000)),
            }),
            relay_probe: Some(RelayProbe {
                host: "192.0.2.9".into(),
                port: 3999,
                applies: Arc::new(|pid| pid != 8),
            }),
            ..Default::default()
        };
        let sc = ask(&service, 7);
        for expected in [
            pair("result", &text("NOERR")),
            pair("game_sycom", &text("SC")),
            pair("ip_addr", &text("192.0.2.20")),
            pair("port", &[0xcd, 0xa0, 0x28]),
            pair("gamerelay_index", &[0x01]),
            pair("grid", &[0x01]),
        ] {
            assert!(
                windows_contain(&sc, &expected),
                "{}",
                String::from_utf8_lossy(&expected)
            );
        }

        let probed = ask(&service, 10);
        assert!(
            windows_contain(&probed, &pair("ip_addr", &text("192.0.2.9"))),
            "no relay port: the probe"
        );
        let p2p = ask(&service, 8);
        assert!(windows_contain(&p2p, &pair("game_sycom", &text("P2P"))));
        assert!(!windows_contain(&p2p, b"ip_addr"));
    }

    /// With a TURN server configured the list names it, with a login minted
    /// for the asking player; without one it is answered with `result` alone.
    #[test]
    fn the_turn_list_names_the_server_with_a_login_for_the_asking_player() {
        let ask = |service: &AssetService, pid: i64| {
            let request = HttpRequest {
                method: "POST".into(),
                body: format!(
                    "msgid=CMD_GET_TURN_SERVER_LIST&rqid=0&urltype=GET_TURN_SERVER_LIST&pid={pid}"
                ),
                ..get("/ntl/turn/serverlist")
            };
            service.route(&request).expect("routed").body
        };
        let off = AssetService::default();
        assert!(!windows_contain(&ask(&off, 7), b"turn_server_list"));

        let on = AssetService {
            turn: Some(TurnList {
                host: "192.0.2.9".into(),
                port: 3478,
                tls_port: 5349,
                credentials: Arc::new(|pid| (format!("id-{pid}"), format!("pw-{pid}"))),
            }),
            ..Default::default()
        };
        let body = ask(&on, 7);
        for needle in [
            &b"turn_server_list"[..],
            b"zone",
            b"address",
            b"192.0.2.9",
            b"port",
            b"tls_port",
            b"id-7",
            b"pw-7",
            b"origin",
            b"server_certificate",
            b"server_certificate_data_size",
            b"NOERR",
        ] {
            assert!(
                windows_contain(&body, needle),
                "{}",
                String::from_utf8_lossy(needle)
            );
        }
        let entry_start = body
            .windows(16)
            .position(|w| w == b"turn_server_list")
            .expect("list");
        assert!(
            !windows_contain(&body[entry_start..], b"id-7"),
            "the login is read from the top level, not from the server entry"
        );
        assert!(
            windows_contain(&ask(&on, 8), b"id-8"),
            "each player gets its own login"
        );
        // The client drops an entry whose `tls_port` is 0 (`0x14123ec10`),
        // and connects to it over TLS when it is not.
        assert!(
            windows_contain(&body, b"tls_port\xcd\x14\xe5"),
            "tls_port is the configured TLS port"
        );
        assert!(
            windows_contain(&body, b"port\xcd\x0d\x96"),
            "port is the UDP port"
        );
    }
}
