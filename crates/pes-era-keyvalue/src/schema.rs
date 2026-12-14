//! The command vocabulary a client's own binary defines, and the last-resort
//! answer built from it.
//!
//! PES 2017 and PES 2021 carry a generated encoder and decoder per command, and
//! `tools/pes2017-command-schema.py` / `tools/pes2021-command-schema.py` read
//! every one of them out of the executable into
//! `corpus/<title>/reference/command-schema.txt`: the fields each request sends
//! and the fields each reply is read for (observed, from the client's code).
//!
//! The decoders are map readers. Each key present is compared against the
//! field names and stored; a key that is absent leaves the field at its
//! default (observed for PES 2021, `CmdWatchMatchingResult::decode` in
//! `docs/pes2021-matching-sequence.md`). So a reply carrying `result` alone is
//! one every decoder accepts. What the client then does with defaulted fields
//! is a separate question, answered per command by the handlers ahead of this
//! one; this handler exists so that a command nobody has implemented yet is
//! acknowledged rather than refused, because a refusal always ends the flow in
//! an error dialog (`C_<hash>_0096`) and an acknowledgement often does not.
//!
//! It answers only commands the title's schema lists and that travel over the
//! TCP envelope. The HTTP ones (`urltype` in their request) belong to the
//! asset service, and a name the binary does not know is still refused, since
//! answering it would hide a client sending something unexpected.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, OnceLock};

use pes_proto::{KvMessage, Title};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::service::{ContextHandler, Fidelity};

/// One command as the client's binary defines it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandSchema {
    /// Field names the request carries, in the encoder's order.
    pub sends: Vec<String>,
    /// Field names the reply is read for, with the decoder's type where the
    /// extractor recovered one (`text`, `number`, `record`).
    pub reads: Vec<(String, Option<String>)>,
}

impl CommandSchema {
    /// Whether the command goes over HTTP rather than the TCP envelope. The
    /// HTTP encoders build a query string, and every one of them carries
    /// `urltype` (observed in both schemas).
    pub fn is_http(&self) -> bool {
        self.sends
            .iter()
            .any(|f| f.trim_end_matches('=') == "urltype")
    }

    /// Whether the reply is read for `result` and nothing else of substance.
    pub fn reads_result_only(&self) -> bool {
        self.reads
            .iter()
            .all(|(name, _)| matches!(name.as_str(), "msgid" | "rqid" | "result"))
    }
}

/// Parse a `command-schema.txt`: a command name on its own line, then indented
/// `sends:` and `reads:` lines of comma-separated fields, each read field
/// optionally `name:type`.
pub fn parse(text: &str) -> BTreeMap<String, CommandSchema> {
    let mut out = BTreeMap::new();
    let mut current: Option<(String, CommandSchema)> = None;
    for line in text.lines() {
        if line.starts_with("CMD_") {
            if let Some((name, schema)) = current.take() {
                out.insert(name, schema);
            }
            current = Some((line.trim().to_string(), CommandSchema::default()));
            continue;
        }
        let Some((_, schema)) = current.as_mut() else {
            continue;
        };
        let line = line.trim();
        let fields = |rest: &str| -> Vec<String> {
            rest.split(',')
                .map(|f| f.trim().to_string())
                .filter(|f| !f.is_empty())
                .collect()
        };
        if let Some(rest) = line.strip_prefix("sends:") {
            schema.sends = fields(rest);
        } else if let Some(rest) = line.strip_prefix("reads:") {
            schema.reads = fields(rest)
                .into_iter()
                .map(|f| match f.split_once(':') {
                    Some((name, ty)) => (name.to_string(), Some(ty.to_string())),
                    None => (f, None),
                })
                .collect();
        }
    }
    if let Some((name, schema)) = current {
        out.insert(name, schema);
    }
    out
}

const PES2021: &str = include_str!("../../../corpus/pes2021/reference/command-schema.txt");
const PES2017: &str = include_str!("../../../corpus/pes2017/reference/command-schema.txt");
const PES2018: &str = include_str!("../../../corpus/pes2018/reference/command-schema.txt");
const PES2019: &str = include_str!("../../../corpus/pes2019/reference/command-schema.txt");
const PES2014: &str = include_str!("../../../corpus/pes2014/reference/command-schema.txt");
const PES2015: &str = include_str!("../../../corpus/pes2015/reference/command-schema.txt");
const PES2016: &str = include_str!("../../../corpus/pes2016/reference/command-schema.txt");
const PES2014_NAMES: &str = include_str!("../../../corpus/pes2014/reference/command-names.txt");
const PES2020: &str = include_str!("../../../corpus/pes2020/reference/command-schema.txt");

