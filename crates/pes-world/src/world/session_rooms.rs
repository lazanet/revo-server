//! Session rooms: a community's waiting room for a match. What one is, and
//! what is observed and inferred about it, is in `crate::session_room`.
//!
//! A session room is a room of a lobby with no occupants while its members
//! wait: they hold seats in it (`Room::reserved`), as a quick match pairing's
//! players do, so it is not swept away as empty. The session's own state (who
//! is in, the owner, sides, who is ready) is kept beside it in the lobby,
//! keyed by the room. Once everyone is ready the members are seated in the
//! room as its occupants, in its lobby, and the session goes on beside it:
//! its members' entries are the session's (they set the match up, below),
//! while the match itself is reported, played and recorded through the room
//! path.
//!
//! CHOSEN, because the client does not say:
//! - The room is opened in the lobby its first member is in, or the first
//!   lobby of that member's title when the member is in none (the network
//!   menus, where the session overlay is opened, are outside any lobby).
//! - A join is matched into a waiting room opened for the same community and
//!   kind of match that has a seat left, the oldest first, and only when
//!   nobody in it refuses to be matched with the joiner; a circle of friends
//!   also needs the joiner to be the owner's friend. Otherwise it opens one.
//! - Sides follow the client's own rule until a member picks one: members
//!   ordered owner first and then by player id (the order the client sorts
//!   its copy of the list into, `0x535820`, owner first and then by the
//!   record's `+0x74`), home and away alternating; a team-rank match puts
//!   everyone at home (`0x5382f0`, sub-state 5, `0x53885b`). A member picks
//!   a side by its `CMD_ENTRY_GAME`, and in a multi-player free match also
//!   from the session screen (`CMD_SET_GAMESIDE`, sent only when the
//!   session's kind is `TEAM_FREE_MATCH`, `0x5d6820`); either is
//!   [`crate::Command::ChooseSessionSide`].
//! - The owner leaving hands the room to the member who joined next.
//! - Seating needs no message. OBSERVED live (2026-10-02): after
//!   `CMD_WATCH_READY_START_SESSION` the client asks for nothing; it sends
//!   neither `CMD_JOIN_ROOM` nor `CMD_REQWATCHL_ROOMPLAYERLIST_NTL`.
//! - The session's owner owns the room.
//! - The match is set up once every member has entered, and entering again
//!   is needed for the next one. What is read (`docs/pes2013-match-entry.md`,
//!   section 5): the screen after everyone is ready is the session scene
//!   (`0x5d7850`), whose Start Match sends `CMD_ENTRY_GAME` (`0x61bc50`) and
//!   reads only `result` back (`0x61ba60`), and which leaves for the match
//!   (`0x5d6130`) only when the session state it was pushed is `SETENV`
//!   (`0x535000`, stored by `0x536940` from `CMD_WATCH_ROOMSTATE_SESSION`).
//!   Nothing on that screen registers `CMD_WATCH_ENTRY_GAME` (its only
//!   registration is the lobby room scene's, `0x622b77`), so an entry is
//!   answered without the room path's pushes.
//! - The room is listed only to its members until somebody is in it.
//! - A match played in a session's room counts for every member, each on the
//!   side the member list shows it on: the host's reported sides name one
//!   leader per side, and the session's other members are recorded with
//!   them (`World::session_sides`). A multi-player free match (OBSERVED:
//!   `TEAM_FREE_MATCH`, up to eight members, each choosing a side) is
//!   recorded so, every member taking its side's result. A side no member
//!   is on is the COM's (OBSERVED live, 2026-10-02: both members at HOME,
//!   the client filled AWAY with the COM and the host's env named no AWAY
//!   leader), recorded as `records::COM`. Whether Konami's server counted
//!   every member is not known.

