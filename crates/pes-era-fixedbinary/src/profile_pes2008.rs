//! PES 2008's profile.
//!
//! PES 2008 reads most of its replies in PES6's layouts and shares some of PES
//! 2009's ids and behaviours (the gate's `0x2300`, the five-byte join reply,
//! the four-byte markers around a room's peer records, the room creator's
//! `0x4346`/`0x4347`/`0x4348` run, invitations on `0x4c..`). So this wraps
//! [`Pes2009Profile`], which already delegates to PES6's profile, and picks
//! per message: PES6's encoder, PES 2009's, or one of [`crate::pes2008`]'s.
//! Each choice is READ from the client's parser for the reply; see
//! `crate::pes2008` for the addresses.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_proto::{Framing, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::Message;
use pes_world::ConnId;

use crate::profile_pes2009::{GateHook, Pes2009Profile};
use crate::{ids, pes2008, pes2009, status_body, STATUS_OK};

/// `0x4377`'s state at the end of a match. See `parse`.
const MATCH_OVER: u8 = 6;
/// Second byte of a two-byte `0x6090`: the kick is a shoot-out kick (OBSERVED).
const SHOOTOUT_KICK_CLASS: u8 = 5;

/// The parked request that carries an accepted invitation's room.
const ACCEPT_REQUEST: &str = "pes2008 invitation accepted";
/// Added to the room id so a parked value is never `UNCORRELATED`.
const ACCEPT_MARK: i64 = 1 << 40;

/// The parked request that says the next lobby user list answers `0x4c10`.
/// The same World message answers `0x4210`, so this key is parked by both
/// requests and only `0x4c10` gives it a value.
const USERS_REQUEST: &str = "pes2008 user list";
/// The value `0x4c10` parks under [`USERS_REQUEST`].
const GAMER_LIST_MARK: i64 = 1 << 41;

/// PES 2008.
#[derive(Clone, Debug)]
pub struct Pes2008Profile {
    nine: Pes2009Profile,
    /// Each room's owner, from the room records this profile has rendered,
    /// for the `0x434c` a room's peer run carries (see `render`). Keyed by
    /// room, so it holds whichever connection a message is rendered for.
    owners: Arc<Mutex<HashMap<i32, i32>>>,
}

impl Default for Pes2008Profile {
    fn default() -> Self {
        Self::new()
    }
}