/// The schema read out of a title's binary, or `None` for a title none has
/// been read out of.
pub fn for_title(title: Title) -> Option<&'static BTreeMap<String, CommandSchema>> {
    static S2021: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    static S2017: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    static S2018: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    static S2019: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    static S2020: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    static S2014: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    static S2015: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    static S2016: OnceLock<BTreeMap<String, CommandSchema>> = OnceLock::new();
    match title {
        Title::Pes2015 => Some(S2015.get_or_init(|| parse(PES2015))),
        Title::Pes2016 => Some(S2016.get_or_init(|| parse(PES2016))),
        Title::Pes2021 => Some(S2021.get_or_init(|| parse(PES2021))),
        Title::Pes2017 => Some(S2017.get_or_init(|| parse(PES2017))),
        Title::Pes2018 => Some(S2018.get_or_init(|| parse(PES2018))),
        Title::Pes2019 => Some(S2019.get_or_init(|| parse(PES2019))),
        Title::Pes2020 => Some(S2020.get_or_init(|| parse(PES2020))),
        Title::Pes2014 => Some(S2014.get_or_init(|| parse(PES2014))),
        _ => None,
    }
}

/// PES 2018 server commands whose request and reply classes the schema
/// extractor could not resolve (`docs/pes2018-bringup.md`), so the schema
/// lists no fields for them. Each is acknowledged with `NOERR` and nothing
/// else, the schema handler's rule for a command nobody implements. READ
/// (2018 image, `docs/pes2018-reply-audit.md`): the three myClub commands
/// have a name in the command catalog and no code reference, so the client
/// neither sends nor decodes them. The three Konami ID commands are issued by
/// the Online Settings script as `KONAMIID_API` HTTP requests, not on the
/// gate, and `pes-service-gate` answers them; an answer here is never asked.
pub const PES2018_UNREAD: &[&str] = &[
    "CMD_DELETE_MYCLUB_STAFF",
    "CMD_GET_MYCLUB_FEATURED_AUCTION_SCOUT",
    "CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST",
    "CMD_LOGIN_KONAMIID",
    "CMD_SET_KONAMIID_CREATE",
    "CMD_SET_KONAMIID_PASSWORD_REMINDER",
];

/// PES 2019 server commands the schema extractor did not resolve
/// (`docs/pes2019-bringup.md`), answered with `NOERR` alone like
/// [`PES2018_UNREAD`]. SEAM: their reply fields are unread.
/// `CMD_GET_AGING_REVISION` has a name in the image and no class at all;
/// `CMD_GET_MYCLUB_WEEKLY_RANKING_BYID` is PES 2021's HTTP ranking and its
/// request class was not resolved here, so whether it is HTTP is INFERRED.
pub const PES2019_UNREAD: &[&str] = &[
    "CMD_GET_AGING_REVISION",
    "CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST",
    "CMD_GET_MYCLUB_WEEKLY_RANKING_BYID",
    "CMD_LOGIN_KONAMIID",
    "CMD_SET_KONAMIID_CREATE",
    "CMD_SET_KONAMIID_PASSWORD_REMINDER",
];

/// PES 2020 server commands the schema extractor did not resolve
/// (`docs/pes2020-bringup.md`), answered with `NOERR` alone like
/// [`PES2019_UNREAD`]. SEAM: their reply fields are unread. They have names
/// in the image and no request or reply class the extractor reached; the
/// Konami ID ones are the account commands PES 2019 also left unresolved, and
/// `CMD_GET_AGING_REVISION` has no class in either image. READ (2020 image,
/// `docs/pes2020-bringup.md`): the two subscription commands have no codec
/// either, so the client never sends them.
pub const PES2020_UNREAD: &[&str] = &[
    "CMD_ADD_MYCLUB_SUBSCRIPTION_GAMEPLAYER",
    "CMD_GET_AGING_REVISION",
    "CMD_GET_MYCLUB_GAMEPLAYER_NEED_EXPERIENCELIST",
    "CMD_GET_MYCLUB_SUBSCRIPTION_MY_GAMEPLAYERLIST",
    "CMD_LOGIN_KONAMIID",
    "CMD_SET_KONAMIID_CREATE",
    "CMD_SET_KONAMIID_PASSWORD_REMINDER",
];

/// PES 2014 command names the image holds with no encoder or decoder class
/// (`corpus/pes2014/reference/command-names.txt` against `command-schema.txt`).
/// READ: the schema extractor reached a codec for 192 of the 297 names; the
/// rest are strings the client carries without a class that could build or read
/// them (most are PES 2013 leftovers: communities, friends, the old Master
/// League market). A client that never builds one never sends it, so a bare
/// `NOERR` costs nothing and answers a build that does. SEAM: their reply
/// fields are unread.
pub fn pes2014_name_only(command: &str) -> bool {
    PES2014_NAMES.lines().any(|l| l.trim() == command)
        && for_title(Title::Pes2014).is_some_and(|s| !s.contains_key(command))
}

