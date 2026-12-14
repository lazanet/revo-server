//! The gate: the first service a client of this era talks to.
//!
//! `ServiceRole::Gate` for the key-value era, and the direct counterpart of
//! `pes-service-gate` for the other one. The role means the same thing in both:
//! the port a client cannot discover, answering the list from which it discovers
//! everything else.
//!
//! # The sequence
//!
//! From the published decompile of all 123 command call sites in the PES 2010
//! client, the gate phase runs:
//!
//! ```text
//! CMD_GET_SVRLIST
//!    ok    -> CMD_GET_SVRVERSION
//!    error -> CMD_GET_EULA
//!             -> CMD_GET_SVRTIME
//!                -> CMD_GET_INFORMATIONLIST
//!                   -> CMD_GET_URLLIST
//!                      -> CMD_DISCONNECT, then reconnect with CMD_REG_SVRLIST
//! ```
//!
//! The branch on the first command is worth noticing: a client that cannot get a
//! server list asks for the licence agreement instead of stopping. So answering
//! `CMD_GET_SVRLIST` with a failure is a supported path, and it is what this
//! profile does for a command whose reply fields nobody has mapped.
//!
//! # The server list
//!
//! One gate command carries more than a result, and it is the one everything
//! after the gate depends on. Its field names are established: the client's own
//! parser for the response was decompiled and reads exactly seven of them, and a
//! capture of a recorded session settled how the entries are spelled. See
//! [`crate::svrlist`].
//!
//! The default is still [`ServerList::Refuse`], which sends the client to
//! `CMD_GET_EULA` along a branch its own code has. That is now a deployment
//! choice rather than caution about the wire format: a server with no addresses
//! to advertise should not invent them, and a deployment that has them turns
//! [`ServerList::Serve`] on.
//!
//! An earlier version of this file said the field names were unknown, on the
//! strength of the same document's "known gaps" list. That list is out of date
//! with the document containing it: a later section, investigating why the
//! client hides its competition menu, decompiled the parser as a side effect and
//! reports what it reads.
//!
//! # Every other gate command
//!
//! Answered with a well-formed reply carrying `result`, which is the one
//! response convention the reverse engineering does establish. Their replies
//! carry fields nobody has mapped either, and unlike the server list nothing in
//! the decompile says the client needs one to continue: it moves to the next
//! command on success.

use pes_proto::{KvMessage, Title};
use pes_runtime::TitleProfile;

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::eula::NationList;
use crate::gateinfo::GateInfo;
use crate::service::{ContextHandler, ContextService};
use crate::svrlist::ServerListReply;

/// Commands the gate phase sends, in the order the client sends them.
///
/// Listed so the coverage report can say which of a known set is missing rather
/// than only which have been seen.
pub const GATE_COMMANDS: &[&str] = &[
    "CMD_GET_SVRLIST",
    "CMD_GET_SVRVERSION",
    "CMD_GET_EULA",
    "CMD_GET_SVRTIME",
    "CMD_GET_INFORMATIONLIST",
    "CMD_GET_URLLIST",
    "CMD_DISCONNECT",
    "CMD_REG_SVRLIST",
    // Not in the decompiled boot sequence, and sent anyway: a client that sits
    // on the gate connection keeps it alive with this. Answered with a bare
    // acknowledgement, which is what the recorded session carries.
    "CMD_SEND_HEARTBEAT",
    // The 2021 generation asks for these two between the server time and the
    // login, and reports C_JTMY_0096 if either is refused (observed). The older
    // titles never send them.
    "CMD_GET_EULA_NATION_LIST",
    "CMD_GET_EULA_NATION_CODE",
    // What the 2010-2013 generation calls the announcement list that the 2021
    // generation asks for as CMD_GET_GLOBALINFOTITLELIST. The reply is the same
    // shape, down to the misspelled count: a PES 2013 client builds
    // `annnounce_info_list_num` and `announce_info_list` beside the request.
    // Refusing it stops the client before it reaches login.
    "CMD_GET_TOPINFOLIST",
    "CMD_GET_PRETOPINFOLIST",
    // Sent when a 2021 client opens an online mode, carrying `kind`,
    // `package_type` and `region` (observed). Refusing it is what the client
    // reports as C_HQVP_0096.
    "CMD_GET_GLOBALINFOTITLELIST",
];