impl Pes2008Profile {
    pub fn new() -> Self {
        Self {
            nine: Pes2009Profile::for_title(Title::Pes2008),
            owners: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// See [`Pes2009Profile::unsigned`].
    pub fn unsigned(mut self) -> Self {
        self.nine = self.nine.unsigned();
        self
    }

    /// See [`Pes2009Profile::with_login_gate`].
    pub fn with_login_gate(mut self, gate: pes_identity::LoginGate) -> Self {
        self.nine = self.nine.with_login_gate(gate);
        self
    }

    /// See [`Pes2009Profile::with_access`].
    pub fn with_access(mut self, policy: std::sync::Arc<crate::access::AccessPolicy>) -> Self {
        self.nine = self.nine.with_access(policy);
        self
    }

    /// See [`Pes2009Profile::with_source`].
    pub fn with_source(mut self, source: std::net::IpAddr) -> Self {
        self.nine = self.nine.with_source(source);
        self
    }

    /// See [`Pes2009Profile::with_lobby_offset`].
    pub fn with_lobby_offset(mut self, offset: u16) -> Self {
        self.nine = self.nine.with_lobby_offset(offset);
        self
    }

    /// See [`Pes2009Profile::with_gate`].
    pub fn with_gate(mut self, gate: GateHook) -> Self {
        self.nine = self.nine.with_gate(gate);
        self
    }
}

impl Pes2008Profile {
    fn note_owner(&self, detail: &pes_world::model::RoomDetail) {
        if let Some(owner) = detail.occupants.iter().find(|o| o.is_owner) {
            self.owners
                .lock()
                .expect("no panic holds this lock")
                .insert(detail.id.get(), owner.profile.get());
        }
    }
}

impl TitleProfile for Pes2008Profile {
    fn framing(&self) -> &Framing {
        self.nine.framing()
    }

    fn variant(&self) -> Title {
        Title::Pes2008
    }

    fn describe(&self, id: u16) -> &'static str {
        self.nine.describe(id)
    }

    fn render(&self, message: &Message, out: &mut PacketBuf) {
        let six = &self.nine.inner;
        match message {
            // READ: three 66-byte slots after the status (0xb04f50), PES6's.
            Message::ProfileList(_) => six.render(message, out),
            // READ: PES6's 396 bytes (0xb04dc0).
            Message::ProfileSelected { .. } => six.render(message, out),
            // `0x4101` alone, as PES 2009's replay answers `0x4100`; the
            // client asks for `0x4103` with `0x4102`.
            Message::LobbyProfileSelected(profile) => {
                *self.nine.me.lock().expect("no panic holds this lock") = Some((**profile).clone());
                out.push(
                    ids::PROFILE_SELECT_LOBBY_REPLY,
                    &pes2008::profile_confirm_body(profile),
                )
            }
            Message::PlayerRecord(record) => {
                out.push(0x3071, &status_body(STATUS_OK));
                for row in pes2008::match_result_rows(record) {
                    out.push(0x3072, &row);
                }
                out.push(0x3073, &status_body(STATUS_OK));
            }
            Message::ProfileDetail(profile) => out.push(
                ids::PROFILE_SELECT_LOBBY_INFO,
                &pes2008::profile_detail_body(profile),
            ),
            // READ (0xb0c6b0): a `u16` count and PES6's 35-byte records, at
            // most ten kept.
            Message::LobbyList(lobbies) => out.push(
                0x4201,
                &crate::lobby_list_body(&lobbies[..lobbies.len().min(pes2009::MAX_LOBBIES)]),
            ),
            // The lobby the player was put in on `0x4100` is this server's,
            // not the client's: it asked for none of these.
            Message::LobbyJoined { .. }
            | Message::LobbyOccupantArrived { .. }
            | Message::LobbyOccupantLeft { .. } => {}
            Message::LobbyUserList { users, seated } => {
                out.push(0x4211, &status_body(STATUS_OK));
                let rows = users
                    .iter()
                    .map(|u| pes2008::player_record(u, crate::seated_room(seated, u.id)))
                    .collect();
                for packet in crate::groups::chunk_rows(rows, pes2008::PLAYERS_PER_PACKET) {
                    out.push(0x4212, &packet);
                }
                out.push(0x4213, &status_body(STATUS_OK));
            }
            Message::LobbyOccupantMoved {
                profile,
                room,
                seated,
            } => out.push(
                ids::LOBBY_USER_MOVED,
                &pes2008::player_record(profile, if *seated { room.get() } else { 0 }),
            ),
            Message::RoomList(rooms) => {
                out.push(0x4301, &status_body(STATUS_OK));
                for room in rooms {
                    self.note_owner(room);
                    out.push(0x4302, &pes2008::room_list_record(room));
                }
                out.push(0x4303, &status_body(STATUS_OK));
            }
            Message::RoomUpdated(detail) => {
                self.note_owner(detail);
                out.push(0x4306, &pes2008::room_state_record(detail));
                crate::write_room_closed(out, detail);
            }
            // READ: PES6's 79-byte `0x4330` (0xb09af0) and 75-byte `0x4347`
            // (0xb09400), and four-byte `0x4346`/`0x4348` (0xb0d2a0,
            // 0xb0d180), PES 2009's markers.
            Message::PeerAddresses {
                peers,
                arrived: Some(joiner),
                ..
            } if peers.iter().any(|p| p.profile == *joiner) => {
                let peer = peers
                    .iter()
                    .find(|p| p.profile == *joiner)
                    .expect("checked by the guard");
                out.push(ids::PEER_ADDR_NOTIFY, &crate::peer_notify_body(peer));
            }
            // The room's owner goes between the records and `0x4348`. READ:
            // a joiner's join step (0xb1aaa3, state 10) waits for a member
            // flagged as the owner (member offset 0xb6) whose peer link is up,
            // and only `0x434c` flags another player (0xb091a0 sets the flag
            // where the id matches); `0x4346` and `0x4321` clear the members.
            // `0x434c` also re-sorts the members, owner first (0xb06e30), and
            // `0x4348` builds the peer table in member order (0xb0d180), so it
            // has to come before `0x4348`. Without it a joiner sat on
            // "Accessing." with the peer link up (OBSERVED, 2026-10-08).
            Message::PeerAddresses { room, peers, .. } => {
                out.push(ids::PEER_ADDR_BEGIN, &status_body(STATUS_OK));
                for peer in peers {
                    out.push(ids::PEER_ADDR_RECORD, &crate::peer_record_body(peer));
                }
                let owner = self
                    .owners
                    .lock()
                    .expect("no panic holds this lock")
                    .get(&room.get())
                    .copied();
                if let Some(owner) = owner {
                    out.push(ids::ROOM_OWNER_NOTIFY, &owner.to_be_bytes());
                }
                out.push(ids::PEER_ADDR_END, &status_body(STATUS_OK));
            }
            // READ: PES6's four six-byte entries (0xb07d10) and six bytes
            // (0xb07e40).
            Message::ParticipationChanged { .. } | Message::ParticipationAcknowledged { .. } => {
                six.render(message, out)
            }
            // The client asked for none of these: its match starts on its
            // own `0x4369` and its players sync over their own link (the
            // joiner reached team selection with neither, OBSERVED).
            Message::MatchStarting { .. }
            | Message::MatchStartAcknowledged
            | Message::SidesAssigned { .. } => {}
            Message::QuickMatchRelayed {
                kind: pes_world::command::QuickMatchRelay::Sides,
                ..
            } => {}
            // Quick match. READ: `0x6021` and `0x6022` are a status alone
            // (0xb06de0, 0xb06d90), and `0x6031` completes the step (see
            // `pes2008::quick_record_body`).
            Message::QuickMatchSearching => {
                out.push(ids::QUICK_GAME_SEARCH_REPLY, &status_body(STATUS_OK))
            }
            Message::QuickMatchPaired { .. } => {
                out.push(ids::QUICK_GAME_FOUND, &status_body(STATUS_OK))
            }
            Message::QuickMatchRoom {
                opponent: Some(o), ..
            } => out.push(
                ids::QUICK_GAME_RESULT,
                &pes2008::quick_record_body(
                    o.first,
                    &o.member.profile,
                    &o.member.addresses,
                    o.own.primary.port,
                ),
            ),
            Message::QuickMatchRoom { opponent: None, .. } => out.push(
                ids::QUICK_GAME_RESULT,
                &crate::QUICK_MATCH_NO_ROOM.to_be_bytes(),
            ),
            Message::QuickMatchEnded {
                participants,
                lines,
            } => out.push(
                ids::QUICK_MATCH_POINTS,
                &pes2008::quick_points_body(participants, lines),
            ),
            Message::MatchExited {
                participants,
                lines,
            } => out.push(
                ids::MATCH_POINTS,
                &pes2008::match_points_body(participants, lines),
            ),
            Message::Rejected {
                operation: pes_world::command::Operation::EndMatch,
                reason,
            } => {
                let mut body = status_body(crate::error_code(*reason)).to_vec();
                body.resize(pes2008::MATCH_POINTS_LEN, 0);
                out.push(ids::MATCH_POINTS, &body);
            }
            // READ from the reply router (0xc24xxx): `0x4c21`, whose parser
            // reads nothing (0xb061fa), sets the flag at network-state offset
            // 0x511b0 that sends the client's menu loop (0xb1c045) to fetch
            // its invitation list with `0x4c00`, so it is the invited
            // player's notice, not a reply to the inviter. The inviter's
            // `0x4c20` is answered on `0x4c22` and `0x4c23`, a `u32` status
            // each (0xb061a0, 0xb06150); which of the two ends its step is
            // not read, so both are sent.
            Message::RoomInvitationReceived(_) => out.push(0x4c21, &[]),
            Message::Accepted {
                operation: pes_world::command::Operation::InviteToRoom,
            } => {
                out.push(0x4c22, &status_body(STATUS_OK));
                out.push(0x4c23, &status_body(STATUS_OK));
            }
            Message::Rejected {
                operation: pes_world::command::Operation::InviteToRoom,
                reason,
            } => {
                let code = status_body(crate::error_code(*reason));
                out.push(0x4c22, &code);
                out.push(0x4c23, &code);
            }
            Message::RoomInvitations(list) => {
                out.push(0x4c01, &status_body(STATUS_OK));
                if !list.is_empty() {
                    let entries: Vec<u8> = list
                        .iter()
                        .take(10)
                        .flat_map(pes2008::invitation_entry)
                        .collect();
                    out.push(0x4c02, &entries);
                }
                out.push(0x4c03, &status_body(STATUS_OK));
            }
            _ => self.nine.render(message, out),
        }
    }

    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        match packet.id {
            // PES 2008 has no lobby list: its menu goes straight to rooms,
            // quick match and the rest (OBSERVED, 2026-10-08), and it never
            // sends `0x4202` (READ, the message table). Its `0x4100` carries
            // what PES6's `0x4202` does, the player's two addresses, after
            // the profile slot and two bytes (OBSERVED: `00 00 00`, then
            // `192.168.0.149` padded to 16 and port 5739, twice, then `10 00
            // 00`). So it selects the profile and puts the player in this
            // title's one lobby, where the World keeps rooms (CHOSEN).
            ids::PROFILE_SELECT_LOBBY => {
                let Some(&slot) = packet.body.first() else {
                    return Parsed::Malformed;
                };
                let reported = packet
                    .body
                    .get(2..)
                    .and_then(crate::parse_lobby_select)
                    .map(|(_, a)| a)
                    .unwrap_or_default();
                Parsed::Command(pes_world::Command::Batch(vec![
                    pes_world::Command::SelectProfileSlot { conn, slot },
                    pes_world::Command::JoinLobbyReportingAddresses {
                        conn,
                        lobby: pes_world::ids::LobbyId(self.nine.lobby_offset.saturating_add(1)),
                        addresses: crate::profile_pes2009::resolve_addresses(
                            reported,
                            self.nine.source,
                        ),
                    },
                ]))
            }
            // A 128-byte name and nine option bytes, no password (see
            // `pes2008::parse_create_room`). The creator is sent its own peer
            // record run, as PES 2009's is.
            ids::ROOM_CREATE => match pes2008::parse_create_room(&packet.body) {
                // The third option byte is 1 for a room created from the
                // Friendly Match Menu (OBSERVED `0a 02 01 ...`; INFERRED to be
                // the match type, as the room search's first byte is 0 for
                // ranking and 1 for friendly, 0xb1ae36), so its matches are
                // recorded unranked.
                Some((name, options)) => Parsed::Command(pes_world::Command::Batch(vec![
                    pes_world::Command::CreateRoom {
                        conn,
                        name,
                        password: None,
                        capacity: None,
                    },
                    pes_world::Command::SetRoomOptions {
                        conn,
                        friendly: options.get(2) == Some(&1),
                        options,
                    },
                    pes_world::Command::RequestPeerAddresses { conn },
                ])),
                None => Parsed::Malformed,
            },
            // The owner's `0x4369` is the match start: PES 2008 sends no
            // `0x4360` (READ, the message table), and the owner sends this
            // once both players have readied, with the two players' profile
            // ids, home then away (OBSERVED, 2026-10-08: `00 00 00 0f 00 00
            // 00 10` from the owner, then both clients went to team
            // selection). PES6's is four eight-byte slots.
            ids::PLAYER_SETTINGS_SET if packet.body.len() >= 8 => {
                let b = &packet.body;
                let home = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                let away = i32::from_be_bytes([b[4], b[5], b[6], b[7]]);
                let slot = |profile: i32, side| pes_world::command::SideAssignment {
                    profile: pes_world::ids::ProfileId(profile),
                    side,
                    leader: false,
                };
                Parsed::Command(pes_world::Command::Batch(vec![
                    pes_world::Command::StartMatch { conn },
                    pes_world::Command::AssignSides {
                        conn,
                        slots: vec![
                            slot(home, pes_world::model::Side::Home),
                            slot(away, pes_world::model::Side::Away),
                        ],
                        request: b.to_vec(),
                    },
                ]))
            }
            // Sent with no reply routed (READ: the client has no parser for
            // `0x7171`, `0x7181` or `0x71a1`). OBSERVED 2026-10-08 over a whole
            // room match: the owner sends `0x7170` (empty) and `0x71a0` (`00
            // 01`) at kickoff and nothing at half time, and both players send
            // `0x7180` (empty) on their way back to the room. `0x7170` is taken
            // as the kickoff (INFERRED from when it comes), so the World's
            // match is under way; the others are taken without a reply.
            0x7170 => Parsed::Command(pes_world::Command::ReportMatchState {
                conn,
                playing: true,
                state: crate::MATCH_STATE_FIRST_HALF,
            }),
            0x7180 | 0x71a0 => Parsed::Consumed,
            // The quick match's own: `0x6140` (empty) and `0x6160` (`00 01`)
            // at kickoff from the first seat, as `0x7170`/`0x71a0` in a room
            // (OBSERVED 2026-10-08); none of `0x6121`..`0x6161` is routed
            // (READ, the message table, bar `0x6121` read as a status).
            0x6140 => Parsed::Command(pes_world::Command::ReportQuickMatch {
                conn,
                report: pes_world::command::QuickMatchReport::State {
                    playing: true,
                    state: crate::MATCH_STATE_FIRST_HALF,
                },
            }),
            0x6120 | 0x6130 | 0x6150 | 0x6160 => Parsed::Consumed,
            // A scored shoot-out kick is the two-byte form, side then class 5
            // (OBSERVED 2026-10-31: `01 05`, `00 05`, `01 05` from one client
            // in a 0-0 match that went to penalties; the client's rating
            // screen then gave the win to the side with two). Missed kicks
            // sent nothing. The goals of play are the six-byte form.
            ids::QUICK_MATCH_GOAL
                if packet.body.len() == 2 && packet.body[1] == SHOOTOUT_KICK_CLASS =>
            {
                Parsed::Command(pes_world::Command::ReportQuickMatch {
                    conn,
                    report: pes_world::command::QuickMatchReport::ShootoutGoal {
                        side: if packet.body[0] == 0 {
                            pes_world::model::Side::Home
                        } else {
                            pes_world::model::Side::Away
                        },
                    },
                })
            }
            // As `0x4377` in a room: 6 is the end (INFERRED from the room).
            ids::QUICK_MATCH_STATE if packet.body.first() == Some(&MATCH_OVER) => {
                Parsed::Command(pes_world::Command::ReportQuickMatch {
                    conn,
                    report: pes_world::command::QuickMatchReport::State {
                        playing: false,
                        state: crate::MATCH_STATE_FINISHED,
                    },
                })
            }
            // Eight bytes, the two profile ids as in a room's `0x4369`
            // (OBSERVED `00 00 00 10 00 00 00 0f` from the first seat); PES6's
            // is sixteen. Relayed as the World relays PES6's; the relay
            // itself is not sent (see `render`).
            ids::QUICK_MATCH_SIDES if packet.body.len() >= 8 => {
                Parsed::Command(pes_world::Command::RelayQuickMatch {
                    conn,
                    kind: pes_world::command::QuickMatchRelay::Sides,
                    body: packet.body[..8].to_vec(),
                })
            }
            // The owner's only `0x4377` in that match was `06`, as the result
            // screen came up after extra time with no penalties (OBSERVED), so
            // 6 is the end of the match here, where PES6's is 10 (INFERRED);
            // the World records the result on it.
            ids::MATCH_STATE_UPDATE if packet.body.first() == Some(&MATCH_OVER) => {
                Parsed::Command(pes_world::Command::ReportMatchState {
                    conn,
                    playing: false,
                    state: crate::MATCH_STATE_FINISHED,
                })
            }
            // Accepting an invitation: the room id, the inviter's profile id
            // and the server-list tail, the invitation entry's own fields
            // (OBSERVED 2026-10-08: `00000001 0000000f 012c`). Answered with
            // the room's list record (see `pes2008::INVITATION_ACCEPT_REPLY`).
            pes2008::INVITATION_ACCEPT if packet.body.len() < 4 => Parsed::Malformed,
            pes2008::INVITATION_ACCEPT => {
                let _room = i32::from_be_bytes([
                    packet.body[0],
                    packet.body[1],
                    packet.body[2],
                    packet.body[3],
                ]);
                Parsed::Command(pes_world::Command::ListRooms { conn })
            }
            // The Invite menu's list of players. The World has no notion of
            // who a player may invite, so it is the lobby's players not in a
            // room (CHOSEN); see `render_with`.
            pes2008::GAMER_LIST => Parsed::Command(pes_world::Command::ListLobbyUsers { conn }),
            _ => self.nine.parse(conn, packet),
        }
    }

