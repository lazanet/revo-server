//! What the gate answers besides the server list.
//!
//! Five of the gate's commands carry payload beyond `result`, and every one of
//! them is a deployment's choice rather than a fact about a game binary: which
//! patch level to claim, what the licence text says, what news to show, where the
//! client fetches its out-of-band files. They are grouped here so a deployment
//! sets them in one place, and so `gate.rs` stays about the sequence.
//!
//! # Where the field names come from
//!
//! Observed on the wire from a recorded session that real PES 2013
//! clients connect to, recorded in `corpus/seam/captured-kv-session.json`. That
//! is a stronger source than the decompile notes for these particular commands,
//! which listed them among the replies nobody had mapped. It is still not proof
//! the client requires a given field: a recorded reply can carry more than is
//! read. What it does establish is that a client accepts this shape.
//!
//! # Why the defaults answer rather than refuse
//!
//! Unlike the server list, none of these sends a client anywhere on a wrong
//! answer. The sequence moves to the next command on success, so a made-up
//! version string costs nothing, and an empty news list is a defined state the
//! client's own menu has. The one that would matter is [`UrlEntry`], which points
//! at files a deployment has to actually serve, so it defaults to empty rather
//! than to a plausible-looking address that resolves to nothing.

use pes_proto::KvMessage;

use crate::live::Live;

/// Field names, as observed.
const VERSION: &str = "version";
const PATCH_VERSION: &str = "patch_version";
const DLC_VERSION: &str = "dlc_version";
const EULA_VERSION: &str = "eula_version";
const LIVEDATA_VERSION: &str = "livedata_version";
const EULA_MYCLUB_VERSION: &str = "eula_myclub_version";
const EULA_PRIVACY_POLICY_VERSION: &str = "eula_privacy_policy_version";
const EULA_PRIVACY_NOTICE_VERSION: &str = "eula_privacy_notice_version";
const EULA_PP_CALIFORNIA_VERSION: &str = "eula_privacy_policy_california_version";
const EULA_PP_JAPAN_VERSION: &str = "eula_privacy_policy_japan_version";
const EULA: &str = "eula";
const DATE: &str = "date";
const INFO_NUM: &str = "info_num";
const INFO_LIST: &str = "ilist";
const INFO_ID: &str = "info_id";
const INFO_SUBJECT: &str = "mes_subject";
const INFO_BODY: &str = "mes_body";
const INFO_IMPORTANT: &str = "important";
const INFO_PRESENT: &str = "present";
const URL_NUM: &str = "url_num";
const URL_LIST: &str = "ulist";
const URL_TYPE: &str = "type";
const URL: &str = "url";
const URL_VERSION: &str = "version";
const URL_SIZE: &str = "file_size";

/// The four version strings `CMD_GET_SVRVERSION` answers with.
///
/// All four are text on the wire even though they look numeric, because a
/// version is compared as a string by whatever reads it and `1.03` is not a
/// number this protocol could carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    pub server: String,
    pub patch: String,
    pub dlc: String,
    pub eula: String,
    /// The extra version fields the 2021 generation's reply carries.
    ///
    /// `None` writes none of them, which is what the 2010-2013 titles expect.
    /// The recorded 2021 session carries all seven alongside the four above (observed,
    /// in `corpus/pes2021/raw/gate-session-2026-09-14.jsonl`), and a client
    /// that asks for a version reports its own `patch_version` in the request,
    /// so a deployment that answers with a different one is claiming to be a
    /// build the player does not have.
    pub extended: Option<ExtendedVersions>,
}

/// The version fields only the 2021 generation asks about.
///
/// Every one of these is text on the wire, and every value here is what a live
/// server was observed sending. They are separated from [`Versions`] rather than
/// defaulted into it so that an older title's reply keeps exactly the four
/// fields its client reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtendedVersions {
    pub livedata: String,
    pub eula_myclub: String,
    pub eula_privacy_policy: String,
    pub eula_privacy_notice: String,
    pub eula_privacy_policy_california: String,
    pub eula_privacy_policy_japan: String,
}

impl Default for ExtendedVersions {
    fn default() -> Self {
        Self {
            livedata: "0".into(),
            eula_myclub: "1".into(),
            eula_privacy_policy: "1".into(),
            eula_privacy_notice: "0".into(),
            eula_privacy_policy_california: "0".into(),
            eula_privacy_policy_japan: "0".into(),
        }
    }
}

/// Field names of the reply to `CMD_GET_GLOBALINFOTITLELIST`.
///
/// The client's menu announcements. Observed by probing a recorded session,
/// and carried by the PES 2013 client too, which builds the same two names
/// beside its `CMD_GET_TOPINFOLIST` request: one shape, two generations, one
/// typo.
///
/// The count is spelled with three n's. That is Konami's typo, not one here,
/// and a client presumably reads the name verbatim, so it has to be reproduced
/// exactly. The pair of names is kept side by side so nobody "fixes" one.
pub const ANNOUNCE_LIST: &str = "announce_info_list";
pub const ANNOUNCE_LIST_NUM: &str = "annnounce_info_list_num";

/// Write an empty announcement list.
///
/// Empty is what this server has to say, and it is a state the client's own
/// menu has. What matters is that the count is present and zero rather than
/// missing: a client that reads a count before looping wants to read zero, the
/// same reasoning the server list already follows.
pub fn write_announcements(reply: &mut KvMessage) {
    reply.set_num(ANNOUNCE_LIST_NUM, 0);
    reply.set_list(ANNOUNCE_LIST, Vec::new());
}

impl Versions {
    /// Advertise version zero for every terms-of-use document.
    ///
    /// **This does not stop a client asking for them.** The three fields that
    /// are already zero in the recorded session's reply are documents the client never
    /// asks about, which made zero look like "not required"; a client told zero
    /// for all six still showed its Terms of Use dialog and still demanded all
    /// three documents before it would go online (observed). So whatever
    /// decides that is not here.
    ///
    /// Kept because the version a server advertises is its to choose, and a
    /// deployment that changes its documents has to be able to say so. What it
    /// controls is not the dialog.
    pub fn without_terms(mut self) -> Self {
        self.eula = "0".into();
        if let Some(extended) = self.extended.as_mut() {
            extended.eula_myclub = "0".into();
            extended.eula_privacy_policy = "0".into();
        }
        self
    }

    /// The versions a PES 2021 client is told, matching the build it reports.
    ///
    /// The client sends its own `patch_version` and `dlc_version` in the
    /// request. These are the values a recorded session answered a 1.07.02 client
    /// with, and they are the same ones the client reported.
    pub fn pes2021() -> Self {
        Self {
            server: "1.07.02".into(),
            patch: "1.07.02".into(),
            dlc: "7.00".into(),
            eula: "1".into(),
            extended: Some(ExtendedVersions::default()),
        }
    }
}