/// How this profile answers a request for the server list.
///
/// A seam, kept because a deployment has to say where its other services are
/// before it can advertise them, and a wrong address here fails silently.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ServerList {
    /// Answer with a failure, which sends the client down its own error branch
    /// to `CMD_GET_EULA`.
    ///
    /// The default, and not a stub: it is a path the client's own code has, so
    /// it is a defined outcome rather than a hang. What it costs is that the
    /// client never learns where the other services are.
    #[default]
    Refuse,
    /// Answer with success and no addresses.
    ///
    /// For finding out what a client does with an empty list, which is worth
    /// knowing and cannot be worked out from the decompile. Expect it to fail
    /// differently, not to work.
    Empty,
    /// Answer with real addresses.
    ///
    /// The field names come from the decompile of the client's own parser for
    /// this response, and the entry spelling from a capture of a running
    /// reference. Nothing here is inferred any more. See [`crate::svrlist`].
    ///
    /// Still opt-in, for a different reason than before: the addresses are a
    /// deployment's own, and a server that advertises addresses it does not
    /// serve sends its clients nowhere. Turning it on is a statement that the
    /// entries are right.
    Serve(ServerListReply),
}

/// The gate for PES 2010 through 2013.
///
/// A [`ContextService`] bound to [`Context::Gate`]. Everything about decrypting,
/// answering and re-encrypting lives there; what is here is which commands the
/// gate knows and what it says about the server list.
pub type GateProfile =
    ContextService<crate::service::Chain<GateHandler, crate::catalog::CatalogHandler>>;

/// The gate's command set.
#[derive(Debug, Clone)]
pub struct GateHandler {
    server_list: ServerList,
    info: GateInfo,
    /// Answers the two nation commands the 2021 generation sends.
    ///
    /// Harmless for the older titles, which never ask.
    nations: NationList,
    /// Whether this gate serves the 2021 generation.
    ///
    /// Set from the title rather than configured. It selects the shorter record
    /// forms that generation reads, in both the URL list and the server list;
    /// the two generations read a different set of keys off each entry and a
    /// client will not agree to the other one.
    urls_2021: bool,
    /// Whether a request tagged `MENU` is the gate's own. PES 2014 sends its
    /// announcement list tagged `MENU` on the connection it opened to the
    /// list's GATE entry (OBSERVED, `docs/pes2014-bringup.md`).
    menu_tagged_info: bool,
    /// Whether the information list keeps its nested shape.
    ///
    /// Separate from `urls_2021` although the same titles set both, because the
    /// two rest on different evidence: the url record forms were captured, and
    /// this is only the older shape held for a generation whose parser nobody
    /// has read. Either can be settled without touching the other.
    information_2021: bool,
    /// PES 2019 and PES 2020 read `is_gdpr` in each nation entry instead of
    /// PES 2021's `has_area` and `privacy_kind` (READ in both images).
    nations_2019: bool,
    /// Where `CMD_GET_SVRTIME` reads the time. A function pointer rather than a
    /// clock trait because one command needs it, and because a test that pins the
    /// time has to be able to construct the handler in a const context.
    now: fn() -> u32,
}

impl Default for GateHandler {
    fn default() -> Self {
        Self {
            server_list: ServerList::default(),
            info: GateInfo::default(),
            nations: NationList::default(),
            urls_2021: false,
            menu_tagged_info: false,
            information_2021: false,
            nations_2019: false,
            now: unix_seconds,
        }
    }
}

/// Compares what a deployment configured, and not where the time comes from.
///
/// Function pointers have no meaningful equality - two references to the same
/// function need not compare equal - so including the clock would make this
/// answer differently for reasons unrelated to configuration.
impl PartialEq for GateHandler {
    fn eq(&self, other: &Self) -> bool {
        self.server_list == other.server_list && self.info == other.info
    }
}

impl Eq for GateHandler {}

fn unix_seconds() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0)
}

impl GateProfile {
    /// A gate for one title of this era.
    ///
    /// The catalog sits behind the gate's own commands so that a client sending
    /// something out of sequence gets a defined answer rather than a bare
    /// "unimplemented". See [`crate::catalog`].
    pub fn new(title: Title) -> Self {
        Self::bind(title, Self::handlers(GateHandler::for_title(title)))
    }

    fn handlers(
        gate: GateHandler,
    ) -> crate::service::Chain<GateHandler, crate::catalog::CatalogHandler> {
        crate::service::Chain::new(
            gate,
            crate::catalog::CatalogHandler::for_context(Context::Gate),
        )
    }

    /// Choose how the server list is answered. See [`ServerList`].
    pub fn server_list(self, mode: ServerList) -> Self {
        self.rebuilt(|h| h.server_list = mode)
    }