    fn unhandled_reply(&self, key: &RequestKey) -> Option<UnhandledReply> {
        self.nine.unhandled_reply(key)
    }

    // The World's messages render through the dispatcher's profile, not the
    // connection's own, so which room an accepted invitation named travels as
    // the connection's parked request. A plain room search clears it.
    fn park(&self, packet: &Packet) -> Option<pes_runtime::Park> {
        match packet.id {
            pes2008::INVITATION_ACCEPT if packet.body.len() >= 4 => {
                let room = i32::from_be_bytes([
                    packet.body[0],
                    packet.body[1],
                    packet.body[2],
                    packet.body[3],
                ]);
                Some(pes_runtime::Park {
                    command: ACCEPT_REQUEST.into(),
                    correlation: ACCEPT_MARK + i64::from(room),
                })
            }
            ids::ROOM_LIST_GET => Some(pes_runtime::Park {
                command: ACCEPT_REQUEST.into(),
                correlation: pes_runtime::UNCORRELATED,
            }),
            pes2008::GAMER_LIST => Some(pes_runtime::Park {
                command: USERS_REQUEST.into(),
                correlation: GAMER_LIST_MARK,
            }),
            ids::LOBBY_USER_LIST_GET => Some(pes_runtime::Park {
                command: USERS_REQUEST.into(),
                correlation: pes_runtime::UNCORRELATED,
            }),
            _ => self.nine.park(packet),
        }
    }