//!
//! Test only, off by default (`World::set_phantom_session_members`, the
//! server's `[pes2013] phantom_session_members`): a community
//! `TEAM_RANK_MATCH` session gets one phantom member when it is opened. READ:
//! the client's Start Session refuses fewer than two entries in its member
//! vector (`0xb50bb0`, count `0x535a00`), filled from the
//! `CMD_REQWATCHL_ROOMPLAYERLIST_SESSION` list (`0x537bc0` -> `0x53c1a0`), so
//! an Inter Community Match otherwise needs two consoles per community. The
//! phantom is listed last, at home, counts as a seat for every member count,
//! and is always ready and always entered; it is in no lobby and has no
//! connection. CHOSEN: its pid is [`PHANTOM_PID_BASE`] plus the room id, its
//! name [`PHANTOM_NAME`], its addresses all zero with the owner's NAT type,
//! and a match does not record it (`World::session_sides` leaves it out).

use super::{Room, World};
use crate::command::{Message, NoticeChannel, Outcome};
use crate::ids::{ConnId, LobbyId, ProfileId, RoomId};
use crate::model::{MatchState, Participation, RejectList, Side};
use crate::session_room::{
    SessionKey, SessionKind, SessionMember, SessionPhase, SessionRefusal, SessionRequest,
    SessionRoomUpdate, MIN_MEMBERS,
};

/// The first phantom member's pid; each session's phantom adds its room id.
/// CHOSEN, far above any pid the World hands out.
pub const PHANTOM_PID_BASE: i32 = 0x7f00_0000;

/// What a phantom member is called. CHOSEN.
pub const PHANTOM_NAME: &str = "Phantom";

/// One member's seat.
#[derive(Debug, Clone, Copy)]
pub(super) struct Seat {
    conn: ConnId,
    /// Picked by the member (`Command::ChooseSessionSide`); `None` follows
    /// the default rule.
    side: Option<Side>,
    ready: bool,
    /// Entered the match since it was last set up.
    entered: bool,
}

#[derive(Debug)]
pub(super) struct SessionRoom {
    room: RoomId,
    key: SessionKey,
    owner: ConnId,
    /// In the order they joined.
    seats: Vec<Seat>,
    phase: SessionPhase,
    /// The away team's session room, while its members are seated in this
    /// one for an Inter Community Match (`World::pair_session_teams`).
    rival: Option<RoomId>,
    /// Test only: one phantom member, always ready and entered. See the
    /// module's last section.
    phantom: bool,
}

impl SessionRoom {
    /// Members, the phantom included.
    fn headcount(&self) -> usize {
        self.seats.len() + usize::from(self.phantom)
    }

    fn everyone_ready(&self) -> bool {
        self.headcount() >= MIN_MEMBERS && self.seats.iter().all(|seat| seat.ready)
    }
}

fn update(u: SessionRoomUpdate) -> Message {
    Message::SessionRoom(u)
}

fn refused(conn: ConnId, request: SessionRequest, reason: SessionRefusal) -> Outcome {
    Outcome::send(conn, update(SessionRoomUpdate::Refused { request, reason }))
}

impl World {
    /// The session room `conn` holds a seat in.
    pub(super) fn session_room_of(&self, conn: ConnId) -> Option<(LobbyId, RoomId)> {
        self.lobbies.iter().find_map(|l| {
            l.session_rooms
                .iter()
                .find(|s| s.seats.iter().any(|seat| seat.conn == conn))
                .map(|s| (l.config.id, s.room))
        })
    }

    fn session(&self, lobby: LobbyId, room: RoomId) -> Option<&SessionRoom> {
        self.lobby(lobby)?
            .session_rooms
            .iter()
            .find(|s| s.room == room)
    }

    fn session_mut(&mut self, lobby: LobbyId, room: RoomId) -> Option<&mut SessionRoom> {
        self.lobby_mut(lobby)?
            .session_rooms
            .iter_mut()
            .find(|s| s.room == room)
    }

    fn seat_conns(&self, lobby: LobbyId, room: RoomId) -> Vec<ConnId> {
        self.session(lobby, room)
            .map(|s| s.seats.iter().map(|seat| seat.conn).collect())
            .unwrap_or_default()
    }

