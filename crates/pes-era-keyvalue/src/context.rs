//! The named contexts a session walks through, and the disconnect between them.
//!
//! This is the structural difference between the two eras, and it is larger than
//! the body encoding. A fixed-binary client opens three connections at the start
//! and keeps them. A key-value client opens **one connection at a time**, works
//! through the commands of that context, sends `CMD_DISCONNECT`, and reconnects
//! somewhere else. Which somewhere is what the gate's server list is for.
//!
//! ```text
//! GATE ── CMD_DISCONNECT ──▶ ACCOUNT ── CMD_DISCONNECT ──▶ LOBBY / MENU
//! ```
//!
//! Every request names its context in the `svrtype` field, so a server can tell
//! which one a client believes it is in without tracking the socket. That is
//! worth having: the client's belief and the server's are separate things, and
//! the interesting failures are where they disagree.
//!
//! # Evidence
//!
//! The sequence is read out of the PES 2010 client's boot and login state
//! machines by published reverse engineering, which decompiled all 123 call
//! sites that send a command and reports the literal string argument at each
//! stage transition. The verified PES 2013 capture agrees as far as it goes: its
//! one frame carries `svrtype="GATE"`.
//!
//! What is **not** established is that PES 2011, 2012 and 2013 walk the same
//! sequence. They are the same era and the same command set, so they very likely
//! do, and one frame of one of them is consistent with it. That is a good prior
//! and not a verification.

use pes_proto::ServiceRole;

/// A named server context.
///
/// The five values the PES 2010 client sends in `svrtype`. Note that `Lobby` and
/// `Menu` are two tags for what the server list treats as one destination: the
/// client connects to the `MENU` entry and then tags requests with either,
/// depending on the call site. `CMD_GET_BLOCKLIST` is sent under both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Context {
    /// Where a client starts. Not in the server list, because a client that
    /// needed the list to find the gate could never get the list.
    Gate,
    Account,
    /// The lobby proper: rooms, matches, chat.
    Lobby,
    /// The network menu. Reached by connecting to the same entry as [`Context::Lobby`].
    Menu,
    /// Text chat. `VDPCHAT` on the wire, which is what it is called in the
    /// client and is not expanded anywhere.
    Chat,
    /// The friend lobby, `FDLOBBY` on the wire.
    ///
    /// **Found by probing, and it closes an open question.** The published
    /// command inventory names five contexts and this project's table had five;
    /// `ServiceRole::Matching` was in the era's role list with no `svrtype` to
    /// put it under, and was reported at start-up as a role that could not be
    /// advertised. The recorded PES 2013 session lists six ports and names this as
    /// the sixth, which is what `Matching` is.
    FdLobby,
}

impl Context {
    /// The literal `svrtype` value.
    pub const fn svrtype(self) -> &'static str {
        match self {
            Context::Gate => "GATE",
            Context::Account => "ACCOUNT",
            Context::Lobby => "LOBBY",
            Context::Menu => "MENU",
            Context::Chat => "VDPCHAT",
            Context::FdLobby => "FDLOBBY",
        }
    }

    pub fn from_svrtype(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.svrtype() == value)
    }

    pub const ALL: &'static [Context] = &[
        Context::Gate,
        Context::Account,
        Context::Lobby,
        Context::Menu,
        Context::Chat,
        Context::FdLobby,
    ];

    /// The service role that serves this context.
    ///
    /// Both `Lobby` and `Menu` map to their own roles even though one server
    /// entry covers both, because a deployment may well split them and the role
    /// is what a listener is bound as.
    pub const fn role(self) -> ServiceRole {
        match self {
            Context::Gate => ServiceRole::Gate,
            Context::Account => ServiceRole::Account,
            Context::Lobby => ServiceRole::Lobby,
            Context::Menu => ServiceRole::Menu,
            Context::Chat => ServiceRole::Chat,
            Context::FdLobby => ServiceRole::Matching,
        }
    }

    /// Where a client goes after finishing this context.
    ///
    /// `None` for the end of the documented progression and for the two contexts
    /// that are not stages: [`Context::Menu`] is reached alongside
    /// [`Context::Lobby`], and [`Context::Chat`] runs beside the lobby rather
    /// than after it.
    pub const fn next(self) -> Option<Context> {
        match self {
            Context::Gate => Some(Context::Account),
            Context::Account => Some(Context::Lobby),
            Context::Lobby | Context::Menu | Context::Chat | Context::FdLobby => None,
        }
    }
}

impl std::fmt::Display for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.svrtype())
    }
}