    fn correlation(
        &self,
        parked: &pes_runtime::Parked,
        message: &Message,
    ) -> pes_runtime::Correlation {
        match message {
            Message::RoomList(_) => parked
                .get(ACCEPT_REQUEST)
                .unwrap_or(pes_runtime::UNCORRELATED),
            Message::LobbyUserList { .. } => parked
                .get(USERS_REQUEST)
                .unwrap_or(pes_runtime::UNCORRELATED),
            _ => self.nine.correlation(parked, message),
        }
    }

    fn render_with(
        &self,
        correlation: pes_runtime::Correlation,
        message: &Message,
        out: &mut PacketBuf,
    ) {
        if let (Message::LobbyUserList { users, seated }, GAMER_LIST_MARK) = (message, correlation)
        {
            // READ (0xc244a0): `0x4c11` is a status the list is copied on,
            // `0x4c12` carries the records (twenty at most, ten kept by the
            // menu) and `0x4c13` ends the sequence.
            let free: Vec<_> = users
                .iter()
                .filter(|u| crate::seated_room(seated, u.id) == 0)
                .take(10)
                .collect();
            out.push(0x4c11, &status_body(STATUS_OK));
            if !free.is_empty() {
                let rows: Vec<u8> = free.into_iter().flat_map(pes2008::gamer_record).collect();
                out.push(0x4c12, &rows);
            }
            out.push(0x4c13, &status_body(STATUS_OK));
            return;
        }
        if let (Message::RoomList(rooms), true) = (message, correlation >= ACCEPT_MARK) {
            let wanted = (correlation - ACCEPT_MARK) as i32;
            match rooms.iter().find(|r| r.id.get() == wanted) {
                Some(room) => {
                    self.note_owner(room);
                    let mut body = status_body(STATUS_OK).to_vec();
                    body.extend_from_slice(&pes2008::room_list_record(room));
                    out.push(pes2008::INVITATION_ACCEPT_REPLY, &body);
                }
                None => out.push(
                    pes2008::INVITATION_ACCEPT_REPLY,
                    &status_body(crate::error_code(pes_world::command::Reject::NoSuchRoom)),
                ),
            }
            return;
        }
        if correlation == crate::ROOM_BY_CREATE && matches!(message, Message::RoomJoined { .. }) {
            out.push(ids::ROOM_CREATE_REPLY, &status_body(STATUS_OK));
            return;
        }
        self.render(message, out)
    }

    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        match packet.id {
            // PES6's `0x3121` then `0x3123`. The reply router completes the
            // `0x3120` step on `0x3123` (READ: it sets the step's flag with
            // status 0) and on a `0x3121` only when that carries a nonzero
            // status, so both are needed. No dispatcher parses `0x3123`, which
            // is why the message table does not list it.
            pes2009::LOGIN_3120 => self.nine.inner.handle_directly(packet, out),
            pes2009::GATE_2300 => {
                out.push(0x2301, &pes2008::gate_2301_body());
                true
            }
            // Answered from the World, in `parse`.
            pes2008::GAMER_LIST => false,
            _ => self.nine.handle_directly(packet, out),
        }
    }

    fn side_effect(&self, conn: ConnId, packet: &Packet) -> Option<pes_world::Command> {
        self.nine.side_effect(conn, packet)
    }
}