    /// Whether `room` is held by a session, which admits nobody by a join.
    pub(super) fn session_waiting(&self, lobby: LobbyId, room: RoomId) -> bool {
        self.session(lobby, room).is_some()
    }

    /// Whether a session room with nobody in it yet is hidden from `conn`'s
    /// room list.
    pub(super) fn session_room_hidden(&self, lobby: LobbyId, room: RoomId, conn: ConnId) -> bool {
        let Some(s) = self.session(lobby, room) else {
            return false;
        };
        let empty = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .is_none_or(|r| r.occupants.is_empty());
        empty && !s.seats.iter().any(|seat| seat.conn == conn)
    }

    /// The members as every member is shown them, in the client's own order.
    fn session_members(&self, lobby: LobbyId, room: RoomId) -> Vec<SessionMember> {
        let Some(s) = self.session(lobby, room) else {
            return Vec::new();
        };
        let mut seats: Vec<(ProfileId, Seat)> = s
            .seats
            .iter()
            .filter_map(|seat| Some((self.profile_of(seat.conn)?.id, *seat)))
            .collect();
        seats.sort_by_key(|(pid, seat)| (seat.conn != s.owner, pid.0 as u32));
        let mut members: Vec<SessionMember> = seats
            .iter()
            .enumerate()
            .filter_map(|(i, (_, seat))| {
                let session = self.sessions.get(&seat.conn)?;
                let default = if s.key.kind == SessionKind::TeamRankMatch || i % 2 == 0 {
                    Side::Home
                } else {
                    Side::Away
                };
                Some(SessionMember {
                    profile: session.active_profile()?.clone(),
                    addresses: session.addresses.clone(),
                    side: seat.side.unwrap_or(default),
                    owner: seat.conn == s.owner,
                })
            })
            .collect();
        if s.phantom {
            let nat_type = self
                .sessions
                .get(&s.owner)
                .and_then(|x| x.addresses.ntl.as_ref())
                .map_or(0, |n| n.nat_type);
            members.push(phantom_member(room, nat_type));
        }
        members
    }

    fn members_update(&self, lobby: LobbyId, room: RoomId) -> Message {
        self.members_update_without(lobby, room, Vec::new())
    }

    fn members_update_without(
        &self,
        lobby: LobbyId,
        room: RoomId,
        left: Vec<ProfileId>,
    ) -> Message {
        update(SessionRoomUpdate::Members {
            room,
            members: self.session_members(lobby, room),
            left,
        })
    }

    pub(super) fn on_join_session_room(&mut self, conn: ConnId, key: SessionKey) -> Outcome {
        let refuse = |reason| refused(conn, SessionRequest::Join, reason);
        let Some(session) = self.sessions.get(&conn) else {
            return refuse(SessionRefusal::Unavailable);
        };
        let Some(me) = session.active_profile().cloned() else {
            return refuse(SessionRefusal::Unavailable);
        };
        if session.room.is_some()
            || session.quick_match.is_some()
            || self.session_room_of(conn).is_some()
        {
            return refuse(SessionRefusal::AlreadyInRoom);
        }
        let (title, own_lobby) = (session.title, session.lobby);
        let phantom_members = self.phantom_session_members;

        let open = self
            .lobbies
            .iter()
            .filter(|l| l.config.title == title)
            .find_map(|l| {
                l.session_rooms
                    .iter()
                    .find(|s| {
                        s.key == key
                            && s.phase == SessionPhase::Waiting
                            && s.headcount() < usize::from(key.kind.capacity())
                            && s.seats.iter().all(|seat| {
                                self.profile_of(seat.conn).is_some_and(|p| {
                                    !self
                                        .social
                                        .rejects_either(RejectList::Match, p.user, me.user)
                                        && (!key.friends
                                            || seat.conn != s.owner
                                            || self.social.are_friends(p.user, me.user))
                                })
                            })
                    })
                    .map(|s| (l.config.id, s.room))
            });
        if let Some((lobby, room)) = open {
            let others = self.seat_conns(lobby, room);
            if let Some(s) = self.session_mut(lobby, room) {
                s.seats.push(Seat {
                    conn,
                    side: None,
                    ready: false,
                    entered: false,
                });
            }
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.reserved.push(conn);
            }
            let owner = self
                .session(lobby, room)
                .and_then(|s| self.profile_of(s.owner))
                .map_or(ProfileId(0), |p| p.id);
            return Outcome::send(conn, update(SessionRoomUpdate::Joined { room, owner }))
                .with_broadcast(others, self.members_update(lobby, room));
        }