impl Versions {
    /// The versions a PES 2018 client is told when its request names none.
    ///
    /// OBSERVED 2026-10-20: the retail client reports `patch_version` 1.05.02
    /// and `dlc_version` 4.01 in `CMD_GET_SVRVERSION`, and
    /// [`GateInfo::write_versions`] echoes both, so a client that names its
    /// build is never told a newer one. These are the answer for one that does
    /// not, kept at its own build so that this title cannot fall back to PES
    /// 2021's `1.07.02` and `7.00`, which a 1.05.02 client would read as an
    /// update to take. The other fields are PES 2021's: PES 2018 reads the
    /// same `eula_*` and `livedata_version` keys (its schema) and nothing
    /// observed says it wants others.
    pub fn pes2018() -> Self {
        Self {
            server: "1.05.02".into(),
            patch: "1.05.02".into(),
            dlc: "4.01".into(),
            ..Self::pes2021()
        }
    }

    /// PES 2014's own values.
    ///
    /// READ from the image: the client's game version is the string `1.00`
    /// (its version table is built at 0xc02970, which parses it into the
    /// integer 100) and every data pack slot starts at `0.00`; Options > Data
    /// Version shows "Version 1.00" and a Data Pack of "Unimplemented".
    /// OBSERVED (2026-10-22): `dlc_version` "1.00" in this reply put up "There
    /// is a new Data Pack available" and stopped the boot sequence, while
    /// "0.00" let it run to the main menu. `version`, `patch_version` and
    /// `eula_version` were accepted as `1.00.0000`, `1.00.0000` and `1` and as
    /// `1.00`, `1.00` and `1.0`, so those three are not compared strictly.
    ///
    /// CHOSEN: the fixed point of all of it, the client's own values, so the
    /// reply can never read as an update. The comparison site itself was not
    /// found in the image.
    pub fn pes2014() -> Self {
        Self {
            server: "1.00".into(),
            patch: "1.00".into(),
            dlc: "0.00".into(),
            eula: "1".into(),
            extended: None,
        }
    }

    /// PES 2019's own build: `1.06.00` is READ from the image (the string at
    /// 0x14252b098, beside the source path `patch10600`). The data pack
    /// version is CHOSEN as `0.00`, the value the image carries for every
    /// pack it lists, because no client has reported its own; the handler
    /// echoes the client's `patch_version` and `dlc_version` when it names
    /// them, so this is only the fallback.
    pub fn pes2019() -> Self {
        Self {
            server: "1.06.00".into(),
            patch: "1.06.00".into(),
            dlc: "0.00".into(),
            ..Self::pes2021()
        }
    }

    /// PES 2020's own build: `1.08.01` is READ from the image (the string at
    /// 0x142913d98, beside the source path `patch10801`). The data pack
    /// version is CHOSEN as `0.00`, as for PES 2019, because no client has
    /// reported its own; the handler echoes the client's `patch_version` and
    /// `dlc_version` when it names them, so this is only the fallback, and it
    /// keeps a 1.08.01 client from reading PES 2021's `1.07.02` as an update
    /// (and a newer data pack as one to download).
    pub fn pes2020() -> Self {
        Self {
            server: "1.08.01".into(),
            patch: "1.08.01".into(),
            dlc: "0.00".into(),
            ..Self::pes2021()
        }
    }
}

impl Default for Versions {
    /// **A server with nothing to serve must not advertise a newer version.**
    ///
    /// `dlc` used to default to `1.07`, taken from the recorded session's manifest.
    /// That server had the data pack; this one does not, and a PES 2013 client
    /// told a version above its own parks on "There is a new Data Pack
    /// available. Please select [Information] -> [Data Pack update] on the Top
    /// Menu to download the data." - observed, traced to state 20 of the menu
    /// scene at `0x55cb70`, which builds that message (id `0x003400dc`) and
    /// waits for it. The screen shows only the "Establishing communications"
    /// spinner, so the cause is invisible from the client.
    ///
    /// Echoing the client's own would be better, and it does report them -
    /// `MSG_REQAUTH` carries `ver`, `szPatchVersion` and `szDLContentsVersion`,
    /// and a retail client sends `"PC  1.00"`, `"1.04"` and `"0.00"`. But
    /// `CMD_GET_SVRVERSION` is answered on the **gate** connection, which the
    /// client opens before it authenticates anywhere, so at the moment this
    /// has to be answered nothing has been claimed yet.
    ///
    /// So it answers what is true instead: `0.00` is what a client with no data
    /// pack reports, and it is what this server has to offer. A deployment that
    /// really does serve one sets these to what it serves.
    fn default() -> Self {
        Self {
            server: "1.0".into(),
            patch: "1.00".into(),
            dlc: "0.00".into(),
            eula: "1.0".into(),
            extended: None,
        }
    }
}

/// One item in the news list the client shows before login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformationItem {
    pub id: i64,
    /// When the item was posted, in Unix seconds.
    pub date: i64,
    pub subject: String,
    pub body: String,
    /// Both flags are sent as the text `"0"` or `"1"`, not as numbers. Kept as
    /// booleans here and converted on the way out, so a deployment cannot write
    /// a third value.
    pub important: bool,
    pub present: bool,
}

impl InformationItem {
    pub fn new(id: i64, date: i64, subject: &str, body: &str) -> Self {
        Self {
            id,
            date,
            subject: subject.to_string(),
            body: body.to_string(),
            important: false,
            present: false,
        }
    }

    fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_num(DATE, self.date);
        r.set_num(INFO_ID, self.id);
        r.set_text(INFO_SUBJECT, &self.subject);
        r.set_text(INFO_BODY, &self.body);
        r.set_text(INFO_IMPORTANT, flag(self.important));
        r.set_text(INFO_PRESENT, flag(self.present));
        r
    }
}

fn flag(on: bool) -> &'static str {
    if on {
        "1"
    } else {
        "0"
    }
}

/// One entry in the list of files the client fetches over HTTP.
///
/// The kinds observed are `PC_SPEC`, `KONAMIID`, `GAMEID_AUTH` and `EULA_PES`.
/// Two of them are not files at all: `KONAMIID` and `GAMEID_AUTH` are the
/// endpoints the client posts to in order to register and to authenticate before
/// the binary handshake will accept it. That is the out-of-band half of login,
/// and it is why `MSG_REQAUTH` can be answered without this server ever seeing a
/// password over the game protocol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlEntry {
    pub kind: String,
    pub url: String,
    pub version: i64,
    /// Bytes, as the client should expect. Sent even for the endpoints that are
    /// not files, where the recorded session carries a small number and the client does
    /// not appear to check it.
    pub size: i64,
    /// A digest of the file. The recorded session carries `0`, which is a number rather
    /// than a hash, so nothing here is verified. Carried as observed rather than
    /// invented, and a deployment that wants real integrity has to establish
    /// what the client does with this first.
    pub md5: i64,
}