    /// What this deployment answers the gate's other five commands with.
    ///
    /// Without this they are acknowledged and carry nothing, which is a defined
    /// outcome - the client moves to the next command - and leaves it with no
    /// news, no versions and nowhere to fetch its registration endpoint from.
    /// See [`crate::gateinfo`].
    pub fn info(self, info: GateInfo) -> Self {
        self.rebuilt(|h| h.info = info)
    }

    /// Read the time from here instead of the system clock, for tests.
    pub fn clock(self, now: fn() -> u32) -> Self {
        self.rebuilt(|h| h.now = now)
    }

    /// Rebuild the profile around a changed handler.
    ///
    /// The service is built once from its handler chain and holds no way to reach
    /// back into it, so every setter reconstructs. That costs nothing: these are
    /// called at start-up, and the alternative is a handler behind a lock on the
    /// hot path.
    fn rebuilt(self, change: impl FnOnce(&mut GateHandler)) -> Self {
        let title = self.variant();
        let signed = self.framing().sign_outbound;
        let mut handler = self.into_handler().first;
        change(&mut handler);
        let out = Self::bind(title, Self::handlers(handler));
        if signed {
            out
        } else {
            out.unsigned()
        }
    }

    /// Serve these addresses for `CMD_GET_SVRLIST`.
    ///
    /// Shorthand for [`ServerList::Serve`]. The wire format is settled; what a
    /// deployment has to get right is the addresses.
    pub fn serving(self, list: ServerListReply) -> Self {
        self.server_list(ServerList::Serve(list))
    }
}

impl ContextHandler for GateHandler {
    fn context(&self) -> Context {
        Context::Gate
    }

    fn serves(&self, context: Context) -> bool {
        context == Context::Gate || (self.menu_tagged_info && context == Context::Menu)
    }

    fn commands(&self) -> &'static [&'static str] {
        GATE_COMMANDS
    }

    fn fidelity(&self, command: &str) -> Option<crate::service::Fidelity> {
        use crate::service::Fidelity;
        match command {
            // Every field observed on a recorded session and sent. What a
            // deployment puts in them is its own; the shape is settled.
            "CMD_GET_SVRVERSION"
            | "CMD_GET_EULA"
            | "CMD_GET_SVRTIME"
            | "CMD_GET_INFORMATIONLIST"
            | "CMD_GET_URLLIST" => Some(Fidelity::Full),
            // Answered from the configured list. Full rather than Complete:
            // the shape is observed, and which nations to offer is a choice.
            "CMD_GET_EULA_NATION_LIST" | "CMD_GET_EULA_NATION_CODE" => Some(Fidelity::Full),
            // The shape is observed from a recorded session and this handler sends
            // it. Partial rather than Full because the list is always empty:
            // nothing here has announcements to put in it.
            "CMD_GET_GLOBALINFOTITLELIST" | "CMD_GET_TOPINFOLIST" | "CMD_GET_PRETOPINFOLIST" => {
                Some(Fidelity::Partial)
            }
            // The list is only as finished as the deployment's own configuration.
            // Refusing it is a defined answer and not a finished one.
            "CMD_GET_SVRLIST" | "CMD_DISCONNECT" => match self.server_list {
                ServerList::Refuse => Some(Fidelity::Partial),
                _ => Some(Fidelity::Full),
            },
            // The recorded session acknowledges both and sends nothing back, which is
            // the whole answer.
            "CMD_REG_SVRLIST" | "CMD_SEND_HEARTBEAT" => Some(Fidelity::Complete),
            other if GATE_COMMANDS.contains(&other) => Some(Fidelity::Partial),
            _ => None,
        }
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if command == "CMD_GET_SVRLIST" {
            return Some(self.answer_server_list(request));
        }
        // `CMD_DISCONNECT` answers with the server list too. The client asks for
        // it on its way out of the gate so it has somewhere to reconnect to, and
        // stripping it leaves a client that got a good list on the way in with
        // nothing on the way out.
        //
        // Only when there is a list to send, though. `ServerList::Refuse` means
        // this deployment does not serve one, not that it refuses to say
        // goodbye, so a refused list still leaves disconnect acknowledged.
        if command == "CMD_DISCONNECT" {
            // The 2021 generation answers this with the request echoed back and
            // no server list at all (observed). The older generations get the
            // list, for the reason below.
            if self.urls_2021 {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                for field in ["client", "logoutstat"] {
                    if let Some(value) = request.text(field) {
                        reply.set_text(field, value);
                    }
                }
                return Some(reply);
            }
            if self.server_list != ServerList::Refuse {
                return Some(self.answer_server_list(request));
            }
        }
        if !GATE_COMMANDS.contains(&command) {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        match command {
            "CMD_GET_SVRVERSION" => self.info.write_versions(request, &mut reply),
            "CMD_GET_EULA" => self.info.write_eula(&mut reply),
            "CMD_GET_SVRTIME" => self.info.write_time(&mut reply, (self.now)()),
            "CMD_GET_INFORMATIONLIST" if self.information_2021 => {
                self.info.write_information_2021(&mut reply)
            }
            "CMD_GET_INFORMATIONLIST" => self.info.write_information(&mut reply),
            "CMD_GET_URLLIST" if self.urls_2021 => self.info.write_urls_2021(&mut reply),
            "CMD_GET_URLLIST" => self.info.write_urls(&mut reply),
            "CMD_GET_EULA_NATION_LIST" if self.nations_2019 => {
                self.nations.write_list_2019(&mut reply)
            }
            "CMD_GET_EULA_NATION_LIST" => self.nations.write_list(&mut reply),
            "CMD_GET_EULA_NATION_CODE" => self.nations.write_code(&mut reply),
            "CMD_GET_GLOBALINFOTITLELIST" | "CMD_GET_TOPINFOLIST" | "CMD_GET_PRETOPINFOLIST" => {
                crate::gateinfo::write_announcements(&mut reply)
            }
            // `CMD_REG_SVRLIST` and `CMD_SEND_HEARTBEAT` carry nothing back. The
            // reference answers both with a bare acknowledgement.
            _ => {}
        }
        Some(reply)
    }
}