        let lobby = own_lobby
            .filter(|l| self.lobby(*l).is_some_and(|l| l.config.title == title))
            .or_else(|| {
                self.lobbies
                    .iter()
                    .find(|l| l.config.title == title)
                    .map(|l| l.config.id)
            });
        let Some(l) = lobby.and_then(|lobby| self.lobby_mut(lobby)) else {
            return refuse(SessionRefusal::Unavailable);
        };
        if l.rooms.len() >= l.config.max_rooms {
            return refuse(SessionRefusal::Unavailable);
        }
        let room = RoomId(l.next_room_id);
        l.next_room_id += 1;
        let phantom = phantom_members && key.kind == SessionKind::TeamRankMatch && !key.friends;
        l.rooms.push(session_room(
            room,
            me.name.as_str().to_string(),
            key.kind.capacity(),
            conn,
        ));
        l.session_rooms.push(SessionRoom {
            room,
            key,
            owner: conn,
            seats: vec![Seat {
                conn,
                side: None,
                ready: false,
                entered: false,
            }],
            phase: SessionPhase::Waiting,
            rival: None,
            phantom,
        });
        Outcome::send(
            conn,
            update(SessionRoomUpdate::Joined { room, owner: me.id }),
        )
    }

    pub(super) fn on_list_session_members(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.session_room_of(conn) else {
            return refused(conn, SessionRequest::Members, SessionRefusal::NotInSession);
        };
        Outcome::send(conn, self.members_update(lobby, room))
    }

    pub(super) fn on_start_session_room(&mut self, conn: ConnId) -> Outcome {
        let refuse = |reason| refused(conn, SessionRequest::Start, reason);
        let Some((lobby, room)) = self.session_room_of(conn) else {
            return refuse(SessionRefusal::NotInSession);
        };
        let Some(s) = self.session_mut(lobby, room) else {
            return refuse(SessionRefusal::NotInSession);
        };
        if s.owner != conn {
            return refuse(SessionRefusal::NotOwner);
        }
        if s.phase != SessionPhase::Waiting {
            return refuse(SessionRefusal::WrongPhase);
        }
        if s.headcount() < MIN_MEMBERS {
            return refuse(SessionRefusal::TooFewMembers);
        }
        s.phase = SessionPhase::Starting;
        for seat in &mut s.seats {
            seat.ready = false;
        }
        let everyone = self.seat_conns(lobby, room);
        Outcome::send(conn, update(SessionRoomUpdate::StartAccepted))
            .with_broadcast(everyone, update(SessionRoomUpdate::Started))
    }

    pub(super) fn on_ready_session_room(&mut self, conn: ConnId) -> Outcome {
        let refuse = |reason| refused(conn, SessionRequest::Ready, reason);
        let Some((lobby, room)) = self.session_room_of(conn) else {
            return refuse(SessionRefusal::NotInSession);
        };
        let Some(s) = self.session_mut(lobby, room) else {
            return refuse(SessionRefusal::NotInSession);
        };
        if s.phase == SessionPhase::Waiting {
            return refuse(SessionRefusal::WrongPhase);
        }
        if let Some(seat) = s.seats.iter_mut().find(|seat| seat.conn == conn) {
            seat.ready = true;
        }
        Outcome::send(conn, update(SessionRoomUpdate::ReadyAccepted))
            .merged(self.all_ready(lobby, room))
    }

    /// Once every member is ready: tell everyone, and seat them in the room.
    fn all_ready(&mut self, lobby: LobbyId, room: RoomId) -> Outcome {
        let Some(s) = self.session_mut(lobby, room) else {
            return Outcome::default();
        };
        if s.phase != SessionPhase::Starting || !s.everyone_ready() {
            return Outcome::default();
        }
        s.phase = SessionPhase::Started;
        let everyone = self.seat_conns(lobby, room);
        self.seat_session_members(lobby, room);
        Outcome::default().with_broadcast(everyone, update(SessionRoomUpdate::AllReady))
    }

    /// Make a session's members the occupants of its room, in its lobby, as a
    /// join would. A member in another lobby leaves it, as a competition tie's
    /// players do (`World::ensure_room`).
    fn seat_session_members(&mut self, lobby: LobbyId, room: RoomId) {
        let Some(l) = self.lobby_mut(lobby) else {
            return;
        };
        let Some(s) = l.session_rooms.iter().find(|s| s.room == room) else {
            return;
        };
        let members: Vec<ConnId> = s.seats.iter().map(|seat| seat.conn).collect();
        let owner = s.owner;
        if let Some(r) = l.room_mut(room) {
            r.reserved.retain(|c| !members.contains(c));
            r.occupants = members.clone();
            r.owner = Some(owner);
        }
        for conn in members {
            let old = self.sessions.get(&conn).and_then(|x| x.lobby);
            if old != Some(lobby) {
                if let Some(o) = old.and_then(|o| self.lobby_mut(o)) {
                    o.occupants.retain(|c| *c != conn);
                }
                if let Some(l) = self.lobby_mut(lobby) {
                    l.occupants.push(conn);
                }
            }
            if let Some(x) = self.sessions.get_mut(&conn) {
                x.lobby = Some(lobby);
                x.room = Some(room);
            }
        }
    }

    pub(super) fn on_choose_session_side(&mut self, conn: ConnId, side: Side) -> Outcome {
        let Some((lobby, room)) = self.session_room_of(conn) else {
            return Outcome::default();
        };
        if let Some(seat) = self
            .session_mut(lobby, room)
            .and_then(|s| s.seats.iter_mut().find(|seat| seat.conn == conn))
        {
            seat.side = Some(side);
        }
        let everyone = self.seat_conns(lobby, room);
        Outcome::default().with_broadcast(everyone, self.members_update(lobby, room))
    }

    /// What a started session holding `room` was opened for. `None` for any
    /// other room.
    pub(super) fn started_session_key(&self, lobby: LobbyId, room: RoomId) -> Option<SessionKey> {
        let s = self.session(lobby, room)?;
        (s.phase == SessionPhase::Started).then_some(s.key)
    }

    /// Every member of the started session holding `room`, with the side the
    /// member list shows it on. `None` for any other room. A match in a
    /// session's room counts for all of them, each with its side's result.
    pub(super) fn session_sides(
        &self,
        lobby: LobbyId,
        room: RoomId,
    ) -> Option<Vec<(ProfileId, Side)>> {
        let s = self.session(lobby, room)?;
        if s.phase != SessionPhase::Started {
            return None;
        }
        let mut sides: Vec<(ProfileId, Side)> = self
            .session_members(lobby, room)
            .iter()
            .map(|m| (m.profile.id, m.side))
            .collect();
        if let Some(rival) = s.rival {
            sides.extend(
                self.session_members(lobby, rival)
                    .iter()
                    .map(|m| (m.profile.id, Side::Away)),
            );
        }
        sides.retain(|(p, _)| !is_phantom(*p));
        Some(sides)
    }

    /// The away team's session, while it is paired with the started session
    /// holding `room` for an Inter Community Match.
    pub(super) fn rival_session_key(&self, lobby: LobbyId, room: RoomId) -> Option<SessionKey> {
        let rival = self.session(lobby, room)?.rival?;
        Some(self.session(lobby, rival)?.key)
    }

    /// Whether two searching rooms are two Inter Community Match teams that
    /// may meet: both started `TEAM_RANK_MATCH` sessions, of two different
    /// communities and of the same size (a member count each, a phantom
    /// included; CHOSEN, so 1 against 1 and 2 against 2 never mix), neither
    /// already paired. `None` when neither room is a
    /// session's, which the lobby room rule decides; a session's room never
    /// meets a lobby room's team.
    pub(super) fn session_teams_pairable(
        &self,
        lobby: LobbyId,
        a: RoomId,
        b: RoomId,
    ) -> Option<bool> {
        let team = |room| {
            self.session(lobby, room).filter(|s| {
                s.phase == SessionPhase::Started
                    && s.key.kind == SessionKind::TeamRankMatch
                    && s.rival.is_none()
            })
        };
        match (
            self.session(lobby, a).is_some(),
            self.session(lobby, b).is_some(),
        ) {
            (false, false) => None,
            (true, true) => Some(match (team(a), team(b)) {
                (Some(x), Some(y)) => {
                    !x.key.friends
                        && !y.key.friends
                        && x.key.community != y.key.community
                        && (x.headcount() == y.headcount())
                }
                _ => false,
            }),
            _ => Some(false),
        }
    }

    /// Seat the away team's members in the home team's room for the match the
    /// pairing found, keeping each in its own session. Their own room is kept
    /// for them by a reservation, as while a session waits, so they go back
    /// to it after the match ([`Self::return_from_rival`]).
    pub(super) fn pair_session_teams(&mut self, lobby: LobbyId, home: RoomId, away: RoomId) {
        let movers = self.room_occupants(lobby, away);
        let Some(l) = self.lobby_mut(lobby) else {
            return;
        };
        if let Some(r) = l.room_mut(away) {
            r.occupants.retain(|c| !movers.contains(c));
            r.reserved.extend(movers.iter().copied());
        }
        if let Some(r) = l.room_mut(home) {
            r.occupants.extend(movers.iter().copied());
            r.capacity = r
                .capacity
                .max(r.occupants.len().min(u8::MAX as usize) as u8);
        }
        if let Some(s) = l.session_rooms.iter_mut().find(|s| s.room == home) {
            s.rival = Some(away);
        }
        for conn in movers {
            if let Some(x) = self.sessions.get_mut(&conn) {
                x.room = Some(home);
                x.participation = Participation::default();
            }
        }
    }

    /// A member of an away team seated in the home team's room goes back to
    /// its own session's room. Once none of the away team is left there, the
    /// pairing is over. Nothing for anyone else.
    fn return_from_rival(&mut self, conn: ConnId, lobby: LobbyId, own: RoomId) {
        let Some(seated) = self.sessions.get(&conn).and_then(|x| x.room) else {
            return;
        };
        let Some(l) = self.lobby_mut(lobby) else {
            return;
        };
        if seated == own || !l.room(own).is_some_and(|r| r.reserved.contains(&conn)) {
            return;
        }
        let mut emptied = false;
        if let Some(r) = l.room_mut(seated) {
            r.occupants.retain(|c| *c != conn);
            r.entries.retain(|(c, _)| *c != conn);
            r.ready.retain(|c| *c != conn);
            emptied = r.occupants.is_empty() && r.reserved.is_empty();
        }
        if emptied {
            l.rooms.retain(|r| r.id != seated);
        }
        if let Some(r) = l.room_mut(own) {
            r.reserved.retain(|c| *c != conn);
            r.occupants.push(conn);
        }
        if l.room(own).is_some_and(|r| r.reserved.is_empty()) {
            end_rivalry(l, own);
        }
        if let Some(x) = self.sessions.get_mut(&conn) {
            x.room = Some(own);
        }
    }

    /// `CMD_ENTRY_GAME` from a member of a session that has started: the
    /// match's entry. It counts for the room's match as the room path's entry
    /// does, and once every member has entered the match is set up. `None`
    /// for anyone else, whose entry the room path takes.
    pub(super) fn started_session_entry(
        &mut self,
        conn: ConnId,
        participation: Participation,
    ) -> Option<Outcome> {
        let (lobby, room) = self.session_room_of(conn)?;
        if self.session(lobby, room)?.phase != SessionPhase::Started {
            return None;
        }
        let playing = participation == Participation::Playing;
        if let Some(x) = self.sessions.get_mut(&conn) {
            x.participation = participation;
        }
        if playing {
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.entries.retain(|(c, _)| *c != conn);
                r.entries.push((conn, true));
            }
        }
        let s = self.session_mut(lobby, room)?;
        if let Some(seat) = s.seats.iter_mut().find(|seat| seat.conn == conn) {
            seat.entered = playing;
        }
        let everyone = s.headcount() >= MIN_MEMBERS && s.seats.iter().all(|seat| seat.entered);
        if everyone {
            for seat in &mut s.seats {
                seat.entered = false;
            }
        }
        let mut outcome = Outcome::send(
            conn,
            Message::ParticipationAcknowledged {
                requested: playing,
                effective: playing,
                slot: None,
            },
        );
        if everyone {
            outcome = outcome.with_broadcast(
                self.seat_conns(lobby, room),
                update(SessionRoomUpdate::MatchSetup),
            );
        }
        Some(outcome)
    }

    /// A member of a started session is done with its match
    /// (`MatchReport::LeftGame`): its entry ends with it, and it is told the
    /// session is back at its screen. Nothing for anyone else.
    pub(super) fn session_match_left(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.session_room_of(conn) else {
            return Outcome::default();
        };
        let Some(s) = self.session_mut(lobby, room) else {
            return Outcome::default();
        };
        if s.phase != SessionPhase::Started {
            return Outcome::default();
        }
        if let Some(seat) = s.seats.iter_mut().find(|seat| seat.conn == conn) {
            seat.entered = false;
        }
        self.return_from_rival(conn, lobby, room);
        Outcome::send(conn, update(SessionRoomUpdate::MatchOver))
    }

    /// `CMD_ENTRY_GAME` from a member while the session waits for everyone to
    /// be ready (the session's own entry, `entry=FALSE`): acknowledged, since
    /// the side it carries is taken by `Command::ChooseSessionSide`.
    pub(super) fn session_participation(
        &self,
        conn: ConnId,
        participation: Participation,
    ) -> Option<Outcome> {
        self.session_room_of(conn)?;
        let playing = participation == Participation::Playing;
        Some(Outcome::send(
            conn,
            Message::ParticipationAcknowledged {
                requested: playing,
                effective: playing,
                slot: None,
            },
        ))
    }

    /// A notice from a member, to the members it names.
    pub(super) fn session_notice(
        &self,
        conn: ConnId,
        to: &[ProfileId],
        data: &str,
        channel: NoticeChannel,
    ) -> Option<Outcome> {
        let (lobby, room) = self.session_room_of(conn)?;
        let from = self.profile_of(conn)?.id;
        let recipients = self
            .seat_conns(lobby, room)
            .into_iter()
            .filter(|c| *c != conn && self.profile_of(*c).is_some_and(|p| to.contains(&p.id)))
            .collect();
        Some(Outcome::default().with_broadcast(
            recipients,
            Message::NoticeReceived {
                from,
                data: data.to_string(),
                channel,
            },
        ))
    }

    /// `conn` gives its seat up: it left, or went. Tells whoever is left.
    pub(super) fn leave_session_room(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.session_room_of(conn) else {
            return Outcome::default();
        };
        let gone_profile: Vec<ProfileId> =
            self.profile_of(conn).map(|p| p.id).into_iter().collect();
        let Some(l) = self.lobby_mut(lobby) else {
            return Outcome::default();
        };
        let Some(s) = l.session_rooms.iter_mut().find(|s| s.room == room) else {
            return Outcome::default();
        };
        s.seats.retain(|seat| seat.conn != conn);
        let new_owner = if s.owner == conn {
            s.seats.first().map(|seat| seat.conn)
        } else {
            None
        };
        if let Some(owner) = new_owner {
            s.owner = owner;
        }
        let gone = s.seats.is_empty();
        if gone {
            l.session_rooms.retain(|s| s.room != room);
            end_rivalry(l, room);
        }
        if let Some(r) = l.room_mut(room) {
            r.reserved.retain(|c| *c != conn);
            if r.occupants.is_empty() && r.reserved.is_empty() {
                l.rooms.retain(|r| r.id != room);
            }
        }
        if gone {
            return Outcome::default();
        }
        let everyone = self.seat_conns(lobby, room);
        let mut outcome = Outcome::default();
        if let Some(owner) = new_owner.and_then(|c| self.profile_of(c)).map(|p| p.id) {
            outcome = outcome.with_broadcast(
                everyone.clone(),
                update(SessionRoomUpdate::OwnerChanged { owner }),
            );
        }
        outcome = outcome.with_broadcast(
            everyone,
            self.members_update_without(lobby, room, gone_profile),
        );
        outcome.merged(self.all_ready(lobby, room))
    }

    /// `CMD_LEAVE_ROOM` from a member in no room: it leaves its session room.
    pub(super) fn leave_session_room_on_request(&mut self, conn: ConnId) -> Option<Outcome> {
        self.session_room_of(conn)?;
        Some(
            Outcome::send(conn, update(SessionRoomUpdate::Left))
                .merged(self.leave_session_room(conn)),
        )
    }
}