impl UrlEntry {
    pub fn new(kind: &str, url: &str) -> Self {
        Self {
            kind: kind.to_string(),
            url: url.to_string(),
            version: 1,
            size: 0,
            md5: 0,
        }
    }

    /// The 2010-2013 form: a kind, an address, a version and a size.
    ///
    /// A recorded session carries a `md5` alongside these (in
    /// `corpus/seam/captured-kv-pes2013.json`) and this does not, because the
    /// string `md5` is nowhere in a dump of the running 2013 client. The client
    /// cannot read a field it has no name for, so the digest was going nowhere.
    fn record(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text(URL_TYPE, &self.kind);
        r.set_text(URL, &self.url);
        r.set_num(URL_VERSION, self.version);
        r.set_num(URL_SIZE, self.size);
        r
    }

    /// The 2021 generation's form, which carries the kind and the address and
    /// nothing else.
    ///
    /// Observed: the recorded session's entries have exactly `type` and `url`, where
    /// the 2010-2013 form also carries a version, a size and a digest. Sending
    /// the older three to a 2021 client would be inventing fields nothing has
    /// been seen to read.
    fn record_2021(&self) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text(URL_TYPE, &self.kind);
        r.set_text(URL, &self.url);
        r
    }
}

/// The endpoint kinds a PES 2021 client looks for in the URL list.
///
/// The **kinds** are facts: the client indexes this list by them, so a
/// deployment that renames one has an endpoint the client never fetches. The
/// **paths** are this project's own, because it is the thing serving them; they
/// follow the shapes a recorded session uses because descriptive paths cost nothing.
///
/// `FLOW` and `LiveDataSetFlow` deliberately point at the same place, as
/// observed.
pub const PES2021_URL_KINDS: &[(&str, &str)] = &[
    ("EULA_PES", "/eula/pes"),
    ("EULA_MYCLUB", "/eula/myclub"),
    ("EULA_PRIVACY_POLICY", "/eula/privacy-policy"),
    ("AUTH_STEAM", "/auth/steam"),
    ("LiveDataSetFlow", "/livedata/LiveDataSetFlow"),
    ("LiveDataSetFlowOnMode", "/livedata/LiveDataSetFlowOnMode"),
    ("LiveDataSetFlowOffMode", "/livedata/LiveDataSetFlowOffMode"),
    (
        "LiveDataSetFlowExhibition",
        "/livedata/LiveDataSetFlowExhibition",
    ),
    ("LiveDataSetEditData", "/livedata/LiveDataSetEditData"),
    ("FLOW", "/livedata/LiveDataSetFlow"),
    ("AVATAR", "/avatar/service/AVATAR"),
    ("CMD_GET_AVATAR_HTTP", "/avatar/service/CMD_GET_AVATAR_HTTP"),
    ("GET_GAMERELAY", "/gamerelay"),
    (
        "GET_GAMERELAY_QUALITYCHECKLIST",
        "/gamerelay/qualitychecklist",
    ),
    ("GET_TURN_SERVER_LIST", "/ntl/turn/serverlist"),
    ("DMM_TOP", "/asset/dmm-top"),
    ("WEEKLY_INFO_BANNER", "/asset/weekly-info-banner"),
    // The ranking boards. Each kind is the `urltype` its command's request
    // class installs by default (observed, the constructors of
    // `CmdGetRankingOption` and its siblings in PES 2021, and the same strings
    // beside each command's name in PES 2017). PES 2017 has no clan board; a
    // kind a client does not look for is never fetched. See
    // `pes_service_gate::rankings`.
    ("RANK", "/ranking/RANK"),
    ("RANK_BYID", "/ranking/RANK_BYID"),
    ("DIVISION_RANK", "/ranking/DIVISION_RANK"),
    ("DIVISION_RANK_BYID", "/ranking/DIVISION_RANK_BYID"),
    ("CLAN_RANKING", "/ranking/CLAN_RANKING"),
    ("CLAN_RANKING_BYID", "/ranking/CLAN_RANKING_BYID"),
    // myClub's boards, both titles, and its weekly board, PES 2021 only.
    ("MYCLUB_RANKING", "/ranking/MYCLUB_RANKING"),
    ("MYCLUB_RANKING_BYID", "/ranking/MYCLUB_RANKING_BYID"),
    ("MYCLUB_WEEKLY_RANKING", "/ranking/MYCLUB_WEEKLY_RANKING"),
    (
        "MYCLUB_WEEKLY_RANKING_BYID",
        "/ranking/MYCLUB_WEEKLY_RANKING_BYID",
    ),
    // PES 2021's account services: the present box, the Konami ID API
    // (eFootball points and the account link, one kind for six commands), the
    // store link, the local relay list and the play data. See
    // `pes_service_gate::account_services`, which names the screen sending
    // each.
    ("RECV_MYCLUB_PRESENT", "/myclub/present/receive"),
    ("KONAMIID_API", "/konamiid/api"),
    ("STORELINK", "/store/link"),
    ("LOCAL_GAMERELAY", "/gamerelay/local"),
    ("PLAYDATA_MATCH", "/playdata/match"),
];