impl GateHandler {
    /// The same handler answering the server list instead of refusing it.
    ///
    /// On the handler rather than only on the profile, so a caller measuring what
    /// this deployment has settled does not have to build a whole service to ask.
    pub fn serving_list(mut self) -> Self {
        self.server_list = ServerList::Empty;
        self
    }

    /// The same handler offering a different set of nations.
    pub fn with_nations(mut self, nations: NationList) -> Self {
        self.nations = nations;
        self
    }

    /// The same handler answering the gate's other commands from `info`.
    pub fn with_info(mut self, info: GateInfo) -> Self {
        self.info = info;
        self
    }

    /// The same handler advertising `list`.
    pub fn with_server_list(mut self, list: ServerListReply) -> Self {
        self.server_list = ServerList::Serve(list);
        self
    }

    /// The defaults a title needs before a deployment configures anything.
    ///
    /// The 2021 generation reads seven version fields the older titles never
    /// ask for, and reads the shorter record forms in both of its lists. None
    /// of that is a deployment's choice, so it is applied from the title here
    /// and every way of building this handler gets it.
    pub fn for_title(title: Title) -> Self {
        let mut handler = Self::default();
        if matches!(
            title,
            Title::Pes2021 | Title::Pes2020 | Title::Pes2017 | Title::Pes2018 | Title::Pes2019
        ) {
            handler.info = handler
                .info
                .with_versions(crate::gateinfo::Versions::pes2021());
            handler.urls_2021 = true;
            handler.information_2021 = true;
            handler.nations_2019 = matches!(title, Title::Pes2019 | Title::Pes2020);
        }
        // READ (`docs/pes2014-bringup.md`): PES 2014's `CMD_GET_URLLIST` and
        // server list replies use the 2017 record shapes (`ulist` of `type` and
        // `url`; `svrlist` entries without a name), and its announcement list is
        // `CMD_GET_GLOBALINFOTITLELIST`. Its version reply is PES 2013's four
        // fields, so the 2021 version set stays off.
        if title == Title::Pes2014 {
            handler.urls_2021 = true;
            handler.information_2021 = true;
            handler.menu_tagged_info = true;
            handler.info = handler
                .info
                .with_versions(crate::gateinfo::Versions::pes2014());
        }
        handler
    }

    /// The one gate command whose reply carries more than a result.
    fn answer_server_list(&self, request: &KvMessage) -> KvMessage {
        match &self.server_list {
            ServerList::Refuse => envelope::reply_to(request, ResultCode::Refused),
            ServerList::Empty => {
                // Success and no entries. `server_num` is written rather than
                // omitted: a client that reads a count before looping wants to
                // read zero, not to find the field missing.
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                ServerListReply::default().write_into(&mut reply);
                reply
            }
            ServerList::Serve(list) => {
                let mut reply = envelope::reply_to(request, ResultCode::NoErr);
                if self.urls_2021 {
                    list.write_into_2021(&mut reply);
                } else {
                    list.write_into(&mut reply);
                }
                reply
            }
        }
    }
}