/// Whether `profile` is a phantom member's.
pub fn is_phantom(profile: ProfileId) -> bool {
    profile.0 >= PHANTOM_PID_BASE
}

/// The phantom member of the session holding `room`.
fn phantom_member(room: RoomId, nat_type: i64) -> SessionMember {
    let id = ProfileId(PHANTOM_PID_BASE.saturating_add(room.0));
    let zero = "0".repeat(28);
    SessionMember {
        profile: crate::model::Profile::new(
            id,
            crate::ids::UserId(id.0 as u32),
            crate::model::Name::new(PHANTOM_NAME),
        ),
        addresses: crate::model::PeerAddresses {
            ntl: Some(crate::model::NtlAddresses {
                nat_type,
                host: zero.clone(),
                reflexive: zero.clone(),
                relayed: zero,
            }),
            ..Default::default()
        },
        side: Side::Home,
        owner: false,
    }
}

/// No session is paired with `away` any longer.
fn end_rivalry(lobby: &mut super::Lobby, away: RoomId) {
    for s in lobby
        .session_rooms
        .iter_mut()
        .filter(|s| s.rival == Some(away))
    {
        s.rival = None;
    }
}

/// The room a session holds for its members, nobody in it yet.
fn session_room(id: RoomId, name: String, capacity: u8, owner: ConnId) -> Room {
    Room {
        owner: None,
        match_starter: None,
        match_time: None,
        settings: None,
        lag_check: None,
        kicked_off_at: 0,
        exits: Vec::new(),
        pending_exit: None,
        id,
        name,
        password: None,
        invite_only: false,
        invited: Vec::new(),
        capacity,
        occupants: Vec::new(),
        ready: Vec::new(),
        match_state: MatchState::default(),
        match_id: None,
        quick_match: None,
        reserved: vec![owner],
        checks: Vec::new(),
        paired: false,
        recorded: None,
        entries: Vec::new(),
        kicked_off: false,
        announced: None,
        announce_window: (0, 0),
        last_result: Vec::new(),
        result_sent: None,
        room_match: false,
        waits_at: None,
        goals_counted: Vec::new(),
        challenger: None,
        match_minutes: crate::model::DEFAULT_MATCH_MINUTES,
        client_options: Vec::new(),
        friendly: false,
    }
}