/// The endpoint kinds a PES 2010-2013 client looks for in the URL list.
///
/// The client carries its own table of kinds - forty-three of them, from
/// `PC_SPEC` through `TOPINFO` - and indexes the list it is sent by name, so a
/// kind it does not know is ignored and a kind it wants and cannot find is a
/// feature that does nothing. These four are the ones a working reference
/// server for this generation actually sends, and they are what the login path
/// needs: `KONAMIID` and `GAMEID_AUTH` are the register and authenticate
/// endpoints, `EULA_PES` is the terms document, and `PC_SPEC` is the
/// specification file the client fetches before it will go online.
///
/// The remaining kinds are left out rather than guessed at. A URL for a feature
/// this server does not implement sends the client to fetch a 404, which is a
/// worse failure than the feature being absent.
///
/// Of the four, a PES 2013 client reaching its login screen fetches exactly
/// two: `EULA_PES`, before it will show the terms, and `GAMEID_AUTH`, when the
/// player submits them. Measured by giving each kind its own port and watching
/// which ones were dialled. `PC_SPEC` and `KONAMIID` were never touched, so
/// what the client wants from them is still unknown - they are kept because
/// the list has to name them, not because anything here has seen them used.
///
/// The paths are this project's own. Only the kinds are facts.
pub const PES2013_URL_KINDS: &[(&str, &str)] = &[
    ("PC_SPEC", "/pes2013/pcspec.bin"),
    ("KONAMIID", "/pes2013/register"),
    ("GAMEID_AUTH", "/pes2013/gameid_auth"),
    ("EULA_PES", "/eula/pes"),
    // Fetched by the top-menu scene after the menu server's exchange, and not
    // optional: with no URL of these kinds the client fails the command itself
    // and shows "An unexpected problem has occurred while communicating with
    // the PES2013 server." (observed). The kinds are the client's own, from
    // its command table at 0x15e12b8: CMD_GET_TOPMENU_INFO fetches TOPMENU and
    // CMD_GET_NICKNAME_COMPE fetches NICKNAME.
    ("TOPMENU", "/pes2013/topmenu"),
    ("NICKNAME", "/pes2013/nickname"),
    // The Online Ranking's table. Not optional either: the ranking task reads
    // this kind's url with no null check before it sends CMD_GET_RANKING,
    // and the network library fetches it and answers that command itself.
    // See `crate::match_records::ranking_document_2013`.
    ("RANK", crate::match_records::RANKING_HTTP_PATH),
    // Master League's HTTP commands, each by its own urltype (the client's
    // command table at 0x15e12b8), answered from the lobby's clubs. See
    // `crate::pes2013_ml::http_document`.
    ("ML_RANKING", "/pes2013/ml/ranking"),
    ("ML_POPULARRANKING", "/pes2013/ml/popularranking"),
    ("ML_PRICERANKING", "/pes2013/ml/priceranking"),
    ("ML_GAINRANKING", "/pes2013/ml/gainranking"),
    ("ML_GAMEPLAYERHISTORY", "/pes2013/ml/gameplayerhistory"),
    ("ML_RIVAL_RANK", "/pes2013/ml/rivalrank"),
    // Never fetched by the PC client (no code names either command); served
    // for one that does. See `crate::pes2013_division`.
    ("ML_DIVISIONRANKING", "/pes2013/ml/divisionranking"),
    (
        "ML_DIVISIONRANKING_BYID",
        "/pes2013/ml/divisionranking_byid",
    ),
    // A community's versus results (CMD_GET_COMMU_MEMBERSRESULTSLIST_VS and
    // CMD_GET_COMMU_MEMBERSRESULTS_VS). See `crate::pes2013_commu_stats`.
    ("COMMU_STATS", "/pes2013/commu/stats"),
    // The players this one has played (CMD_GET_WIDGET_PLAYEDUSERLIST), which
    // the session overlay fetches first. See `crate::pes2013_commu_stats`.
    ("WIDGET", "/pes2013/widget"),
];

/// Every 2010-2013 endpoint, rooted at one base address.
///
/// `base` is where this deployment serves its own HTTP side, without a trailing
/// slash. An empty list is not an option here: the client answers a URL list it
/// cannot use with `ERR_CLIENT_SVRFORMAT` and stops, which is how it reports
/// having reached a server that does not have what it came for.
pub fn pes2013_urls(base: &str) -> Vec<UrlEntry> {
    // The two Sign Player kinds are PES 2013's alone: the older titles' lists
    // are cut from [`common_2010_2013_urls`], PES 2011's holds at most 23
    // entries, and PES 2012 gets the file from its own lobby command.
    let base = base.trim_end_matches('/');
    let mut urls = common_2010_2013_urls(base);
    urls.push(UrlEntry::new(
        "ML_MARKET_PLAYER_PARAM",
        &format!("{base}{}", crate::ml_player_params::PATH_2013),
    ));
    urls.push(UrlEntry::new(
        "ML_MARKET_PLAYER_PARAM_SIZE",
        &format!("{base}{}playerparamsize", crate::pes2013_ml::HTTP_PREFIX),
    ));
    urls
}

/// PES 2014's URL list: PES 2013's kinds (the client's kind table holds the
/// same names, READ), with the kinds its HTTP commands fetch pointed at
/// the documents `crate::pes2014_http` and the asset service serve in the
/// shape its decoders read.
///
/// READ: the kinds are the defaults of the HTTP commands' request classes
/// (`RANK`, `RANK_BYID`, `ML_RANKING`, `ML_RANKING_BYID`, `ML_RANKING_PLAYER`,
/// `ML_MARKET_PLAYER_PARAM_SIZE`, `AVATAR`, `FLOW`) and `ML_MARKET_PLAYER_PARAM`,
/// the player parameter file the Sign Player scene downloads. The paths are this
/// project's own. PES 2013's `RANK` and `ML_RANKING` documents are text, which
/// 2014's JSON decoders do not read, so they are replaced, not kept.
pub fn pes2014_urls(base: &str) -> Vec<UrlEntry> {
    let base = base.trim_end_matches('/');
    let own: [(&str, &str); 9] = [
        ("RANK", crate::pes2014_http::RANK_PATH),
        ("RANK_BYID", crate::pes2014_http::RANK_BYID_PATH),
        ("ML_RANKING", crate::pes2014_http::ML_RANKING_PATH),
        ("ML_RANKING_BYID", crate::pes2014_http::ML_RANKING_BYID_PATH),
        (
            "ML_RANKING_PLAYER",
            crate::pes2014_http::ML_RANKING_PLAYER_PATH,
        ),
        (
            "ML_MARKET_PLAYER_PARAM_SIZE",
            crate::pes2014_http::ML_PLAYERPARAMSIZE_PATH,
        ),
        ("ML_MARKET_PLAYER_PARAM", crate::ml_player_params::PATH_2014),
        ("AVATAR", "/pes2014/avatar"),
        ("FLOW", "/pes2014/flow"),
    ];
    let mut urls: Vec<UrlEntry> = common_2010_2013_urls(base)
        .into_iter()
        .filter(|u| !own.iter().any(|(kind, _)| *kind == u.kind.as_str()))
        .collect();
    urls.extend(
        own.iter()
            .map(|(kind, path)| UrlEntry::new(kind, &format!("{base}{path}"))),
    );
    urls
}

/// Where PES 2015's and PES 2016's terms documents live. The asset service
/// answers a request under it as the game's own (plain text, NUL-terminated):
/// OBSERVED, the client shows an HTML document with its tags as literal text,
/// and its user agent is not PES 2017's, so the user agent cannot tell it from
/// the overlay browser.
pub const PES2015_EULA_PREFIX: &str = "/pes2015";