/// A tag the client sends through the same field that is not a context.
///
/// It appears in `svrtype` on some frames, including the captured PES 2013 one,
/// and the reverse engineering is explicit that it is an internal pseudo-command
/// tag rather than a service name. Named here so that seeing it is recognised
/// rather than reported as an unknown context.
pub const NETCLIENT: &str = "NETCLIENT";

/// Which context a request believes it is in.
///
/// `None` when the field is absent, holds [`NETCLIENT`], or holds something not
/// in the table. The three are told apart by [`context_of_detailed`].
pub fn context_of(request: &pes_proto::KvMessage) -> Option<Context> {
    Context::from_svrtype(request.text(crate::envelope::SVRTYPE)?)
}

/// What the `svrtype` field of a request holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag<'a> {
    /// A real context.
    Context(Context),
    /// The internal pseudo-tag. Not a context, and not an error.
    NetClient,
    /// No `svrtype` field at all.
    Absent,
    /// Something else. Worth logging, because the set is supposed to be closed.
    Unknown(&'a str),
}

pub fn context_of_detailed(request: &pes_proto::KvMessage) -> Tag<'_> {
    match request.text(crate::envelope::SVRTYPE) {
        None => Tag::Absent,
        Some(NETCLIENT) => Tag::NetClient,
        Some(value) => match Context::from_svrtype(value) {
            Some(c) => Tag::Context(c),
            None => Tag::Unknown(value),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_proto::KvMessage;

    #[test]
    fn the_documented_progression_is_gate_account_lobby() {
        assert_eq!(Context::Gate.next(), Some(Context::Account));
        assert_eq!(Context::Account.next(), Some(Context::Lobby));
        assert_eq!(Context::Lobby.next(), None);
    }

    /// Menu and chat are not stages. Menu is reached alongside the lobby and
    /// chat runs beside it, so neither has a successor.
    #[test]
    fn the_two_contexts_that_are_not_stages_have_no_successor() {
        assert_eq!(Context::Menu.next(), None);
        assert_eq!(Context::Chat.next(), None);
    }

    #[test]
    fn every_context_round_trips_through_its_wire_tag() {
        for c in Context::ALL {
            assert_eq!(Context::from_svrtype(c.svrtype()), Some(*c), "{c}");
        }
    }

    /// The chat context is spelled nothing like its name, which is the sort of
    /// thing a table exists to stop anyone having to remember.
    #[test]
    fn chat_is_vdpchat_on_the_wire() {
        assert_eq!(Context::Chat.svrtype(), "VDPCHAT");
        assert_eq!(Context::from_svrtype("CHAT"), None);
    }

    #[test]
    fn the_captured_client_frame_is_in_the_gate_context() {
        let request = KvMessage::parse_payload(
            r#"rqid=1,timeout=20,svrtype="GATE",lang="EN",msg="CMD_GET_SVRLIST""#,
        );
        assert_eq!(context_of(&request), Some(Context::Gate));
    }

    /// Four outcomes, not two. An absent field, a pseudo-tag and an unknown
    /// value mean different things, and only the last is worth an operator's
    /// attention.
    #[test]
    fn the_field_has_four_outcomes_and_they_are_told_apart() {
        let ctx = KvMessage::parse_payload(r#"svrtype="ACCOUNT""#);
        assert_eq!(context_of_detailed(&ctx), Tag::Context(Context::Account));

        let pseudo = KvMessage::parse_payload(r#"svrtype="NETCLIENT""#);
        assert_eq!(context_of_detailed(&pseudo), Tag::NetClient);
        assert_eq!(context_of(&pseudo), None, "not a context");

        let absent = KvMessage::parse_payload(r#"msg="CMD_GET_SVRTIME""#);
        assert_eq!(context_of_detailed(&absent), Tag::Absent);

        let odd = KvMessage::parse_payload(r#"svrtype="WHAT""#);
        assert_eq!(context_of_detailed(&odd), Tag::Unknown("WHAT"));
    }

    /// Six contexts, one per service the recorded session binds. The sixth was
    /// missing until somebody ran that server.
    #[test]
    fn the_friend_lobby_is_the_role_that_had_no_name() {
        assert_eq!(Context::FdLobby.svrtype(), "FDLOBBY");
        assert_eq!(Context::FdLobby.role(), ServiceRole::Matching);
        assert_eq!(Context::ALL.len(), 6);
    }

    #[test]
    fn each_context_names_the_role_that_serves_it() {
        assert_eq!(Context::Gate.role(), ServiceRole::Gate);
        assert_eq!(Context::Chat.role(), ServiceRole::Chat);
        // Two tags, two roles, one server-list entry. See the type's docs.
        assert_ne!(Context::Lobby.role(), Context::Menu.role());
    }
}