/// Acknowledges any TCP command the title's schema lists. Last in a chain.
#[derive(Debug, Clone)]
pub struct SchemaHandler {
    title: Title,
}

impl SchemaHandler {
    pub fn for_title(title: Title) -> Self {
        Self { title }
    }

    fn knows(&self, command: &str) -> bool {
        (self.title == Title::Pes2018 && PES2018_UNREAD.contains(&command))
            || (self.title == Title::Pes2019 && PES2019_UNREAD.contains(&command))
            || (self.title == Title::Pes2020 && PES2020_UNREAD.contains(&command))
            || (self.title == Title::Pes2014 && pes2014_name_only(command))
            || for_title(self.title)
                .and_then(|s| s.get(command))
                .is_some_and(|c| !c.is_http())
    }
}

/// Commands already reported as answered from the schema alone, so each is
/// logged once per process rather than once per request.
fn reported() -> &'static Mutex<BTreeSet<String>> {
    static REPORTED: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    REPORTED.get_or_init(Default::default)
}

impl ContextHandler for SchemaHandler {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// None: a fallback owns no context, and claiming one would hide a client
    /// that was sent to the wrong service.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        &[]
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !self.knows(command) {
            return None;
        }
        if reported()
            .lock()
            .is_ok_and(|mut r| r.insert(command.to_string()))
        {
            let substance = for_title(self.title)
                .and_then(|s| s.get(command))
                .is_some_and(|c| !c.reads_result_only());
            tracing::info!(
                title = %self.title,
                command,
                reply_has_more_fields = substance,
                "acknowledged from the client's schema alone; nothing implements it yet",
            );
        }
        Some(envelope::reply_to(request, ResultCode::NoErr))
    }

    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        if !self.knows(command) {
            return None;
        }
        let complete = for_title(self.title)
            .and_then(|s| s.get(command))
            .is_some_and(|c| c.reads_result_only());
        let complete = complete
            && !PES2018_UNREAD.contains(&command)
            && !PES2019_UNREAD.contains(&command)
            && !PES2020_UNREAD.contains(&command)
            && !(self.title == Title::Pes2014 && pes2014_name_only(command));
        Some(if complete {
            Fidelity::Complete
        } else {
            Fidelity::Partial
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_schemas_parse() {
        let s21 = for_title(Title::Pes2021).unwrap();
        let s17 = for_title(Title::Pes2017).unwrap();
        assert!(s21.len() > 350, "{}", s21.len());
        assert!(s17.len() > 250, "{}", s17.len());
        let s18 = for_title(Title::Pes2018).unwrap();
        assert!(s18.len() > 350, "{}", s18.len());
        assert!(s18["CMD_AUTH_STEAM"].is_http());
        let s19 = for_title(Title::Pes2019).unwrap();
        assert!(s19.len() > 350, "{}", s19.len());
        assert!(s19["CMD_AUTH_STEAM"].is_http());
        assert!(s19["CMD_GET_EULA_NATION_LIST"]
            .sends
            .iter()
            .any(|f| f == "lang"));
        let s20 = for_title(Title::Pes2020).unwrap();
        assert!(s20.len() > 350, "{}", s20.len());
        assert!(s20["CMD_AUTH_STEAM"].is_http());
        assert!(!s20["CMD_GET_GAMERELAY"].is_http());
        let gameaddpoint = &s21["CMD_WATCH_GAMEADDPOINT"];
        assert!(gameaddpoint
            .reads
            .iter()
            .any(|(n, t)| n == "player_list" && t.as_deref() == Some("record")));
        assert!(s21["CMD_AUTH_STEAM"].is_http());
        assert!(!s21["CMD_SEND_MATCH_TEAM_INFO"].is_http());
        assert!(s21["CMD_SEND_MATCH_TEAM_INFO"].reads_result_only());
    }

    #[test]
    fn it_acknowledges_what_the_binary_knows_and_nothing_else() {
        let handler = SchemaHandler::for_title(Title::Pes2021);
        let mut known = KvMessage::new();
        known
            .set_text(envelope::MSG, "CMD_ADD_FOUL")
            .set_num(envelope::RQID, 3);
        let reply = handler.answer(&known).expect("acknowledged");
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        let mut unknown = KvMessage::new();
        unknown
            .set_text(envelope::MSG, "CMD_NOT_IN_ANY_BINARY")
            .set_num(envelope::RQID, 4);
        assert!(handler.answer(&unknown).is_none());
        let mut http = KvMessage::new();
        http.set_text(envelope::MSG, "CMD_AUTH_STEAM")
            .set_num(envelope::RQID, 5);
        assert!(
            handler.answer(&http).is_none(),
            "HTTP commands are the asset service's"
        );
    }
}