/// PES 2015's and PES 2016's URL list.
///
/// READ: both images hold PES 2017's URL kinds (`AUTH_STEAM`, the
/// `STEAM_STORE_*` kinds, `DIVISION_RANK`, `MYCLUB_RANKING`, `FLOW`, `EULA_*`;
/// `corpus/pes2015/reference/url-kinds.txt`) together with PES 2014's older
/// ones (`PC_SPEC`, `TOPMENU`, `NICKNAME`, `GAMEID_AUTH`, `ML_*`). So the list
/// is PES 2017's, under PES 2017's prefix so the asset service answers in
/// PES 2017's JSON, plus every older kind it lacks, from PES 2014's.
/// OBSERVED: with PES 2014's list alone a PES 2015 client accepts the terms,
/// opens the account connection, sends only heartbeats and stays on
/// "Establishing communications"; adding `AUTH_STEAM` at
/// `{base}/pes2017/auth/steam` fixed it. The terms kinds are CHOSEN under
/// [`PES2015_EULA_PREFIX`] for the plain-text reply.
pub fn pes2015_urls(base: &str) -> Vec<UrlEntry> {
    urls_with_own_boards(base, PES2015_EULA_PREFIX)
}

/// PES 2016's URL list: PES 2015's, with its player boards under
/// [`PES2016_URL_PREFIX`].
pub fn pes2016_urls(base: &str) -> Vec<UrlEntry> {
    urls_with_own_boards(base, PES2016_URL_PREFIX)
}

/// PES 2016's own prefix, used for its ranking boards only. The terms
/// documents of both titles stay under [`PES2015_EULA_PREFIX`].
pub const PES2016_URL_PREFIX: &str = "/pes2016";

/// Every ranking-board kind (players, divisions, clans and myClub). Each is
/// scoped to the title whose prefix its url carries, so a board lists the
/// asking title's players and clans only. Under PES 2017's prefix a PES 2015
/// or PES 2016 client was shown PES 2017's players and clans, which are none
/// of its own (CHOSEN: one prefix per title, as for PES 2018).
const PLAYER_BOARD_KINDS: [&str; 10] = [
    "RANK",
    "RANK_BYID",
    "DIVISION_RANK",
    "DIVISION_RANK_BYID",
    "CLAN_RANKING",
    "CLAN_RANKING_BYID",
    "MYCLUB_RANKING",
    "MYCLUB_RANKING_BYID",
    "MYCLUB_WEEKLY_RANKING",
    "MYCLUB_WEEKLY_RANKING_BYID",
];

fn urls_with_own_boards(base: &str, board_prefix: &str) -> Vec<UrlEntry> {
    let trimmed = base.trim_end_matches('/');
    let mut urls = generation_urls(base, PES2017_URL_PREFIX);
    for url in &mut urls {
        if PLAYER_BOARD_KINDS.contains(&url.kind.as_str()) {
            let path = url
                .url
                .strip_prefix(&format!("{trimmed}{PES2017_URL_PREFIX}"))
                .unwrap_or(&url.url)
                .to_string();
            url.url = format!("{trimmed}{board_prefix}{path}");
        }
    }
    for url in &mut urls {
        if url.kind.starts_with("EULA") {
            let path = url
                .url
                .strip_prefix(&format!("{trimmed}{PES2017_URL_PREFIX}"))
                .unwrap_or(&url.url)
                .to_string();
            url.url = format!("{trimmed}{PES2015_EULA_PREFIX}{path}");
        }
    }
    for older in pes2014_urls(base) {
        if !urls.iter().any(|u| u.kind == older.kind) {
            urls.push(older);
        }
    }
    urls
}

/// [`PES2013_URL_KINDS`] rooted at `base`, which the 2010 to 2012 lists start from.
fn common_2010_2013_urls(base: &str) -> Vec<UrlEntry> {
    PES2013_URL_KINDS
        .iter()
        .map(|(kind, path)| UrlEntry::new(kind, &format!("{base}{path}")))
        .collect()
}

/// PES 2010's URL list: the kinds its own enumeration has (READ, enum 0x35:
/// `RANK`, `RANK_WEEK`, `PC_SPEC`, `DOWNLOAD`, `DOWNLOAD_DESC`, `KONAMIID`,
/// `KONAMIID_ALTER`, `GAMEID_AUTH`, `VIDEO`, `EULA_PES`, `EULA_KONAMI`,
/// `COMMU_MEMBERS_VS`, `COMMU_TEAM_VS`, `HTTP_TEST`, `ADFILE`, `PATCH_DL`),
/// with the ranking tables served by [`crate::match_records::ranking_document_2010`].
///
/// The reader (`ulist[i]`, 0x72c6e0, READ) keeps entry `i`'s url by position
/// but stores its kind only for `i` from 1 to 23, so the first entry's kind
/// stays 0, which is `RANK`: whatever the list puts first is the ranking url.
/// PES 2013's list put `PC_SPEC` there, and Overall Rankings posted the PC
/// specification and nothing else, then showed "Not registered." (OBSERVED).
/// So `RANK` leads, and the kinds this client's enumeration lacks
/// (`TOPMENU`, `NICKNAME`, `ML_*`) are left out.
pub fn pes2010_urls(base: &str) -> Vec<UrlEntry> {
    let base = base.trim_end_matches('/');
    let ranking = format!("{base}{}", crate::match_records::RANKING_HTTP_PATH_2010);
    let mut urls = vec![UrlEntry::new("RANK", &ranking)];
    urls.extend(common_2010_2013_urls(base).into_iter().filter(|u| {
        matches!(
            u.kind.as_str(),
            "PC_SPEC" | "KONAMIID" | "GAMEID_AUTH" | "EULA_PES"
        )
    }));
    urls.push(UrlEntry::new("RANK_WEEK", &ranking));
    urls
}

/// PES 2011's URL list: its own ranking first, then [`pes2013_urls`].
///
/// The reader of `ulist[i]` (READ, `pes2011.exe` 0x513e50) stores a kind only
/// for `i` from 1 to 23 into a table zeroed beforehand (0x50d0d0), so entry 0
/// is always kind 0, `RANK`, whatever its type says: every ranking screen but
/// Last Week's fetches entry 0's url (OBSERVED, as a placeholder `RANK_WEEK`
/// that nothing served, "No Data"). A list that starts with another kind
/// loses it: with `PC_SPEC` first the client's later lookup of that kind
/// (0x50d0f0, kind 2) found nothing and read a null url at 0x5a5880, which
/// ended the process (OBSERVED). At most 23 entries are kept (READ).
pub fn pes2011_urls(base: &str) -> Vec<UrlEntry> {
    let base = base.trim_end_matches('/');
    let ranking = format!("{base}{}", crate::match_records::RANKING_HTTP_PATH_2011);
    let mut urls = vec![UrlEntry::new("RANK", &ranking)];
    urls.extend(
        common_2010_2013_urls(base)
            .into_iter()
            .filter(|u| u.kind != "RANK"),
    );
    urls.push(UrlEntry::new("RANK_WEEK", &ranking));
    urls
}

