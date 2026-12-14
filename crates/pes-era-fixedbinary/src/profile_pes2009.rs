//! PES 2009's profile: PES6's dispatch table with PES 2009's record sizes.
//!
//! PES 2009 sends PES6's packet ids with PES6's meanings, so it needs no
//! dispatch table of its own, unlike PES5. What it needs is different encoders
//! for most data bodies, which [`crate::pes2009`] holds, and a handful of
//! replies that are one byte longer. Everything else is delegated to
//! [`Pes6Profile`] unchanged: request parsing, the login gate, the constant
//! login-service replies, the unhandled-request seam and every message whose
//! PES 2009 body is the same length as PES6's.
//!
//! Every request is parsed with PES6's parser, which is **inferred**: the one
//! source for PES 2009 never reads a request. See
//! `docs/coverage.md`.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Arc, Mutex};

use pes_proto::{Framing, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::Message;
use pes_world::model::{PeerAddresses, Profile, SocketAddrPair};
use pes_world::{Command, ConnId};

use crate::pes2009;
use crate::{
    error_code, ids, parse_lobby_select, reply_packet_for, status_body, Pes6Profile, STATUS_OK,
};

/// A PES 2009 player's post-match report. See `Pes2009Profile::parse`.
const MATCH_REPORT: u16 = 0x4b10;

/// What the parked `PlayerRecord` request asked for: the match list on
/// `0x3070` or the Ranking page on `0x4e20`.
const RECORD_REQUEST: &str = "pes2009 player record";
const RECORD_AS_RESULTS: pes_runtime::Correlation = 1;
const RECORD_AS_RANK_PAGE: pes_runtime::Correlation = 2;
/// What the parked inbox request asked for: the mail list on `0x4780` or the
/// message menu's poll on `0x43f0`.
const MAIL_REQUEST: &str = "pes2009 inbox";
const MAIL_AS_LIST: pes_runtime::Correlation = 1;
const MAIL_AS_POLL: pes_runtime::Correlation = 2;

/// Answers the gate's requests on a PES 2009 connection. See
/// [`Pes2009Profile::with_gate`].
pub type GateHook = Arc<dyn Fn(&Packet, &mut PacketBuf) -> bool + Send + Sync>;

/// The gate's requests: server list, time, news and web list.
const GATE_REQUESTS: [u16; 4] = [
    ids::SERVER_LIST_GET,
    ids::TIME_GET,
    ids::NEWS_GET,
    ids::WEB_SERVER_LIST_GET,
];

/// PES 2009.
#[derive(Clone)]
pub struct Pes2009Profile {
    /// PES 2009, or PES 2008, which wraps this profile and shares its login,
    /// gate and room handling (see `crate::profile_pes2008`).
    title: Title,
    pub(crate) inner: Pes6Profile,
    /// The address this connection's packets come from, for the peer records
    /// other players are sent. See [`resolve_addresses`].
    pub(crate) source: Option<IpAddr>,
    /// Added to the lobby byte of `0x4202`. See [`Self::with_lobby_offset`].
    pub(crate) lobby_offset: u16,
    gate: Option<GateHook>,
    /// The profile this connection plays as, from its `0x4101`, for the
    /// replies that name the other player of a pair (`0x6022`) or the
    /// player itself (`0x6033`). Per connection: the server builds one
    /// profile for each.
    pub(crate) me: Arc<Mutex<Option<Profile>>>,
    /// The last `0x6020` this connection sent, echoed on `0x6021`.
    quick_criteria: Arc<Mutex<Vec<u8>>>,
    /// The `0x3002` reply this connection was given, which the client folds
    /// into the digest in its `0x3003`. `None` until `0x3001` arrives, and
    /// sixteen zeros then (what the digest covered when the reply was
    /// constant).
    challenge: Arc<Mutex<Option<[u8; 16]>>>,
}

impl std::fmt::Debug for Pes2009Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pes2009Profile")
            .field("source", &self.source)
            .field("lobby_offset", &self.lobby_offset)
            .field("gate", &self.gate.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Pes2009Profile {
    fn default() -> Self {
        Self::new()
    }
}

impl Pes2009Profile {
    pub fn new() -> Self {
        Self::for_title(Title::Pes2009)
    }

    /// This profile, answering as `title`.
    pub(crate) fn for_title(title: Title) -> Self {
        Self {
            title,
            inner: Pes6Profile::new().without_competitions(),
            source: None,
            lobby_offset: 0,
            gate: None,
            me: Arc::new(Mutex::new(None)),
            quick_criteria: Arc::new(Mutex::new(Vec::new())),
            challenge: Arc::new(Mutex::new(None)),
        }
    }

    /// Fix this connection's `0x3002` challenge instead of drawing one at
    /// `0x3001`.
    pub fn with_challenge(self, challenge: [u8; 16]) -> Self {
        *self.challenge.lock().expect("no panic holds this lock") = Some(challenge);
        self
    }

    /// See [`Pes6Profile::unsigned`].
    pub fn unsigned(mut self) -> Self {
        self.inner = self.inner.unsigned();
        self
    }

    /// Check `0x3003` against this gate, the way PES6's profile does.
    pub fn with_login_gate(mut self, gate: pes_identity::LoginGate) -> Self {
        self.inner = self.inner.with_login_gate(gate);
        self
    }

    /// Apply `policy` to logins. See [`crate::access`].
    pub fn with_access(mut self, policy: std::sync::Arc<crate::access::AccessPolicy>) -> Self {
        self.inner = self.inner.with_access(policy);
        self
    }

    /// The address this connection arrived from.
    pub fn with_source(mut self, source: IpAddr) -> Self {
        self.source = Some(source);
        self
    }

    /// Where this title's lobbies start in the World's id space: the id of its
    /// first lobby, less one.
    ///
    /// The lobby list carries no ids, so the client can only name a lobby by
    /// its position, and the World numbers every title's lobbies in one
    /// sequence. The byte is taken to count from zero, as PES6's does
    /// (inferred, docs/pes5-pes6-reference-facts.md, section 6). For this title
    /// it is PES6's evidence carried over, not a PES 2009 fact.
    pub fn with_lobby_offset(mut self, offset: u16) -> Self {
        self.lobby_offset = offset;
        self
    }

    /// Answer the gate's requests on this connection too.
    ///
    /// A recorded session answers every PES 2009 packet on every one of its
    /// four ports (observed), and its server list names one port for both the
    /// gate's code and two network-menu entries. So a PES 2009 port cannot be
    /// a gate alone or a service alone without some entry pointing a client at
    /// a port that does not answer what it asks. With a hook, every PES 2009
    /// connection answers both.
    pub fn with_gate(mut self, gate: GateHook) -> Self {
        self.gate = Some(gate);
        self
    }

    pub(crate) fn render_rejected(&self, message: &Message, out: &mut PacketBuf) {
        if let Message::Rejected { operation, reason } = message {
            // The client's `0x4383` step waits for `0x4384` whatever the
            // outcome (READ: `pes2009.exe` 0xd191c0 sets the step's done flag
            // on `0x4384` with its status), and it sends `0x4383` after a
            // match that was cancelled before kickoff too, when the World has
            // no match to end. A status alone, the table zeroed, answers it;
            // without it both retail clients sat on a blank screen (OBSERVED,
            // 2026-10-07).
            if *operation == pes_world::command::Operation::EndMatch {
                let mut body = status_body(error_code(*reason)).to_vec();
                body.resize(pes2009::MATCH_POINTS_LEN, 0);
                out.push(ids::MATCH_POINTS, &body);
                return;
            }
            // A join refused for its password is followed by the client's
            // own `0x432a`, which then waits for `0x432b` (OBSERVED
            // 2026-10-07: the client sat on a blank screen); the recorded session
            // answers every `0x432a` with four zero bytes (observed), PES5's
            // profile answers a refused exit as done, and so does this.
            if *operation == pes_world::command::Operation::InviteToRoom {
                let code = status_body(error_code(*reason));
                out.push(0x4c21, &code);
                out.push(0x4c23, &code);
                return;
            }
            if *operation == pes_world::command::Operation::LeaveRoom {
                out.push(ids::ROOM_EXIT_REPLY, &status_body(STATUS_OK));
                return;
            }
            if let Some(reply) =
                reply_packet_for(*operation).filter(|r| pes2009::is_wide_status(*r))
            {
                out.push(reply, &pes2009::wide_status(error_code(*reason)));
                return;
            }
        }
        self.inner.render(message, out)
    }
}

/// Who a PES 2009 or PES 2008 `0x3003` logs in as.
///
/// The packet carries the CD key (READ and OBSERVED, see
/// [`pes2009::LOGIN_CD_KEY`]) and, PES 2009 only, a digest at 32..48 over the
/// server's `0x3002` challenge and the Game ID typed for `auth.php`
/// ([`pes2009::login_digest`], OBSERVED); the Game ID and password go to
/// `auth.php` first, and a success there is recorded against the connection's
/// source address with the Game ID typed (`LoginGate::note_web_login_as`).
/// The `auth.php` reply carries no token (OBSERVED: a flag, a name and a
/// flag), so the digest is the only per-connection tie.
///
/// - The digest matches a check recorded for this address (Game ID as typed,
///   or lower-cased): the login is that account's, admitted only if the
///   account has the presented key linked. A key the account does not own is
///   refused.
/// - Otherwise the address record alone decides: the one recorded account
///   owning the key, and when several do (two accounts sharing a key behind
///   one address) the login is refused instead of guessing which player this
///   is.
///
/// Where nothing was recorded (PES 2008 has no web login step, **inferred**
/// from its ranking-only web service; or a source the two services see
/// differently) the key alone identifies, as before: the account that
/// linked it, one per key. With no such account `auth.mode = "registered"`
/// refuses, and open mode falls back to PES6's bearer token at 32..48,
/// which provisions an account as it always has (chosen).
pub(crate) fn resolve_login(
    title: Title,
    gate: Option<&pes_identity::LoginGate>,
    source: Option<IpAddr>,
    challenge: [u8; 16],
    body: &[u8],
) -> crate::LoginOutcome {
    if let Some(gate) = gate {
        let credential = if title == Title::Pes2008 {
            pes2009::login_cd_key_2008(body).and_then(|k| pes_identity::pes2008_key_credential(&k))
        } else {
            pes2009::login_cd_key(body).and_then(|k| pes_identity::pes2009_key_credential(&k))
        };
        let verified = source
            .map(|ip| gate.web_login_entries(ip))
            .unwrap_or_default();
        if !verified.is_empty() {
            let Some(credential) = credential else {
                return crate::LoginOutcome::Refused;
            };
            let digest = (title != Title::Pes2008)
                .then(|| pes2009::login_digest(body))
                .flatten();
            if let Some(digest) = digest {
                let tied = verified.iter().rev().find(|(_, typed)| {
                    !typed.is_empty()
                        && [typed.clone(), typed.to_ascii_lowercase()].iter().any(|g| {
                            pes_identity::pes2009_game_login_digest(&challenge, g) == digest
                        })
                });
                if let Some((account, _)) = tied {
                    return if gate.account_has_credential(account.id, &credential) {
                        crate::LoginOutcome::Ok(crate::to_world_account(account.clone()))
                    } else {
                        crate::LoginOutcome::Refused
                    };
                }
            }
            let mut owners = verified
                .into_iter()
                .filter(|(a, _)| gate.account_has_credential(a.id, &credential));
            return match (owners.next(), owners.next()) {
                (Some((account, _)), None) => {
                    crate::LoginOutcome::Ok(crate::to_world_account(account))
                }
                _ => crate::LoginOutcome::Refused,
            };
        }
        if let Some(credential) = credential {
            match gate.lookup(&credential) {
                pes_identity::Resolution::Ok(account) => {
                    return crate::LoginOutcome::Ok(crate::to_world_account(account))
                }
                pes_identity::Resolution::Refused(_) => return crate::LoginOutcome::Refused,
                pes_identity::Resolution::Unknown => {}
            }
        }
        if gate.mode() == pes_identity::AuthMode::Registered {
            return crate::LoginOutcome::Refused;
        }
    }
    crate::resolve_login(gate, body)
}

/// The peer addresses other players are given for this connection.
///
/// The one source records a server that ignores what the client reports and
/// puts the address it saw the TCP connection come from first (observed). That
/// is what reaches a player behind NAT, so a public source address wins here.
/// A private or loopback one does not: it is what a server on the same LAN as
/// one player sees, and a public address the client reported for itself is then
/// the better one to hand out. The second pair is left as the client reported
/// it. A port the client left at zero gets the port the replay uses
/// ([`pes2009::DEFAULT_GAME_PORT`]), **chosen**.
///
/// That the client reports its addresses in `0x4202` at all, at PES6's offsets,
/// is **inferred**.
pub fn resolve_addresses(reported: PeerAddresses, source: Option<IpAddr>) -> PeerAddresses {
    let mut out = reported.clone();
    let reported_primary: Option<Ipv4Addr> = reported.primary.addr.parse().ok();
    let source_v4 = match source {
        Some(IpAddr::V4(v4)) => Some(v4),
        Some(IpAddr::V6(v6)) => v6.to_ipv4_mapped(),
        None => None,
    };
    let routable = |ip: &Ipv4Addr| {
        !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified())
    };
    let chosen = match (source_v4, reported_primary) {
        (Some(src), _) if routable(&src) => Some(src),
        (_, Some(rep)) if routable(&rep) => Some(rep),
        (Some(src), _) => Some(src),
        (None, rep) => rep,
    };
    if let Some(ip) = chosen {
        out.primary.addr = ip.to_string();
    }
    if out.secondary.addr.is_empty() {
        out.secondary = SocketAddrPair {
            addr: reported.primary.addr.clone(),
            port: reported.primary.port,
        };
    }
    for pair in [&mut out.primary, &mut out.secondary] {
        if pair.port == 0 {
            pair.port = pes2009::DEFAULT_GAME_PORT;
        }
    }
    out
}

impl TitleProfile for Pes2009Profile {
    fn framing(&self) -> &Framing {
        self.inner.framing()
    }

    fn variant(&self) -> Title {
        self.title
    }

    fn describe(&self, id: u16) -> &'static str {
        match id {
            pes2009::GATE_2300 => "PES2009_2300",
            0x2301 => "PES2009_2301",
            pes2009::MENU_4C00 => "PES2009_INVITATIONS",
            0x4c01 => "PES2009_INVITATIONS_BEGIN",
            0x4c02 => "PES2009_INVITATION",
            0x4c03 => "PES2009_INVITATIONS_END",
            pes2009::INVITE_4C10 => "PES2009_4C10",
            pes2009::INVITE_BY_NAME => "PES2009_INVITE_BY_NAME",
            pes2009::INVITATIONS_READ => "PES2009_INVITATIONS_READ",
            pes2009::PROFILE_CARD_SET => "PES2009_PROFILE_CARD",
            pes2009::ROOM_STATE_43C1 => "PES2009_ROOM_STATE",
            pes2009::QUICK_LAG_OUT => "PES2009_QUICK_LAG_OUT",
            pes2009::QUICK_LAG_OUT_REPLY => "PES2009_QUICK_LAG_OUT_REPLY",
            pes2009::QUICK_ACK_60C7 => "PES2009_QUICK_ACK",
            pes2009::QUICK_6101 => "PES2009_QUICK_6101",
            pes2009::QUICK_PEER_REPORT => "PES2009_QUICK_PEER_REPORT",
            pes2009::QUICK_6180 => "PES2009_QUICK_6180",
            other => ids::name(other),
        }
    }

    fn render(&self, message: &Message, out: &mut PacketBuf) {
        match message {
            Message::Rejected { .. } => self.render_rejected(message, out),
            // Answered in `handle_directly`, as in PES6's profile.
            Message::LoggedIn { .. } => {}
            Message::ProfileList(profiles) => {
                out.push(0x3012, &pes2009::profile_list_body(profiles))
            }
            Message::ProfileSelected { name, .. } => {
                out.push(0x3042, &pes2009::profile_selected_body(name.as_str()))
            }
            // The replay answers `0x4100` with `0x4101` alone. PES6 follows it
            // with `0x4103`, which the replay sends only when asked with
            // `0x4102`.
            Message::LobbyProfileSelected(profile) => {
                *self.me.lock().expect("no panic holds this lock") = Some((**profile).clone());
                out.push(
                    ids::PROFILE_SELECT_LOBBY_REPLY,
                    &pes2009::profile_confirm_body(profile),
                )
            }
            Message::LobbyList(lobbies) => out.push(
                0x4201,
                &crate::lobby_list_body(&lobbies[..lobbies.len().min(pes2009::MAX_LOBBIES)]),
            ),
            Message::PlayerRecord(record) => {
                out.push(0x3071, &status_body(STATUS_OK));
                for row in pes2009::match_result_rows(record) {
                    out.push(0x3072, &row);
                }
                out.push(0x3073, &status_body(STATUS_OK));
            }
            Message::RoomInvitations(list) => {
                out.push(0x4c01, &status_body(STATUS_OK));
                if !list.is_empty() {
                    let index = |l: pes_world::ids::LobbyId| {
                        l.get().saturating_sub(self.lobby_offset).saturating_sub(1)
                    };
                    let entries: Vec<u8> = list
                        .iter()
                        .take(10)
                        .flat_map(|i| pes2009::invitation_entry(i, index(i.lobby)))
                        .collect();
                    out.push(0x4c02, &entries);
                }
                out.push(0x4c03, &status_body(STATUS_OK));
            }
            // The three replies the client routes for `0x4c20` (READ:
            // `pes2009.exe` 0xd284b0), as a run like the list's; which one
            // ends the client's step is not read (**inferred**).
            Message::Accepted {
                operation: pes_world::command::Operation::InviteToRoom,
            } => {
                out.push(0x4c21, &status_body(STATUS_OK));
                out.push(0x4c22, &status_body(STATUS_OK));
                out.push(0x4c23, &status_body(STATUS_OK));
            }
            Message::QuickMatchSearching => {
                let criteria = self
                    .quick_criteria
                    .lock()
                    .expect("no panic holds this lock")
                    .clone();
                out.push(
                    ids::QUICK_GAME_SEARCH_REPLY,
                    &pes2009::quick_search_reply_body(&criteria),
                )
            }
            // `0x6022` names the other player's addresses, which the pairing
            // below carries; the bare notice has nothing to put there.
            Message::QuickMatchFound { .. } => {}
            Message::QuickMatchPaired { members, .. } => {
                let me = self
                    .me
                    .lock()
                    .expect("no panic holds this lock")
                    .as_ref()
                    .map(|p| p.id);
                if let Some(other) = members.iter().find(|m| Some(m.profile.id) != me) {
                    out.push(
                        ids::QUICK_GAME_FOUND,
                        &pes2009::quick_found_body(&other.addresses),
                    );
                }
            }
            // The client's `0x6030` step ends on `0x6033`, not on `0x6031`
            // (READ: `pes2009.exe` 0xd299f0 returns the packet id, which marks
            // the step done, for `0x6033` and zero for `0x6031` and `0x6032`),
            // so the opponent, the table and the asker's own record go as a
            // run, as a room's `0x4346`/`0x4347`/`0x4348` do. PES6's single
            // `0x6031` left two retail clients searching (OBSERVED 2026-10-07).
            Message::QuickMatchRoom {
                opponent: Some(o), ..
            } => {
                let port = o.own.primary.port;
                out.push(
                    ids::QUICK_GAME_RESULT,
                    &pes2009::quick_record_body(
                        o.first,
                        &o.member.profile,
                        &o.member.addresses,
                        port,
                    ),
                );
                out.push(0x6032, &pes2009::quick_table_body());
                let me = self.me.lock().expect("no panic holds this lock").clone();
                let me = me.unwrap_or_else(|| o.member.profile.clone());
                out.push(
                    0x6033,
                    &pes2009::quick_record_body(!o.first, &me, &o.own, port),
                );
            }
            Message::QuickMatchRoom { opponent: None, .. } => {
                let failed = crate::QUICK_MATCH_NO_ROOM.to_be_bytes();
                out.push(ids::QUICK_GAME_RESULT, &failed);
                out.push(0x6033, &failed);
            }
            Message::QuickMatchEnded {
                participants,
                lines,
            } => out.push(
                ids::QUICK_MATCH_POINTS,
                &pes2009::quick_points_body(participants, lines),
            ),
            Message::ProfileDetail(profile) => out.push(
                ids::PROFILE_SELECT_LOBBY_INFO,
                &pes2009::profile_detail_body(profile),
            ),
            Message::LobbyUserList { users, seated } => {
                out.push(0x4211, &status_body(STATUS_OK));
                let rows = users
                    .iter()
                    .map(|u| {
                        pes2009::player_record(&pes2009::player_info(
                            u,
                            crate::seated_room(seated, u.id),
                        ))
                    })
                    .collect();
                for packet in crate::groups::chunk_rows(rows, pes2009::PLAYERS_PER_PACKET) {
                    out.push(0x4212, &packet);
                }
                out.push(0x4213, &status_body(STATUS_OK));
            }
            // The replay sends the arriving player its own record on `0x4220`
            // after `0x4203`, and the World sends it to the arriving player and
            // to the rest of the lobby alike.
            Message::LobbyOccupantArrived { profile } => out.push(
                0x4220,
                &pes2009::player_record(&pes2009::player_info(profile, 0)),
            ),
            // PES6's rule, in this title's record: the room while seated, zero
            // back in the lobby.
            Message::LobbyOccupantMoved {
                profile,
                room,
                seated,
            } => out.push(
                ids::LOBBY_USER_MOVED,
                &pes2009::player_record(&pes2009::player_info(
                    profile,
                    if *seated { room.get() } else { 0 },
                )),
            ),
            Message::RoomJoined { .. } => {
                out.push(ids::ROOM_JOIN_REPLY, &pes2009::wide_status(STATUS_OK))
            }
            Message::RoomList(rooms) => {
                out.push(0x4301, &status_body(STATUS_OK));
                for room in rooms {
                    out.push(0x4302, &pes2009::room_record(room));
                }
                out.push(0x4303, &status_body(STATUS_OK));
            }
            Message::RoomUpdated(detail) => {
                out.push(0x4306, &pes2009::room_record(detail));
                crate::write_room_closed(out, detail);
            }
            // The replay tells a room's owner about a joiner with one `0x4330`,
            // as PES6 does.
            Message::PeerAddresses {
                peers,
                arrived: Some(joiner),
                ..
            } if peers.iter().any(|p| p.profile == *joiner) => {
                let peer = peers
                    .iter()
                    .find(|p| p.profile == *joiner)
                    .expect("checked by the guard");
                out.push(ids::PEER_ADDR_NOTIFY, &pes2009::peer_notify_body(peer));
            }
            // Four zero bytes on both markers, observed; PES6's are empty.
            Message::PeerAddresses { peers, .. } => {
                out.push(ids::PEER_ADDR_BEGIN, &status_body(STATUS_OK));
                for peer in peers {
                    out.push(ids::PEER_ADDR_RECORD, &pes2009::peer_record_body(peer));
                }
                out.push(ids::PEER_ADDR_END, &status_body(STATUS_OK));
            }
            Message::MatchStarting { participants } => {
                let ids: Vec<i32> = participants.iter().map(|p| p.get()).collect();
                out.push(0x4362, &pes2009::match_start_body(&ids));
            }
            // PES6's entries, every occupant with its position and slot, in
            // this title's eight-entry record.
            Message::ParticipationChanged { occupants } => {
                let entries = crate::participation_entries(occupants);
                out.push(0x4365, &pes2009::participation_status_body(&entries));
            }
            Message::MatchExited {
                participants,
                lines,
            } => out.push(
                ids::MATCH_POINTS,
                &pes2009::match_points_body(participants, lines),
            ),
            Message::ParticipationAcknowledged { requested, .. } => out.push(
                ids::PARTICIPATE_TOGGLE_REPLY,
                &pes2009::participate_reply_body(*requested),
            ),
            // This client's lag-out is `0x60c5`, answered on `0x60c6`; PES6's
            // `0x60c0` is answered on `0x60c1`, which this client reads but
            // is never sent a request for.
            // The demo chat's push to the room's other occupants; the channel
            // is the request id the sender used.
            Message::RoomRelayed { channel, body } => {
                if let Some((id, push)) = pes2009::demo_relay_push(*channel, body) {
                    out.push(id, &push);
                }
            }
            Message::QuickMatchReported(pes_world::command::QuickMatchReport::LinkLost) => {
                out.push(pes2009::QUICK_LAG_OUT_REPLY, &status_body(STATUS_OK))
            }
            // PES 2009 sends `0x437e` itself, as its acknowledgement of a server
            // `0x437d`, and routes no such id; PES6's push would be dropped.
            Message::RoomSetupAbandoned => {}
            _ => self.inner.render(message, out),
        }
    }

    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        match packet.id {
            // A room's creator is sent its own peer record, `0x4346`, `0x4347`,
            // `0x4348`, after `0x4311`: the client's reply router completes its
            // create step on `0x4348`, not on a successful `0x4311` (READ:
            // `pes2009.exe` 0xd19312, where `0x4311` with a zero status only
            // records the room and `0x4348` sets the step's done flag), and the
            // replay sends the run there (observed-from-replay). Without it a
            // retail client stayed on "Creating match room." (OBSERVED,
            // 2026-10-07).
            // The create is followed by the room's option bytes, which the
            // room record has to carry back (see `pes2009::room_options`).
            ids::ROOM_CREATE => match pes2009::parse_create_room(&packet.body) {
                Some((name, password)) => {
                    let create = Command::CreateRoom {
                        conn,
                        name,
                        password,
                        capacity: None,
                    };
                    let options = packet
                        .body
                        .get(
                            pes2009::CREATE_OPTIONS_AT
                                ..pes2009::CREATE_OPTIONS_AT + pes2009::CREATE_OPTIONS_LEN,
                        )
                        .map(<[u8]>::to_vec)
                        .unwrap_or_default();
                    let friendly = options.get(pes2009::CREATE_MATCH_TYPE_AT)
                        == Some(&pes2009::MATCH_TYPE_FRIENDLY);
                    Parsed::Command(Command::Batch(vec![
                        create,
                        Command::SetRoomOptions {
                            conn,
                            options,
                            friendly,
                        },
                        Command::RequestPeerAddresses { conn },
                    ]))
                }
                None => Parsed::Malformed,
            },
            // PES6 reads `0x4349` as an owner handing the room over. PES 2009's
            // client sends it from a joiner after its peer check, with its own
            // profile id first and 64 bytes in all (READ: `pes2009.exe`
            // 0xd09750 builds it from a peer-state record), so it is not that.
            // The recorded session answers nothing to it (observed), and a
            // refusal on `0x434a` is what PES6's reading produced here.
            ids::ROOM_SET_OWNER => Parsed::Consumed,
            // Both teams, home first, from the room's owner alone (OBSERVED
            // 2026-10-07: `00 15 00 15` from the owner and nothing from the
            // other player; READ: `pes2009.exe` 0xd25aa0 writes two `u16`).
            // PES6's reading took the first as the sender's own team, so the
            // away side's team was never recorded.
            ids::TEAM_SELECTED if packet.body.len() >= 4 => {
                let b = &packet.body;
                Parsed::Command(Command::SelectTeams {
                    conn,
                    home: u16::from_be_bytes([b[0], b[1]]),
                    away: u16::from_be_bytes([b[2], b[3]]),
                })
            }
            // The side the goal counts for, the side of the footballer who
            // scored, and the profile id of the player who controlled that
            // footballer, zero for one nobody did (READ: `pes2009.exe`
            // 0xd09c40 writes two bytes and a `u32`; the meanings
            // **inferred** from four goals OBSERVED 2026-10-07 against the
            // clients' own scorer lists, all own goals: `00 01 00 00 00 0a`
            // by profile 10's footballer, and on the quick match's `0x6090`
            // `01 00 00 00 00 09` and twice `00 01 00 00 00 00`). Sent by the
            // room's owner alone.
            ids::GOAL_SCORED if packet.body.len() >= 6 => {
                let b = &packet.body;
                Parsed::Command(Command::ReportGoalBy {
                    conn,
                    side: if b[0] == 0 {
                        pes_world::model::Side::Home
                    } else {
                        pes_world::model::Side::Away
                    },
                    player: pes_world::ids::ProfileId(i32::from_be_bytes([b[2], b[3], b[4], b[5]])),
                    own_goal: b[0] != b[1],
                })
            }
            // The quick match's goal: six bytes as `0x4375`'s, read the same
            // way (OBSERVED 2026-10-07: `01 00 00 00 00 09`, and
            // `00 01 00 00 00 00` three times).
            ids::QUICK_MATCH_GOAL if packet.body.len() >= 6 => {
                let b = &packet.body;
                Parsed::Command(Command::ReportQuickMatch {
                    conn,
                    report: pes_world::command::QuickMatchReport::GoalBy {
                        side: if b[0] == 0 {
                            pes_world::model::Side::Home
                        } else {
                            pes_world::model::Side::Away
                        },
                        player: pes_world::ids::ProfileId(i32::from_be_bytes([
                            b[2], b[3], b[4], b[5],
                        ])),
                        own_goal: b[0] != b[1],
                    },
                })
            }
            // The quick match's lag-out; the body is one `u32` the World does
            // not use (the room's `0x437b` ignores its body too).
            pes2009::QUICK_LAG_OUT => Parsed::Command(Command::ReportQuickMatch {
                conn,
                report: pes_world::command::QuickMatchReport::LinkLost,
            }),
            // Requests the client has no reply case for; see the constants.
            pes2009::ROOM_STATE_43C1
            | pes2009::QUICK_ACK_60C7
            | pes2009::QUICK_PEER_REPORT
            | pes2009::QUICK_6180 => Parsed::Consumed,
            pes2009::MENU_4C00 => Parsed::Command(Command::ListRoomInvitations { conn }),
            pes2009::INVITE_BY_NAME => match pes2009::parse_invite_by_name(&packet.body) {
                Some(name) => Parsed::Command(Command::InviteToRoom { conn, name }),
                None => Parsed::Malformed,
            },
            ids::ROOM_SET_NAME => match pes2009::parse_rename(&packet.body) {
                Some((name, password)) => Parsed::Command(Command::SetRoomName {
                    conn,
                    name,
                    password,
                }),
                None => Parsed::Malformed,
            },
            // Both teams, home first, from the first seat alone, as `0x4373`
            // in a room (OBSERVED 2026-10-07: `00 15 00 15`).
            ids::QUICK_MATCH_TEAM if packet.body.len() >= 4 => {
                let b = &packet.body;
                Parsed::Command(Command::ReportQuickMatch {
                    conn,
                    report: pes_world::command::QuickMatchReport::TeamsSelected {
                        home: u16::from_be_bytes([b[0], b[1]]),
                        away: u16::from_be_bytes([b[2], b[3]]),
                    },
                })
            }
            ids::QUICK_GAME_SEARCH => {
                *self
                    .quick_criteria
                    .lock()
                    .expect("no panic holds this lock") = packet.body.clone();
                self.inner.parse(conn, packet)
            }
            pes2009::PROFILE_CARD_SET => match pes2009::parse_profile_card(&packet.body) {
                Some((card, comment)) => Parsed::Command(Command::SetProfileCard {
                    conn,
                    card,
                    comment,
                }),
                None => Parsed::Malformed,
            },
            // Both players send a 256-byte text record after a match, the
            // two addresses, its settings, both names and its counts as
            // comma-separated fields (OBSERVED 2026-10-07:
            // `192.168.0.149,192.168.0.149,100000000,1,16,0.000000,Zoran,
            // Milan,0,0,...`). The client's dispatchers route no `0x4b11`
            // (READ, corpus/pes2009/reference/message-table.txt), and the LAN
            // tool answers nothing (observed), so it is taken without a reply.
            // The result itself reaches the World on `0x4377`/`0x4383`.
            MATCH_REPORT => Parsed::Consumed,
            ids::LOBBY_SELECT => {
                let Some(&lobby) = packet.body.first() else {
                    return Parsed::Malformed;
                };
                // A body too short for PES6's address fields still selects the
                // lobby: its layout is inferred, and refusing the lobby over
                // addresses the source address can stand in for would stop a
                // client at the lobby list.
                let reported = parse_lobby_select(&packet.body)
                    .map(|(_, a)| a)
                    .unwrap_or_default();
                Parsed::Command(Command::JoinLobbyReportingAddresses {
                    conn,
                    lobby: pes_world::ids::LobbyId(
                        self.lobby_offset
                            .saturating_add(u16::from(lobby))
                            .saturating_add(1),
                    ),
                    addresses: resolve_addresses(reported, self.source),
                })
            }
            // The Ranking sub-menu's page and the message menu's poll are
            // answered from the World's records; see `render_with`.
            pes2009::RANK_PAGE => match pes2009::parse_rank_request(&packet.body) {
                Some(profile) => Parsed::Command(Command::GetPlayerRecord {
                    conn,
                    profile: pes_world::ids::ProfileId(profile),
                    view: pes_world::records::RecordView::MatchResults,
                }),
                None => Parsed::Malformed,
            },
            pes2009::MESSAGE_POLL => Parsed::Command(Command::ListMail {
                conn,
                folder: pes_world::model::MailFolder::Inbox,
            }),
            _ => self.inner.parse(conn, packet),
        }
    }

    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        self.inner.unhandled_reply(key)
    }

    fn park(&self, packet: &Packet) -> Option<pes_runtime::Park> {
        // One Message answers several requests here, so each parks which of
        // them it is; the entry is re-armed by every request of its kind.
        let (command, correlation) = match packet.id {
            ids::MATCH_RESULTS_GET => (RECORD_REQUEST, RECORD_AS_RESULTS),
            pes2009::RANK_PAGE => (RECORD_REQUEST, RECORD_AS_RANK_PAGE),
            ids::INBOX_GET => (MAIL_REQUEST, MAIL_AS_LIST),
            pes2009::MESSAGE_POLL => (MAIL_REQUEST, MAIL_AS_POLL),
            _ => return self.inner.park(packet),
        };
        Some(pes_runtime::Park {
            command: command.into(),
            correlation,
        })
    }

    fn correlation(
        &self,
        parked: &pes_runtime::Parked,
        message: &Message,
    ) -> pes_runtime::Correlation {
        let name = match message {
            Message::PlayerRecord(_) => RECORD_REQUEST,
            Message::MailList {
                folder: pes_world::model::MailFolder::Inbox,
                ..
            } => MAIL_REQUEST,
            _ => return self.inner.correlation(parked, message),
        };
        parked.get(name).unwrap_or(pes_runtime::UNCORRELATED)
    }

    fn render_with(
        &self,
        correlation: pes_runtime::Correlation,
        message: &Message,
        out: &mut PacketBuf,
    ) {
        // Four bytes on `0x4311`, where the join's `0x4321` carries five
        // (observed, the recorded session's replay).
        if correlation == crate::ROOM_BY_CREATE && matches!(message, Message::RoomJoined { .. }) {
            out.push(ids::ROOM_CREATE_REPLY, &status_body(STATUS_OK));
            return;
        }
        match (correlation, message) {
            // The records come first: the client converts the page it holds
            // when the status arrives, and the marker ends it.
            (RECORD_AS_RANK_PAGE, Message::PlayerRecord(record)) => {
                for row in pes2009::rank_page_records(record) {
                    out.push(pes2009::RANK_PAGE_RECORD, &row);
                }
                out.push(pes2009::RANK_PAGE_STATUS, &status_body(STATUS_OK));
                out.push(pes2009::RANK_PAGE_END, &[]);
            }
            (MAIL_AS_POLL, Message::MailList { mails, .. }) => out.push(
                pes2009::MESSAGE_POLL_REPLY,
                &pes2009::unread_mail(mails).to_be_bytes(),
            ),
            _ => self.render(message, out),
        }
    }

    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        if GATE_REQUESTS.contains(&packet.id) {
            if let Some(gate) = &self.gate {
                if gate(packet, out) {
                    return true;
                }
            }
        }
        match packet.id {
            // PES 2009's client hashes whatever this reply holds into its
            // `0x3003` (INFERRED from two runs where it was zeros), so a
            // fresh value per connection ties that digest to this connection.
            ids::LOGIN_HELLO if self.title == Title::Pes2009 => {
                let challenge = *self
                    .challenge
                    .lock()
                    .expect("no panic holds this lock")
                    .get_or_insert_with(pes_identity::pes2009_challenge);
                out.push(0x3002, &challenge);
                true
            }
            // The CD key `0x3003` carries is looked up first (see
            // [`resolve_login`]); otherwise PES6's bearer token at 32..48
            // stands, as before. Answered on the five-byte reply.
            ids::LOGIN_AUTH => {
                let resolved = resolve_login(
                    self.title,
                    self.inner.login.as_ref(),
                    self.source,
                    self.challenge
                        .lock()
                        .expect("no panic holds this lock")
                        .unwrap_or([0; 16]),
                    &packet.body,
                );
                crate::link_login(self.inner.login.as_ref(), self.title, &resolved);
                let (code, pending) = crate::decide_login(
                    self.title,
                    resolved,
                    self.inner.access.as_deref(),
                    &packet.body,
                    self.source,
                );
                out.push(
                    ids::LOGIN_AUTH_REPLY,
                    &pes2009::wide_status(i32::from_be_bytes(code)),
                );
                *self
                    .inner
                    .pending_login
                    .lock()
                    .expect("no panic holds this lock") = Some(pending);
                true
            }
            pes2009::GATE_2300 => {
                out.push(0x2301, &pes2009::GATE_2301_BODY);
                true
            }
            // PES6's two packets, with a status on the second. The client's
            // reply router completes its `0x3120` step on `0x3123` (READ:
            // `pes2009.exe` 0xd19642 sets the step's done flag there, and
            // 0xd36810 waits on that flag for 120 s); an empty `0x3123` left a
            // retail client waiting with the connection open (OBSERVED,
            // 2026-10-07), and the replay's `0x3123` carries four zero bytes
            // (observed-from-replay).
            pes2009::LOGIN_3120 => {
                out.push(0x3121, &status_body(STATUS_OK));
                out.push(0x3123, &status_body(STATUS_OK));
                true
            }
            pes2009::INVITATIONS_READ => {
                out.push(0x4c31, &status_body(STATUS_OK));
                true
            }
            pes2009::QUICK_6101 => {
                out.push(pes2009::QUICK_6101_REPLY, &status_body(STATUS_OK));
                true
            }
            // Answered at once, as the client waits for the status; the relay
            // to the room is `side_effect`.
            pes2009::DEMO_CHAT => {
                out.push(pes2009::DEMO_CHAT_REPLY, &status_body(STATUS_OK));
                true
            }
            pes2009::DEMO_SIGNAL => {
                out.push(pes2009::DEMO_SIGNAL_REPLY, &status_body(STATUS_OK));
                true
            }
            pes2009::INVITE_4C10 => {
                out.push(0x4c11, &status_body(STATUS_OK));
                out.push(0x4c13, &status_body(STATUS_OK));
                true
            }
            _ => self.inner.handle_directly(packet, out),
        }
    }

    fn side_effect(&self, conn: ConnId, packet: &Packet) -> Option<Command> {
        // The client sends `0x0003` and then waits for the server to close
        // the socket before it moves to the next service (READ:
        // `pes2009.exe` 0xd43170 sends it and polls the connection until it
        // drops, up to 120 s; OBSERVED 2026-10-07, the login service's
        // connection stayed open and the client sat on a blank screen). The
        // recorded session closes the socket on `0x0003` (observed).
        if packet.id == ids::DISCONNECT {
            return Some(Command::Hangup { conn });
        }

        if pes2009::demo_relay_push(packet.id, &packet.body).is_some() {
            return Some(Command::RelayToRoom {
                conn,
                channel: packet.id,
                body: packet.body.to_vec(),
            });
        }

        self.inner.side_effect(conn, packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(addr: &str, port: u16) -> SocketAddrPair {
        SocketAddrPair {
            addr: addr.into(),
            port,
        }
    }

    fn reported(primary: &str, secondary: &str) -> PeerAddresses {
        PeerAddresses {
            primary: pair(primary, 5739),
            secondary: pair(secondary, 5739),
            ntl: None,
        }
    }

    #[test]
    fn a_public_source_address_is_what_peers_are_given() {
        let out = resolve_addresses(
            reported("192.168.1.5", "192.168.1.5"),
            Some("203.0.113.9".parse().unwrap()),
        );
        assert_eq!(out.primary, pair("203.0.113.9", 5739));
        assert_eq!(out.secondary, pair("192.168.1.5", 5739));
    }

    #[test]
    fn a_lan_source_defers_to_a_public_address_the_client_reported() {
        let out = resolve_addresses(
            reported("198.51.100.4", "10.0.0.2"),
            Some("10.0.0.2".parse().unwrap()),
        );
        assert_eq!(out.primary.addr, "198.51.100.4");
    }

    #[test]
    fn with_nothing_routable_the_source_address_is_used() {
        let out = resolve_addresses(PeerAddresses::default(), Some("10.0.0.2".parse().unwrap()));
        assert_eq!(out.primary, pair("10.0.0.2", pes2009::DEFAULT_GAME_PORT));
        assert_eq!(out.secondary.port, pes2009::DEFAULT_GAME_PORT);
    }

    fn packet(id: u16, body: Vec<u8>) -> Packet {
        Packet { id, count: 1, body }
    }

    #[test]
    fn the_login_service_ends_on_a_four_byte_0x3123() {
        let mut out = PacketBuf::new();
        assert!(Pes2009Profile::new().handle_directly(&packet(0x3120, vec![0, 0, 0, 9]), &mut out));
        let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
        assert_eq!(sent, vec![(0x3121, vec![0; 4]), (0x3123, vec![0; 4])]);
    }

    #[test]
    fn a_disconnect_is_answered_by_closing_the_socket() {
        let profile = Pes2009Profile::new();
        let conn = ConnId(7);
        assert_eq!(
            profile.side_effect(conn, &packet(ids::DISCONNECT, vec![2])),
            Some(Command::Hangup { conn })
        );
    }

    #[test]
    fn a_room_is_created_with_its_options_and_its_creator_gets_its_own_peer_record() {
        let mut body = vec![0u8; 150];
        body[..4].copy_from_slice(b"Room");
        body[128..131].copy_from_slice(b"pwd");
        body[144..].copy_from_slice(&[0, 2, 0, 2, 0, 1]);
        let conn = ConnId(3);
        match Pes2009Profile::new().parse(conn, &packet(ids::ROOM_CREATE, body)) {
            Parsed::Command(Command::Batch(cmds)) => assert_eq!(
                cmds,
                vec![
                    Command::CreateRoom {
                        conn,
                        name: "Room".into(),
                        password: Some("pwd".into()),
                        capacity: None
                    },
                    Command::SetRoomOptions {
                        conn,
                        options: vec![0, 2, 0, 2, 0, 1],
                        friendly: true
                    },
                    Command::RequestPeerAddresses { conn },
                ]
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_peer_check_report_and_the_match_report_get_no_reply() {
        let profile = Pes2009Profile::new();
        assert!(matches!(
            profile.parse(ConnId(1), &packet(ids::ROOM_SET_OWNER, vec![0; 64])),
            Parsed::Consumed
        ));
        assert!(matches!(
            profile.parse(ConnId(1), &packet(MATCH_REPORT, vec![0; 256])),
            Parsed::Consumed
        ));
    }

    #[test]
    fn a_refused_match_end_still_answers_0x4384() {
        let mut out = PacketBuf::new();
        Pes2009Profile::new().render(
            &Message::Rejected {
                operation: pes_world::command::Operation::EndMatch,
                reason: pes_world::command::Reject::NotInRoom,
            },
            &mut out,
        );
        let sent: Vec<(u16, usize)> = out.iter().map(|(id, b)| (id, b.len())).collect();
        assert_eq!(sent, vec![(ids::MATCH_POINTS, pes2009::MATCH_POINTS_LEN)]);
    }

    #[test]
    fn the_demo_chat_is_answered_with_a_status_and_relayed_to_the_room() {
        let profile = Pes2009Profile::new();
        let mut body = vec![3u8];
        body.extend_from_slice(&[0x11; 64]);
        let chat = packet(pes2009::DEMO_CHAT, body.clone());
        let mut out = PacketBuf::new();
        assert!(profile.handle_directly(&chat, &mut out));
        let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
        assert_eq!(sent, vec![(0x4411, vec![0, 0, 0, 0])]);
        match profile.side_effect(ConnId(1), &chat) {
            Some(Command::RelayToRoom {
                conn,
                channel,
                body: relayed,
            }) => {
                assert_eq!((conn, channel), (ConnId(1), 0x4410));
                assert_eq!(relayed, body);
            }
            other => panic!("expected a relay, got {other:?}"),
        }

        let signal = packet(pes2009::DEMO_SIGNAL, vec![0, 0, 0, 5]);
        let mut out = PacketBuf::new();
        assert!(profile.handle_directly(&signal, &mut out));
        assert_eq!(out.iter().next().map(|(id, _)| id), Some(0x4421));
        assert!(matches!(
            profile.side_effect(ConnId(1), &signal),
            Some(Command::RelayToRoom {
                channel: 0x4420,
                ..
            })
        ));
        // A body of the wrong size is still answered and relayed to no one.
        let short = packet(pes2009::DEMO_CHAT, vec![0; 10]);
        assert!(profile.side_effect(ConnId(1), &short).is_none());
    }

    #[test]
    fn the_demo_chat_pushes_carry_the_chat_and_an_empty_signal() {
        let profile = Pes2009Profile::new();
        let mut body = vec![3u8];
        body.extend_from_slice(&[0x11; 64]);
        let mut out = PacketBuf::new();
        profile.render(
            &Message::RoomRelayed {
                channel: 0x4410,
                body: body.clone(),
            },
            &mut out,
        );
        profile.render(
            &Message::RoomRelayed {
                channel: 0x4420,
                body: vec![0, 0, 0, 5],
            },
            &mut out,
        );
        let sent: Vec<(u16, Vec<u8>)> = out.iter().map(|(id, b)| (id, b.to_vec())).collect();
        assert_eq!(sent, vec![(0x4412, body), (0x4422, vec![])]);
    }
}