/// The kinds PES 2012's own enumeration has (READ, the table at 0x15248c8 in a
/// dump; the type text of each `ulist[i]` is looked up in it and an unknown one
/// falls to a default slot instead of being ignored).
const PES2012_KINDS: &[&str] = &[
    "RANK",
    "RANK_WEEK",
    "PC_SPEC",
    "DOWNLOAD",
    "DOWNLOAD_DESC",
    "KONAMIID",
    "KONAMIID_ALTER",
    "GAMEID_AUTH",
    "VIDEO",
    "EULA_PES",
    "COMMU_MEMBERS_VS",
    "COMMU_TEAM_VS",
    "HTTP_TEST",
    "ADFILE",
    "PATCH_DL",
    "BANNER",
    "CUP",
    "COMPE_DIGEST_UL",
    "COMPE_DIGEST_DL",
    "RECORD",
    "P2PMATCH",
    "ML_GAMEPLAYERHISTORY",
    "ML_PRICERANKING",
    "ML_POPULARRANKING",
    "ML_GAINRANKING",
    "ML_DIVISIONRANKING",
    "ML_DIVISIONRANKING_BYID",
    "ML_RANKING",
    "ML_RANKING_BYID",
    "RSS",
    "COMMU_VERSUS_RANKING",
    "TOPMENU",
    "DOWNLOAD_ANNOUNCE",
    "ML_MARKET_PLAYER_PARAM",
    "FB_STATS",
    "FB_AUTH",
    "VERSUS_RANK_CNT_MATCH",
    "VERSUS_RANK_CNT_WIN",
    "VERSUS_RANK_CNT_LOSE",
    "VERSUS_RANK_CNT_DRAW",
];

/// PES 2012's URL list: [`pes2013_urls`] cut to the kinds PES 2012's
/// enumeration has, with `TOPMENU` pointing at its own five-division document
/// ([`crate::pes2013_division::top_menu_document_2012`]).
pub fn pes2012_urls(base: &str) -> Vec<UrlEntry> {
    let base = base.trim_end_matches('/');
    let mut urls = common_2010_2013_urls(base);
    // `RANK_WEEK` is added at the end: Last Week's Rankings asked for nothing
    // without it (OBSERVED), the way PES 2011's looks that kind up (READ there).
    // RANK first: PES 2010's and 2011's readers lose the first entry's kind
    // and PES 2012's reader was not read for that, so the kind whose index is 0
    // leads, where a lost kind costs nothing (CHOSEN).
    urls.sort_by_key(|u| u.kind != "RANK");
    urls.into_iter()
        .filter(|u| PES2012_KINDS.contains(&u.kind.as_str()))
        .map(|u| {
            // PES 2012's Master League replies differ from PES 2013's, so they
            // are served from a path of their own. See
            // `crate::pes2013_ml::HTTP_PREFIX_2012`.
            if u.kind.starts_with("ML_") {
                return UrlEntry::new(
                    &u.kind,
                    &u.url.replace(
                        crate::pes2013_ml::HTTP_PREFIX,
                        crate::pes2013_ml::HTTP_PREFIX_2012,
                    ),
                );
            }
            if u.kind == "RANK" {
                UrlEntry::new(
                    "RANK",
                    &format!("{base}{}", crate::match_records::RANKING_HTTP_PATH_2012),
                )
            } else if u.kind == "TOPMENU" {
                UrlEntry::new(
                    "TOPMENU",
                    &format!("{base}{}", crate::pes2013_division::TOP_MENU_PATH_2012),
                )
            } else {
                u
            }
        })
        .chain(std::iter::once(UrlEntry::new(
            "ML_RANKING_BYID",
            &format!("{base}{}ranking_byid", crate::pes2013_ml::HTTP_PREFIX_2012),
        )))
        // The Master League player parameter file the Sign Player screen
        // downloads. See `crate::ml_player_params`.
        .chain(std::iter::once(UrlEntry::new(
            "ML_MARKET_PLAYER_PARAM",
            &format!("{base}{}", crate::ml_player_params::PATH_2012),
        )))
        .chain(std::iter::once(UrlEntry::new(
            "RANK_WEEK",
            &format!("{base}{}", crate::match_records::RANKING_HTTP_PATH_2012),
        )))
        .collect()
}

/// Every 2021 endpoint, rooted at one base address.
///
/// `base` is where this deployment serves its own HTTP side, without a trailing
/// slash: `http://10.0.0.5:5000`.
pub fn pes2021_urls(base: &str) -> Vec<UrlEntry> {
    let base = base.trim_end_matches('/');
    PES2021_URL_KINDS
        .iter()
        .map(|(kind, path)| UrlEntry::new(kind, &format!("{base}{path}")))
        .collect()
}

/// Every 2021-generation endpoint, rooted at one base and marked for one game.
///
/// **The paths are this project's own**, and giving each game its own prefix is
/// what lets the HTTP side know which game is asking. It has to: PES 2017 and
/// PES 2021 share this generation's wire format and its endpoint kinds, but not
/// the shape of the HTTP replies, and the requests the game makes to these
/// endpoints carry no user agent, no `Host` and no version - observed on the
/// wire, see `docs/pes2017-terms.md`. The URL list is the last point at which
/// the server and the client agree on who the client is, so the answer is
/// carried in the URL from here on.
///
/// `prefix` is empty for the generation's default, so a PES 2021 deployment
/// keeps the paths a recorded session used.
pub fn generation_urls(base: &str, prefix: &str) -> Vec<UrlEntry> {
    let base = base.trim_end_matches('/');
    let extra: &[(&str, &str)] =
        if [PES2017_URL_PREFIX, PES2018_URL_PREFIX, PES2019_URL_PREFIX].contains(&prefix) {
            PES2017_EXTRA_URL_KINDS
        } else {
            &[]
        };
    let banner: &[(&str, &str)] = if [PES2019_URL_PREFIX, PES2020_URL_PREFIX].contains(&prefix) {
        PES2019_BANNER_URL_KINDS
    } else {
        &[]
    };
    PES2021_URL_KINDS
        .iter()
        .chain(extra)
        .chain(banner)
        .map(|(kind, path)| UrlEntry::new(kind, &format!("{base}{prefix}{path}")))
        .collect()
}

/// The kinds PES 2017's, PES 2018's and PES 2019's clients look up beyond
/// [`PES2021_URL_KINDS`].
///
/// `ADFILE` (READ): the competition scene's ad download (PES 2017 `0x3569943`,
/// started from `0x3555bce`; PES 2018 `0x140f1cfe0`; PES 2019 `0x1492fda90`)
/// takes the URL list entry of that kind, appends `?fname=<name>` and
/// measures the entry's text with no null check; the lookup returns null for
/// a kind the list lacks. A PES 2017 list without it made the client read
/// address 0 and exit (OBSERVED, a page fault
/// at `0x35699f3` right after `CMD_SET_COMPLG_TEAM` was answered). The client
/// treats a failed download as the end of the job (READ, `0x3569874` cleans up
/// on a negative status), so the path is answered `404`: this server holds no
/// ad files.
pub const PES2017_EXTRA_URL_KINDS: &[(&str, &str)] = &[("ADFILE", "/asset/adfile")];

/// The kind PES 2019's agent market looks up for its banner pictures.
///
/// READ: `MYCLUB_AGENT_BANNER` is entry 50 of the 81-entry URL kind table
/// built at start-up (`0x143181460`, PES 2019); PES 2021 has the same kind
/// first in its own table. PES 2019's market agent decoder (`0x14fe4ad67`)
/// stores a flat `banner_file_name` per agent. INFERRED: the market screen
/// resolves the banner through this kind like ADFILE, with no null check, so a
/// list without it ends the client (OBSERVED: the client exits about half a
/// second after the agent list reply, on a non-main thread, with an access
/// violation). The path answers `404` (no banner is held); a failed download
/// is a normal outcome for the client's job.
pub const PES2019_BANNER_URL_KINDS: &[(&str, &str)] =
    &[("MYCLUB_AGENT_BANNER", "/asset/agent-banner")];

/// Where PES 2017's endpoints live, so its replies can be told from PES 2021's.
pub const PES2017_URL_PREFIX: &str = "/pes2017";

/// PES 2018's: PES 2017's dialect (JSON HTTP replies), under its own prefix so
/// the HTTP boards are scoped to PES 2018's players.
pub const PES2018_URL_PREFIX: &str = "/pes2018";

/// PES 2019's: the older-generation treatment with MessagePack HTTP replies.
pub const PES2019_URL_PREFIX: &str = "/pes2019";

/// PES 2020's: as PES 2019's. Its HTTP replies are MessagePack as PES 2021's
/// are, but it must not be offered PES 2021's live-data package: sharing PES
/// 2021's paths, it was, and started downloading PES 2021's player data
/// (OBSERVED 2026-10-21, the game stopped before the download finished).
pub const PES2020_URL_PREFIX: &str = "/pes2020";

/// The client's own announcement list, shared and updatable without a
/// restart. See [`crate::live::Live`].
pub type InformationFeed = Live<Vec<InformationItem>>;

/// Everything the gate answers apart from the server list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GateInfo {
    pub versions: Versions,
    /// What `CMD_GET_EULA` answers with. The recorded session carries `"1"`, which reads
    /// as a revision marker rather than as the agreement text, so this is a short
    /// string and not a document.
    pub eula: Eula,
    /// Read fresh on every `CMD_GET_INFORMATIONLIST`, so an operator's edit
    /// through the web panel reaches the next client that asks without a
    /// restart. See [`InformationFeed`].
    pub information: InformationFeed,
    pub urls: Vec<UrlEntry>,
}

/// The licence agreement marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Eula(pub String);

impl Default for Eula {
    fn default() -> Self {
        Self("1".into())
    }
}

impl GateInfo {
    pub fn with_information(mut self, items: Vec<InformationItem>) -> Self {
        self.information = InformationFeed::new(items);
        self
    }

    /// Share a live feed instead of a fixed list, so an edit through the web
    /// panel is visible to the next request without rebuilding this profile.
    pub fn with_information_feed(mut self, feed: InformationFeed) -> Self {
        self.information = feed;
        self
    }

    pub fn with_urls(mut self, urls: Vec<UrlEntry>) -> Self {
        self.urls = urls;
        self
    }

    pub fn with_versions(mut self, versions: Versions) -> Self {
        self.versions = versions;
        self
    }

    /// `CMD_GET_SVRVERSION`.
    ///
    /// `request` is the client's own query, which carries the build it is
    /// running. Those values are echoed back when present, because that is what
    /// a recorded session does - the capture this profile's defaults come from
    /// answered a 1.07.02 client with 1.07.02 - and because telling a client
    /// its server is newer than itself is how it decides it is out of date.
    /// PES 2017 reports `1.04.01` and data pack `3.00`, and was being handed
    /// PES 2021's `1.07.02` and `7.00` on the same listener.
    ///
    /// The configured values remain the answer for a client that names no
    /// build, which is every pre-2021 title.
    pub fn write_versions(&self, request: &KvMessage, reply: &mut KvMessage) {
        let patch = request.text(PATCH_VERSION).unwrap_or(&self.versions.patch);
        let dlc = request.text(DLC_VERSION).unwrap_or(&self.versions.dlc);
        // The client's own live data version is what its Live Update offer is
        // compared against, so an operator reading why a package was or was
        // not taken needs it.
        if let Some(theirs) = request.text(LIVEDATA_VERSION) {
            tracing::info!(
                livedata_version = theirs,
                patch,
                dlc,
                "client versions reported"
            );
        }
        reply.set_text(VERSION, patch);
        reply.set_text(PATCH_VERSION, patch);
        reply.set_text(DLC_VERSION, dlc);
        reply.set_text(EULA_VERSION, &self.versions.eula);
        if let Some(extra) = &self.versions.extended {
            reply.set_text(LIVEDATA_VERSION, &extra.livedata);
            reply.set_text(EULA_MYCLUB_VERSION, &extra.eula_myclub);
            reply.set_text(EULA_PRIVACY_POLICY_VERSION, &extra.eula_privacy_policy);
            reply.set_text(EULA_PRIVACY_NOTICE_VERSION, &extra.eula_privacy_notice);
            reply.set_text(
                EULA_PP_CALIFORNIA_VERSION,
                &extra.eula_privacy_policy_california,
            );
            reply.set_text(EULA_PP_JAPAN_VERSION, &extra.eula_privacy_policy_japan);
        }
    }

    /// `CMD_GET_EULA`.
    pub fn write_eula(&self, reply: &mut KvMessage) {
        reply.set_text(EULA, &self.eula.0);
    }

    /// `CMD_GET_SVRTIME`. Unix seconds, as the recorded session carries them.
    pub fn write_time(&self, reply: &mut KvMessage, now: u32) {
        reply.set_num(DATE, i64::from(now));
    }

    /// `CMD_GET_INFORMATIONLIST`, in the indexed spelling the 2013 client reads.
    ///
    /// **Read from the client's own literals**, in a dump of the running
    /// process. It knows `ilist[` and never a bare `ilist`, and beside that
    /// literal sit five fused suffixes - `].info_id`, `].mes_subject`,
    /// `].mes_body`, `].important`, `].date` - which are the five fields it
    /// reads and the only five. `present` appears nowhere in the image, so the
    /// sixth field this project used to send was addressed to nobody.
    ///
    /// A recorded session carries `ilist=[{...}]` here (in
    /// `corpus/seam/captured-kv-pes2013.json`). That is what that server chose,
    /// not what this client parses, and the two disagree. Nothing exposes the
    /// disagreement on screen, because an unread list and an empty list render
    /// the same.
    ///
    /// The count is written even when the list is empty, for the same reason the
    /// server list writes its own: a client that reads a count before looping
    /// wants to read zero, not to find the field missing.
    pub fn write_information(&self, reply: &mut KvMessage) {
        let information = self.information.snapshot();
        reply.set_num(INFO_NUM, information.len() as i64);
        // A list of records; see `write_block_list` in menu.rs for why a
        // `name[i].field=` key is never an option in this era.
        let entries = information
            .iter()
            .map(|item| {
                let mut entry = KvMessage::new();
                entry.set_num(INFO_ID, item.id);
                entry.set_num(DATE, item.date);
                entry.set_text(INFO_SUBJECT, &item.subject);
                entry.set_text(INFO_BODY, &item.body);
                entry.set_text(INFO_IMPORTANT, flag(item.important));
                entry
            })
            .collect();
        reply.set_list(INFO_LIST, entries);
    }

    /// `CMD_GET_INFORMATIONLIST` for the 2021 generation, which has not been
    /// read or captured.
    ///
    /// The nested form, which is what this project sent to every title before
    /// the 2013 client was read. No capture of this generation carries the
    /// command, and its own executable has not been dumped, so this keeps the
    /// shape rather than assuming 2013's answer transfers.
    pub fn write_information_2021(&self, reply: &mut KvMessage) {
        let information = self.information.snapshot();
        reply.set_num(INFO_NUM, information.len() as i64);
        reply.set_list(
            INFO_LIST,
            information.iter().map(InformationItem::record).collect(),
        );
    }

    /// `CMD_GET_URLLIST`.
    pub fn write_urls(&self, reply: &mut KvMessage) {
        reply.set_num(URL_NUM, self.urls.len() as i64);
        reply.set_list(URL_LIST, self.urls.iter().map(UrlEntry::record).collect());
    }

    /// `CMD_GET_URLLIST`, in the 2021 generation's shorter record form.
    pub fn write_urls_2021(&self, reply: &mut KvMessage) {
        reply.set_num(URL_NUM, self.urls.len() as i64);
        reply.set_list(
            URL_LIST,
            self.urls.iter().map(UrlEntry::record_2021).collect(),
        );
    }
}

#[cfg(test)]
mod pes2017_ad_file_url {
    use super::*;

    /// READ: PES 2017 reads the ad file url without a null check.
    #[test]
    fn only_pes2017_to_pes2019_are_told_the_ad_file_url() {
        let find = |urls: Vec<UrlEntry>| urls.into_iter().find(|u| u.kind == "ADFILE");
        for prefix in [PES2017_URL_PREFIX, PES2018_URL_PREFIX, PES2019_URL_PREFIX] {
            let entry = find(generation_urls("http://h:80", prefix)).unwrap();
            assert_eq!(entry.url, format!("http://h:80{prefix}/asset/adfile"));
        }
        // READ: PES 2015 and PES 2016 run the same ad download (`0xcc0099` in
        // PES 2016) on a lookup that returns null for a missing kind.
        assert!(find(pes2015_urls("http://h:80")).is_some());
        assert!(find(pes2016_urls("http://h:80")).is_some());
        assert!(find(generation_urls("http://h:80", "")).is_none());
        assert!(find(generation_urls("http://h:80", PES2020_URL_PREFIX)).is_none());
    }
}

#[cfg(test)]
mod pes2019_banner_url {
    use super::*;

    #[test]
    fn pes2019_and_pes2020_are_told_the_agent_banner_url() {
        let find = |urls: Vec<UrlEntry>| urls.into_iter().find(|u| u.kind == "MYCLUB_AGENT_BANNER");
        for prefix in [PES2019_URL_PREFIX, PES2020_URL_PREFIX] {
            let entry = find(generation_urls("http://h:80", prefix)).unwrap();
            assert_eq!(entry.url, format!("http://h:80{prefix}/asset/agent-banner"));
        }
        assert!(find(generation_urls("http://h:80", PES2017_URL_PREFIX)).is_none());
        assert!(find(generation_urls("http://h:80", "")).is_none());
    }
}

#[cfg(test)]
mod pes2015_board_urls {
    use super::*;

    fn url_of(urls: &[UrlEntry], kind: &str) -> String {
        urls.iter()
            .find(|u| u.kind == kind)
            .unwrap_or_else(|| panic!("{kind} missing"))
            .url
            .clone()
    }

    #[test]
    fn each_title_has_its_own_player_board_prefix() {
        let fifteen = pes2015_urls("http://h:80");
        let sixteen = pes2016_urls("http://h:80");
        for kind in PLAYER_BOARD_KINDS {
            assert_eq!(
                url_of(&fifteen, kind),
                format!("http://h:80/pes2015/ranking/{kind}")
            );
            assert_eq!(
                url_of(&sixteen, kind),
                format!("http://h:80/pes2016/ranking/{kind}")
            );
        }
        assert_eq!(
            url_of(&fifteen, "CLAN_RANKING_BYID"),
            "http://h:80/pes2015/ranking/CLAN_RANKING_BYID"
        );
        assert_eq!(
            url_of(&sixteen, "MYCLUB_WEEKLY_RANKING"),
            "http://h:80/pes2016/ranking/MYCLUB_WEEKLY_RANKING"
        );
        // The terms stay under the shared plain-text prefix, the sign-in
        // (which keeps no per-title state) under PES 2017's.
        assert!(url_of(&sixteen, "EULA_PES").contains("/pes2015/"));
        assert!(url_of(&sixteen, "AUTH_STEAM").contains("/pes2017/"));
    }
}
