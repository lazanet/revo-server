//! The World's side of co-op: groups, their searches, the notice barrier and
//! co-op rooms. The model, and where each rule comes from, is in
//! [`crate::coop`].

use super::{quick_match_room_name, Room, World};
use crate::command::{Event, Message, Outcome, Reject};
use crate::coop::{
    ComOpponent, CoopCommand, CoopEntry, CoopGroupView, CoopMember, CoopMessage, CoopRequest,
    CoopRoomEntry, CoopRoomId, CoopRoomView, GuestKind, RoomSettings, SettingValue, COM_LEVEL_MAX,
    GROUP_MATCHING_SIZE, MAX_GROUP_ENTRIES, MAX_ROOMS, MAX_ROOM_ENTRIES,
};
use crate::ids::{ConnId, LobbyId, ProfileId, RoomId};
use crate::model::{MatchState, Name, QuickMatchCriteria, Side};
use std::collections::HashMap;

/// The criteria a paired co-op room is marked with. What marks it as a room a
/// pairing made, so every member's match reports count (see
/// `World::on_report_match`). The values are CHOSEN, the same ones PES 2021's
/// quick match is given: nothing in co-op's requests maps onto them. Unranked
/// (CHOSEN): a co-op match counts toward the co-op profile, not toward the
/// one-player rating and division (`crate::records`, "Co-op matches").
const COOP_CRITERIA: QuickMatchCriteria = QuickMatchCriteria {
    minutes: 10,
    similar_rating: false,
    chat: true,
    mode: 0,
    unranked: true,
};

/// Co-op state. Nothing here outlives the process: a group, a search and a
/// co-op room all end with their players' connections.
#[derive(Debug, Default)]
pub(super) struct CoopState {
    /// Players searching alone, in the order they asked.
    solo: Vec<ConnId>,
    groups: Vec<Group>,
    /// Groups searching for an opponent group, in the order they asked.
    waiting: Vec<u32>,
    next_group: u32,
    rooms: Vec<CoopRoom>,
    next_room: i32,
    /// The match rooms co-op pairings opened, until their match is recorded.
    matches: HashMap<(LobbyId, RoomId), CoopMatchRoom>,
}

/// What a co-op match's room does not hold itself: its kind, every player's
/// side (the room's reports name only each side's leader), and who has left.
#[derive(Debug, Clone, Default)]
pub(super) struct CoopMatchRoom {
    pub(super) vs_com: bool,
    pub(super) sides: Vec<(ProfileId, Side)>,
    pub(super) left: Vec<ProfileId>,
}

#[derive(Debug)]
struct Group {
    id: u32,
    leader: ConnId,
    /// Every connection in the group, the leader first.
    conns: Vec<ConnId>,
    /// While it searches: the entries its leader listed, and its team.
    search: Option<(Vec<CoopEntry>, Option<u32>)>,
}

#[derive(Debug)]
struct CoopRoom {
    id: CoopRoomId,
    owner: ConnId,
    name: String,
    password: Option<String>,
    basic: RoomSettings,
    matching: RoomSettings,
    members: Vec<RoomMember>,
}

#[derive(Debug)]
struct RoomMember {
    conn: ConnId,
    index: u8,
    ready: bool,
    /// Guests on this member's machine, each with its own place in the room.
    guests: Vec<(Name, GuestKind, u8)>,
}

impl CoopRoom {
    fn entry_count(&self) -> usize {
        self.members.iter().map(|m| 1 + m.guests.len()).sum()
    }

    /// The lowest place nobody holds. Places are what the room-to-matching
    /// push names, so one is never reused while its holder stays.
    fn free_index(&self) -> u8 {
        let taken: Vec<u8> = self
            .members
            .iter()
            .flat_map(|m| std::iter::once(m.index).chain(m.guests.iter().map(|g| g.2)))
            .collect();
        (0..=u8::MAX)
            .find(|i| !taken.contains(i))
            .unwrap_or(u8::MAX)
    }

    fn conns(&self) -> Vec<ConnId> {
        self.members.iter().map(|m| m.conn).collect()
    }
}

fn coop(message: CoopMessage) -> Message {
    Message::Coop(message)
}

fn refused(conn: ConnId, request: CoopRequest, reason: Reject) -> Outcome {
    Outcome::send(conn, coop(CoopMessage::Refused { request, reason }))
}

impl World {
    pub(super) fn on_coop(&mut self, command: CoopCommand) -> Outcome {
        let conn = command.conn();
        if self.profile_of(conn).is_none() {
            let request = match &command {
                CoopCommand::CreateRoom { .. } => CoopRequest::CreateRoom,
                CoopCommand::JoinRoom { .. } => CoopRequest::JoinRoom,
                CoopCommand::ListRoomMembers { watch, .. } => {
                    CoopRequest::ListRoomMembers { watch: *watch }
                }
                CoopCommand::GetRoomOptions { .. } => CoopRequest::GetRoomOptions,
                CoopCommand::ListRooms { .. } => CoopRequest::ListRooms,
                _ => CoopRequest::Other,
            };
            return refused(conn, request, Reject::NoProfileSelected);
        }
        match command {
            CoopCommand::GroupSearch { conn } => self.coop_group_search(conn),
            CoopCommand::CancelSearch { conn } => {
                let mut outcome = Outcome::send(conn, coop(CoopMessage::SearchCancelled));
                let ended = self.coop_cancel(conn);
                outcome.effects.extend(ended.effects);
                outcome.events.extend(ended.events);
                outcome
            }
            CoopCommand::Search {
                conn,
                entries,
                team,
            } => self.coop_search(conn, entries, team),
            CoopCommand::VsCom {
                conn,
                entries,
                level_min,
                level_max,
                my_team,
                vs_team,
            } => self.coop_vscom(conn, entries, (level_min, level_max), my_team, vs_team),
            CoopCommand::Notice { conn, to, data } => self.coop_notice(conn, to, data),
            CoopCommand::CreateRoom {
                conn,
                name,
                password,
                basic,
                matching,
            } => self.coop_create_room(conn, name, password, basic, matching),
            CoopCommand::JoinRoom {
                conn,
                room,
                password,
            } => self.coop_join_room(conn, room, password),
            CoopCommand::LeaveRoom { conn } => self.coop_leave_room(conn),
            CoopCommand::ReturnToRoom { conn } => {
                self.coop_update_member(conn, |m| m.ready = false)
            }
            CoopCommand::ListRoomMembers { conn, watch } => match self.coop_room_view_of(conn) {
                Some(room) => Outcome::send(conn, coop(CoopMessage::RoomMembers { room, watch })),
                None => refused(
                    conn,
                    CoopRequest::ListRoomMembers { watch },
                    Reject::NotInRoom,
                ),
            },
            CoopCommand::GetRoomOptions { conn, room } => {
                match self.coop_room_view_of(conn).or_else(|| {
                    let at = self.coop.rooms.iter().position(|r| Some(r.id) == room)?;
                    self.coop_room_view(at)
                }) {
                    Some(room) => {
                        Outcome::send(conn, coop(CoopMessage::RoomOptions { room, reply: true }))
                    }
                    None => refused(conn, CoopRequest::GetRoomOptions, Reject::NotInRoom),
                }
            }
            CoopCommand::ListRooms { conn } => {
                let rooms = (0..self.coop.rooms.len())
                    .filter_map(|i| self.coop_room_view(i))
                    .collect();
                Outcome::send(conn, coop(CoopMessage::RoomList(rooms)))
            }
            CoopCommand::SetRoomOptions {
                conn,
                name,
                password,
                basic,
                matching,
            } => self.coop_set_room_options(conn, name, password, basic, matching),
            CoopCommand::SetReady { conn, ready } => {
                self.coop_update_member(conn, |m| m.ready = ready)
            }
            CoopCommand::SetRoomGuests { conn, guests } => self.coop_set_room_guests(conn, guests),
            CoopCommand::RoomToMatching { conn, players } => {
                self.coop_room_to_matching(conn, players)
            }
            CoopCommand::LevelResult { conn } => self.coop_level_result(conn),
            CoopCommand::MainMenu { conn } => {
                let owns_clan = self
                    .profile_of(conn)
                    .is_some_and(|p| self.group_led_by_profile(p.id).is_some());
                Outcome::send(conn, coop(CoopMessage::MainMenu { owns_clan }))
            }
        }
    }

    /// Everything co-op holds for a connection that is going away. Called
    /// while its session still exists, so the others can be told who left.
    pub(super) fn coop_disconnected(&mut self, conn: ConnId) -> Outcome {
        let mut outcome = self.coop_cancel(conn);
        let left = self.coop_leave_room(conn);
        outcome.effects.extend(left.effects);
        outcome.events.extend(left.events);
        outcome
    }

    fn coop_group_of(&self, conn: ConnId) -> Option<usize> {
        self.coop
            .groups
            .iter()
            .position(|g| g.conns.contains(&conn))
    }

    fn coop_room_of(&self, conn: ConnId) -> Option<usize> {
        self.coop
            .rooms
            .iter()
            .position(|r| r.members.iter().any(|m| m.conn == conn))
    }

    /// Every connection playing as `profile`, in a fixed order.
    fn coop_conns_playing(&self, profile: ProfileId) -> Vec<ConnId> {
        let mut conns: Vec<ConnId> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.active == Some(profile))
            .map(|(c, _)| *c)
            .collect();
        conns.sort();
        conns
    }

    fn player_name(&self, conn: ConnId) -> Name {
        self.profile_of(conn)
            .map(|p| p.name.clone())
            .unwrap_or_default()
    }

    // Searching.

    fn coop_group_search(&mut self, conn: ConnId) -> Outcome {
        if self.coop.solo.contains(&conn) {
            return Outcome::default();
        }
        // Still in a group: that group's notice barrier failed and the client
        // searches again with no cancel (inferred, read from the client: no
        // cancel command on that path). The old group is over, and the rest
        // of it are told so, as a cancel would.
        let mut outcome = Outcome::default();
        if self.coop_group_of(conn).is_some() {
            outcome = self.coop_cancel(conn);
        }
        self.coop.solo.push(conn);
        if self.coop.solo.len() < GROUP_MATCHING_SIZE {
            return outcome;
        }
        let conns: Vec<ConnId> = self.coop.solo.drain(..GROUP_MATCHING_SIZE).collect();
        let id = self.next_coop_group();
        self.coop.groups.push(Group {
            id,
            leader: conns[0],
            conns: conns.clone(),
            search: None,
        });
        let entries: Vec<CoopEntry> = conns
            .iter()
            .filter_map(|c| self.profile_of(*c))
            .map(|p| CoopEntry::player(p.id))
            .collect();
        let view = self.coop_group_view(id, conns[0], Side::Home, None, &entries);
        outcome.with_broadcast(conns, coop(CoopMessage::GroupFormed(view)))
    }

    fn next_coop_group(&mut self) -> u32 {
        self.coop.next_group = self.coop.next_group.wrapping_add(1).max(1);
        self.coop.next_group
    }

    /// Give up a search, and with it the player's group: the rest of the group
    /// cannot go on without one of its players, and nothing on their side
    /// times out (OBSERVED: the client's co-op waits have no timer), so they
    /// are told.
    fn coop_cancel(&mut self, conn: ConnId) -> Outcome {
        self.coop.solo.retain(|c| *c != conn);
        let Some(at) = self.coop_group_of(conn) else {
            return Outcome::default();
        };
        let group = self.coop.groups.remove(at);
        self.coop.waiting.retain(|g| *g != group.id);
        let others: Vec<ConnId> = group.conns.into_iter().filter(|c| *c != conn).collect();
        Outcome::default().with_broadcast(others, coop(CoopMessage::SearchEnded))
    }

    /// A refusal here has no reply to travel on: `CMD_START_COOP_MATCHING`
    /// was already answered, and the client waits for a pairing with no
    /// timer (inferred, read from the client). So it is told its search
    /// failed, which ends that wait.
    fn coop_search(&mut self, conn: ConnId, entries: Vec<CoopEntry>, team: Option<u32>) -> Outcome {
        let session = self.sessions.get(&conn);
        if session.is_some_and(|s| s.room.is_some() || s.quick_match.is_some()) {
            return Outcome::send(conn, coop(CoopMessage::SearchEnded));
        }
        self.coop.solo.retain(|c| *c != conn);
        let at = match self.coop_group_of(conn) {
            Some(at) => at,
            None => {
                let id = self.next_coop_group();
                self.coop.groups.push(Group {
                    id,
                    leader: conn,
                    conns: vec![conn],
                    search: None,
                });
                self.coop.groups.len() - 1
            }
        };
        if self.coop.groups[at].leader != conn {
            return Outcome::send(conn, coop(CoopMessage::SearchEnded));
        }
        let members: Vec<ProfileId> = self.coop.groups[at]
            .conns
            .iter()
            .filter_map(|c| self.profile_of(*c))
            .map(|p| p.id)
            .collect();
        let entries = group_entries(&members, entries);
        let group = &mut self.coop.groups[at];
        group.search = Some((entries, team));
        let id = group.id;
        if !self.coop.waiting.contains(&id) {
            self.coop.waiting.push(id);
        }
        self.coop_try_pair(id)
    }

    /// Pair `id` with the group that has waited longest among those of the
    /// same size. CHOSEN: groups of equal size, so a match is two against two
    /// or three against three, and the first to wait is served first.
    fn coop_try_pair(&mut self, id: u32) -> Outcome {
        let size = |w: &World, id: u32| {
            w.coop
                .groups
                .iter()
                .find(|g| g.id == id)
                .and_then(|g| g.search.as_ref())
                .map(|(e, _)| e.len())
        };
        let Some(wanted) = size(self, id) else {
            return Outcome::default();
        };
        let Some(other) = self
            .coop
            .waiting
            .iter()
            .copied()
            .find(|g| *g != id && size(self, *g) == Some(wanted))
        else {
            return Outcome::default();
        };
        self.coop_pair(other, id)
    }

    /// Introduce two groups to each other: `home`'s leader hosts. Every player
    /// takes a reservation in a room made for the match, as a quick match's two
    /// players do, so what follows the pairing is the quick match's.
    fn coop_pair(&mut self, home: u32, away: u32) -> Outcome {
        let take = |w: &mut World, id: u32| {
            let at = w.coop.groups.iter().position(|g| g.id == id)?;
            w.coop.waiting.retain(|g| *g != id);
            Some(w.coop.groups.remove(at))
        };
        let (Some(home), Some(away)) = (take(self, home), take(self, away)) else {
            return Outcome::default();
        };
        let conns: Vec<ConnId> = home
            .conns
            .iter()
            .chain(away.conns.iter())
            .copied()
            .collect();
        let Some(host) = self.profile_of(home.leader).cloned() else {
            return Outcome::default();
        };

        let Some((lobby, room)) =
            self.coop_open_room(home.leader, &host.name, &conns, COOP_CRITERIA)
        else {
            return Outcome::default().with_broadcast(conns, coop(CoopMessage::SearchEnded));
        };
        let sides = self.coop_sides(&[(&home.conns, Side::Home), (&away.conns, Side::Away)]);
        self.coop_match_opened(
            lobby,
            room,
            CoopMatchRoom {
                vs_com: false,
                sides,
                left: Vec::new(),
            },
        );

        let (home_entries, home_team) = home.search.clone().unwrap_or_default();
        let (away_entries, away_team) = away.search.clone().unwrap_or_default();
        let away_leader = self
            .profile_of(away.leader)
            .map(|p| p.id)
            .unwrap_or(host.id);
        let groups = vec![
            CoopGroupView {
                id: home.id,
                leader: host.id,
                side: Side::Home,
                team: home_team,
                members: self.coop_members(&home_entries),
            },
            CoopGroupView {
                id: away.id,
                leader: away_leader,
                side: Side::Away,
                team: away_team,
                members: self.coop_members(&away_entries),
            },
        ];
        Outcome::default()
            .with_broadcast(
                conns,
                coop(CoopMessage::Matched {
                    room,
                    host: host.id,
                    groups,
                }),
            )
            .with_event(Event::RoomCreated {
                room,
                lobby,
                by: host.id,
            })
    }

    /// The room a pairing's players hold reservations in, as a quick match's
    /// two do, so what follows the pairing is the quick match's. `None` when
    /// there is no lobby with space for it.
    fn coop_open_room(
        &mut self,
        host_conn: ConnId,
        host_name: &Name,
        conns: &[ConnId],
        criteria: QuickMatchCriteria,
    ) -> Option<(LobbyId, RoomId)> {
        let lobby = self.coop_lobby(host_conn)?;
        let l = self.lobby_mut(lobby)?;
        if l.rooms.len() >= l.config.max_rooms {
            return None;
        }
        let room = RoomId(l.next_room_id);
        l.next_room_id += 1;
        l.rooms.push(Room {
            // Made for players already matched; never offered to a searcher.
            paired: true,
            owner: None,
            match_starter: None,
            match_time: None,
            settings: None,
            lag_check: None,
            kicked_off_at: 0,
            exits: Vec::new(),
            pending_exit: None,
            id: room,
            name: quick_match_room_name(host_name.as_str()),
            password: None,
            invite_only: false,
            invited: Vec::new(),
            capacity: conns.len().min(u8::MAX as usize) as u8,
            occupants: Vec::new(),
            ready: Vec::new(),
            match_state: MatchState::default(),
            match_id: None,
            quick_match: Some(criteria),
            reserved: conns.to_vec(),
            checks: Vec::new(),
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
        });
        for c in conns {
            let in_lobby = self.sessions.get(c).and_then(|s| s.lobby).is_some();
            if !in_lobby {
                if let Some(l) = self.lobby_mut(lobby) {
                    l.occupants.push(*c);
                }
            }
            if let Some(s) = self.sessions.get_mut(c) {
                s.lobby.get_or_insert(lobby);
                s.quick_match = Some(room);
            }
        }
        Some((lobby, room))
    }

    /// The leader's group plays the COM. There is no second group to wait for,
    /// so the match is made as soon as the leader asks. The group is the one
    /// group matching or a co-op room made: the client's own barrier needs two
    /// players who are not guests before it sends this (OBSERVED,
    /// `0x14113ea50`), so a leader with no group here has not got that far.
    /// A request from anyone but the group's leader, or from one with no
    /// group, gets no push:
    /// the command has been answered, and the client's own wait for the
    /// opponent ends after 60 seconds (OBSERVED, `0x14113ef60`).
    ///
    /// The match is recorded with the COM as its away side and counts toward
    /// the co-op profile only (`crate::records`, "Co-op matches").
    fn coop_vscom(
        &mut self,
        conn: ConnId,
        entries: Vec<CoopEntry>,
        (level_min, level_max): (u8, u8),
        my_team: Option<u32>,
        vs_team: Option<u32>,
    ) -> Outcome {
        let session = self.sessions.get(&conn);
        if session.is_some_and(|s| s.room.is_some() || s.quick_match.is_some()) {
            return Outcome::default();
        }
        self.coop.solo.retain(|c| *c != conn);
        let Some(at) = self.coop_group_of(conn) else {
            return Outcome::default();
        };
        if self.coop.groups[at].leader != conn {
            return Outcome::default();
        }
        let members: Vec<ProfileId> = self.coop.groups[at]
            .conns
            .iter()
            .filter_map(|c| self.profile_of(*c))
            .map(|p| p.id)
            .collect();
        let entries = group_entries(&members, entries);
        let group = self.coop.groups.remove(at);
        self.coop.waiting.retain(|g| *g != group.id);
        let Some(host) = self.profile_of(conn).cloned() else {
            return Outcome::default();
        };
        let Some((lobby, room)) =
            self.coop_open_room(conn, &host.name, &group.conns, COOP_CRITERIA)
        else {
            return Outcome::default();
        };
        let sides = self.coop_sides(&[(&group.conns, Side::Home)]);
        self.coop_match_opened(
            lobby,
            room,
            CoopMatchRoom {
                vs_com: true,
                sides,
                left: Vec::new(),
            },
        );
        // CHOSEN: the lower end of the range the group asked for.
        let com = ComOpponent {
            level: level_min.min(level_max).min(COM_LEVEL_MAX),
            team: vs_team,
        };
        let view = self.coop_group_view(group.id, conn, Side::Home, my_team, &entries);
        Outcome::default()
            .with_broadcast(
                group.conns,
                coop(CoopMessage::VsComMatched {
                    room,
                    host: host.id,
                    group: view,
                    com,
                }),
            )
            .with_event(Event::RoomCreated {
                room,
                lobby,
                by: host.id,
            })
    }

    /// Every player of these groups, on its group's side.
    fn coop_sides(&self, groups: &[(&Vec<ConnId>, Side)]) -> Vec<(ProfileId, Side)> {
        groups
            .iter()
            .flat_map(|(conns, side)| {
                conns
                    .iter()
                    .filter_map(|c| Some((self.profile_of(*c)?.id, *side)))
            })
            .collect()
    }

    /// Keep a co-op match's room until its match is recorded. Rooms that have
    /// closed since are dropped here, so a match that never ended leaves
    /// nothing behind for long.
    fn coop_match_opened(&mut self, lobby: LobbyId, room: RoomId, info: CoopMatchRoom) {
        let mut matches = std::mem::take(&mut self.coop.matches);
        matches.retain(|(l, r), _| self.lobby(*l).and_then(|l| l.room(*r)).is_some());
        matches.insert((lobby, room), info);
        self.coop.matches = matches;
    }

    /// The co-op match played in this room, if one is.
    pub(super) fn coop_match(&self, lobby: LobbyId, room: RoomId) -> Option<&CoopMatchRoom> {
        self.coop.matches.get(&(lobby, room))
    }

    /// The co-op match in this room is recorded; nothing more is kept for it.
    pub(super) fn coop_match_recorded(&mut self, lobby: LobbyId, room: RoomId) {
        self.coop.matches.remove(&(lobby, room));
    }

    /// A player of a co-op match left the room it was playing in.
    pub(super) fn coop_player_gone(&mut self, lobby: LobbyId, room: RoomId, profile: ProfileId) {
        if let Some(c) = self.coop.matches.get_mut(&(lobby, room)) {
            c.left.push(profile);
        }
    }

    /// A player of a co-op match ended it on its own machine. While another
    /// player of the match is still in it, that is the reporter leaving, not
    /// the match ending: the reporter alone is told the match is over for it,
    /// and the result waits for the players still playing. `None` when the
    /// report ends the match as for any other room.
    ///
    /// Why (OBSERVED, `PES2021.exe`): a result push whose `gameend_reason` is
    /// neither `NORMAL_END` nor `INJURY` makes `TaskWatchGame` (`0x1411253e0`)
    /// log `OLXH_0005` (`OnlineModeTaskWatchGame.cpp`, number 5, line `0xba`)
    /// and post `Online/Match/ProcEnd`, which ends the match on that machine.
    /// Sent to everyone on one player's `NO_OPERATION`, it ended a co-op vs COM
    /// match for the player who was still playing (observed, two retail
    /// clients, 2026-10-02). Whether the others can play on without the one
    /// who left is not read; if they cannot, their own clients end the match
    /// (a stalled match ends itself, `docs/konami-game-relay.md`), and that
    /// report concludes it here.
    pub(super) fn coop_player_left(
        &mut self,
        conn: ConnId,
        (lobby, room): (LobbyId, RoomId),
        report: &crate::command::MatchReport,
        members: &[(ConnId, ProfileId)],
    ) -> Option<Outcome> {
        use crate::command::{MatchEndReason, MatchReport};
        let leaving = matches!(
            report,
            MatchReport::GaveUp
                | MatchReport::Ended {
                    reason: MatchEndReason::Abnormal | MatchEndReason::GaveUp
                }
        );
        if !leaving {
            return None;
        }
        let r = self.lobby(lobby)?.room(room)?;
        if !r.kicked_off || r.match_state.state == super::RESULT_SENT {
            return None;
        }
        let (home, away, score) = (
            r.match_state.home,
            r.match_state.away,
            r.match_state.score(),
        );
        let me = self.profile_of(conn)?.id;
        let info = self.coop.matches.get(&(lobby, room))?;
        // Giving up a match against another team forfeits the giver's whole
        // team, whoever on it gives up; only a match against the COM, which
        // has no team to award the win to, lets the others play on.
        let gives_up = matches!(
            report,
            MatchReport::GaveUp
                | MatchReport::Ended {
                    reason: MatchEndReason::GaveUp
                }
        );
        if gives_up && !info.vs_com {
            return None;
        }
        let playing =
            |p: ProfileId| !info.left.contains(&p) && members.iter().any(|(_, m)| *m == p);
        if !info.sides.iter().any(|(p, _)| *p == me)
            || !info.sides.iter().any(|(p, _)| *p != me && playing(*p))
        {
            return None;
        }
        let reason = match report {
            MatchReport::Ended { reason } => *reason,
            _ => MatchEndReason::GaveUp,
        };
        self.coop.matches.get_mut(&(lobby, room))?.left.push(me);
        Some(Outcome::send(
            conn,
            Message::MatchResult {
                room,
                winner: None,
                reason,
                score,
                home,
                away,
                lines: Vec::new(),
                session: None,
            },
        ))
    }

    /// The lobby a paired co-op match's room goes in: the host's, or, for a
    /// host in none (the co-op menus never enter one), the first of its title
    /// with space, as a quick match searcher is placed.
    fn coop_lobby(&self, host: ConnId) -> Option<LobbyId> {
        let session = self.sessions.get(&host)?;
        if let Some(lobby) = session.lobby {
            return Some(lobby);
        }
        self.lobbies
            .iter()
            .find(|l| {
                l.config.title == session.title && l.occupants.len() < l.config.capacity as usize
            })
            .map(|l| l.config.id)
    }

    fn coop_members(&self, entries: &[CoopEntry]) -> Vec<CoopMember> {
        entries
            .iter()
            .map(|e| {
                let conn = self.coop_conns_playing(e.profile).into_iter().next();
                let name = if e.guest.is_guest() {
                    e.name.clone()
                } else {
                    conn.map(|c| self.player_name(c)).unwrap_or_default()
                };
                let addresses = conn
                    .and_then(|c| self.sessions.get(&c))
                    .map(|s| s.addresses.clone())
                    .unwrap_or_default();
                let (coop_level, coop_manner) = self.coop_standing(e);
                CoopMember {
                    entry: e.clone(),
                    name,
                    addresses,
                    coop_level,
                    coop_manner,
                }
            })
            .collect()
    }

    /// A co-op entry's level and courtesy rating; a guest's are a newcomer's
    /// (CHOSEN: nothing is kept for a guest).
    fn coop_standing(&self, e: &CoopEntry) -> (u32, u8) {
        let stats = if e.guest.is_guest() {
            crate::records::PlayerStats::default()
        } else {
            self.records.stats(e.profile)
        };
        (stats.coop_level(), stats.coop_manner())
    }

    /// Whether the room's entry limits keep `conn`'s player out:
    /// `coop_level` `UNDER_10` admits levels below 10 and `OVER_10` levels of
    /// 10 and above; with `is_same_manner`, `coop_manner` is the lowest
    /// courtesy rating admitted. The spellings are the client's (READ, tables
    /// `0x143800be8` and `0x141b9f800`); what each admits is CHOSEN from the
    /// names. OBSERVED 2026-10-07: the room screen's "CO-OP Level: Lv. 9 or
    /// below" sends `coop_level` `UNDER_10` with `is_same_level` `NO`, so the
    /// level limit is read from `coop_level` alone (with `is_same_level` it
    /// let a level 11 player in); "CO-OP Courtesy Rating: Same Lv. or
    /// higher" sends `is_same_manner` `YES` with the owner's rating. The client's own message for the second is
    /// "You can't join this match room because you don't have the required
    /// Co-op Courtesy Rating." (READ, text `0x4640011`).
    fn coop_room_bars(&self, at: usize, conn: ConnId) -> Option<Reject> {
        let r = self.coop.rooms.get(at)?;
        let stats = self
            .profile_of(conn)
            .map(|p| self.records.stats(p.id))
            .unwrap_or_default();
        let text = |name: &str| {
            r.basic
                .iter()
                .find(|(k, _)| k == name)
                .and_then(|(_, v)| match v {
                    SettingValue::Text(t) => Some(t.as_str()),
                    SettingValue::Number(_) => None,
                })
        };
        let level = stats.coop_level();
        let admitted = match text("coop_level") {
            Some("UNDER_10") => level < 10,
            Some("OVER_10") => level >= 10,
            _ => true,
        };
        if !admitted {
            return Some(Reject::CoopLevelNotMet);
        }
        if text("is_same_manner") == Some("YES") {
            const MANNERS: [&str; 5] = ["C", "B", "A", "AA", "AAA"];
            let least = text("coop_manner").and_then(|m| MANNERS.iter().position(|x| *x == m));
            if least.is_some_and(|least| usize::from(stats.coop_manner()) < least) {
                return Some(Reject::CoopMannerNotMet);
            }
        }
        None
    }

    /// The level screen for `conn`'s player's last co-op match (CHOSEN: the
    /// request's `match_id` is the room's, which the World does not keep with
    /// the record, so the last co-op match stands for it). A credited player's
    /// points are its credit for the match, and "before" is its total now less
    /// that credit, so a later match moves both.
    fn coop_level_result(&mut self, conn: ConnId) -> Outcome {
        use crate::coop::{CoopLevelLine, CoopLevelStatus};
        use crate::records::{PlayerStats, COM, COOP_MATCH_POINTS, COOP_WIN_POINTS};
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::default();
        };
        let history = self.records.history(me);
        let Some(record) = history.iter().find(|r| r.coop.is_some()) else {
            return Outcome::send(conn, coop(CoopMessage::LevelResult(Vec::new())));
        };
        let coop_info = record.coop.clone().unwrap_or_default();
        let level_of = |points: u32| {
            PlayerStats {
                coop_points: points,
                ..Default::default()
            }
            .coop_level()
        };
        let mut lines = Vec::new();
        for profile in record.participants() {
            let side = record.side_of(profile);
            let name = self.records.name_of(profile);
            let left = coop_info.left.contains(&profile);
            let credited = !left && record.finish(side.unwrap_or(Side::Home)).is_some();
            let won = side.is_some_and(|s| record.winner == Some(s));
            let points = if credited {
                COOP_MATCH_POINTS + if won { COOP_WIN_POINTS } else { 0 }
            } else {
                0
            };
            let after = self.records.stats(profile).coop_points;
            let before = after.saturating_sub(points);
            let status = if left {
                CoopLevelStatus::LeftMyself
            } else if credited {
                CoopLevelStatus::Finished
            } else {
                CoopLevelStatus::AbnormalEnd
            };
            lines.push(CoopLevelLine {
                profile,
                name: Name::new(name),
                status,
                points,
                before_points: before,
                after_points: after,
                before_level: level_of(before),
                after_level: level_of(after),
            });
        }
        if coop_info.vs_com {
            lines.push(CoopLevelLine {
                profile: COM,
                name: Name::new(""),
                status: CoopLevelStatus::Com,
                points: 0,
                before_points: 0,
                after_points: 0,
                before_level: 0,
                after_level: 0,
            });
        }
        Outcome::send(conn, coop(CoopMessage::LevelResult(lines)))
    }

    fn coop_group_view(
        &self,
        id: u32,
        leader: ConnId,
        side: Side,
        team: Option<u32>,
        entries: &[CoopEntry],
    ) -> CoopGroupView {
        CoopGroupView {
            id,
            leader: self
                .profile_of(leader)
                .map(|p| p.id)
                .unwrap_or(ProfileId(0)),
            side,
            team,
            members: self.coop_members(entries),
        }
    }

    /// A notice for the players named, and always for the sender itself: a
    /// group of one online player completes the client's barrier only on its
    /// own notice (INFERRED from the barrier, which waits to have heard from
    /// every pid it expects, its own included). Only players who share
    /// something with the sender are reached: its group, its co-op room, or
    /// the room it sits in or holds a reservation in.
    fn coop_notice(&mut self, conn: ConnId, to: Vec<ProfileId>, data: String) -> Outcome {
        let Some(from) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::default();
        };
        let mut near: Vec<ConnId> = Vec::new();
        if let Some(at) = self.coop_group_of(conn) {
            near.extend(self.coop.groups[at].conns.iter().copied());
        }
        if let Some(at) = self.coop_room_of(conn) {
            near.extend(self.coop.rooms[at].conns());
        }
        let quick_match = self
            .sessions
            .get(&conn)
            .and_then(|s| Some((s.lobby?, s.quick_match?)));
        if let Some((lobby, room)) = self.room_of(conn).or(quick_match) {
            if let Some(r) = self.lobby(lobby).and_then(|l| l.room(room)) {
                near.extend(r.occupants.iter().chain(r.reserved.iter()).copied());
            }
        }
        let mut recipients = vec![conn];
        for c in near {
            if !recipients.contains(&c) && self.profile_of(c).is_some_and(|p| to.contains(&p.id)) {
                recipients.push(c);
            }
        }
        Outcome::default().with_broadcast(recipients, coop(CoopMessage::Notice { from, data }))
    }

    // Rooms.

    fn coop_room_view(&self, at: usize) -> Option<CoopRoomView> {
        let r = self.coop.rooms.get(at)?;
        let owner = self.profile_of(r.owner)?;
        let clan_of = |profile: ProfileId| {
            self.user_of_profile_anywhere(profile)
                .and_then(|u| self.groups.group_of(u))
        };
        let clan = clan_of(owner.id);
        let mut entries = Vec::new();
        for m in &r.members {
            let Some(profile) = self.profile_of(m.conn) else {
                continue;
            };
            entries.push(CoopRoomEntry {
                profile: profile.id,
                name: profile.name.clone(),
                index: m.index,
                owner: m.conn == r.owner,
                ready: m.ready,
                guest: GuestKind::None,
                coop_level: self.records.stats(profile.id).coop_level(),
                clan_member: clan.is_some() && clan_of(profile.id) == clan,
            });
            for (name, kind, index) in &m.guests {
                entries.push(CoopRoomEntry {
                    profile: profile.id,
                    name: name.clone(),
                    index: *index,
                    owner: false,
                    ready: m.ready,
                    guest: *kind,
                    coop_level: crate::records::PlayerStats::default().coop_level(),
                    clan_member: false,
                });
            }
        }
        Some(CoopRoomView {
            id: r.id,
            name: r.name.clone(),
            password: r.password.clone(),
            owner: owner.id,
            owner_name: owner.name.clone(),
            clan_name: clan
                .and_then(|g| self.groups.get(g))
                .map(|g| g.name.clone())
                .unwrap_or_default(),
            basic: r.basic.clone(),
            matching: r.matching.clone(),
            entries,
        })
    }

    fn coop_room_view_of(&self, conn: ConnId) -> Option<CoopRoomView> {
        self.coop_room_view(self.coop_room_of(conn)?)
    }

    /// The whole member list to everyone in the room but `except`. Always the
    /// whole list: the client rebuilds its list from each push and reads no
    /// change type (OBSERVED, `0x141144130`).
    fn coop_room_members_push(&self, at: usize, except: Option<ConnId>) -> Outcome {
        let Some(room) = self.coop_room_view(at) else {
            return Outcome::default();
        };
        let to: Vec<ConnId> = self.coop.rooms[at]
            .conns()
            .into_iter()
            .filter(|c| Some(*c) != except)
            .collect();
        Outcome::default().with_broadcast(to, coop(CoopMessage::RoomMembers { room, watch: true }))
    }

    fn coop_create_room(
        &mut self,
        conn: ConnId,
        name: String,
        password: Option<String>,
        basic: RoomSettings,
        matching: RoomSettings,
    ) -> Outcome {
        if self.coop_room_of(conn).is_some() {
            return refused(conn, CoopRequest::CreateRoom, Reject::AlreadyInRoom);
        }
        if self.coop.rooms.len() >= MAX_ROOMS {
            return refused(conn, CoopRequest::CreateRoom, Reject::TooManyRooms);
        }
        self.coop.next_room = self.coop.next_room.wrapping_add(1).max(1);
        let id = CoopRoomId(self.coop.next_room);
        self.coop.rooms.push(CoopRoom {
            id,
            owner: conn,
            name,
            password: password.filter(|p| !p.is_empty()),
            basic,
            matching,
            members: vec![RoomMember {
                conn,
                index: 0,
                ready: false,
                guests: Vec::new(),
            }],
        });
        let at = self.coop.rooms.len() - 1;
        match self.coop_room_view(at) {
            Some(room) => Outcome::send(
                conn,
                coop(CoopMessage::RoomEntered {
                    room,
                    created: true,
                }),
            ),
            None => Outcome::default(),
        }
    }

    fn coop_join_room(
        &mut self,
        conn: ConnId,
        room: CoopRoomId,
        password: Option<String>,
    ) -> Outcome {
        if self.coop_room_of(conn).is_some() {
            return refused(conn, CoopRequest::JoinRoom, Reject::AlreadyInRoom);
        }
        let Some(at) = self.coop.rooms.iter().position(|r| r.id == room) else {
            return refused(conn, CoopRequest::JoinRoom, Reject::NoSuchRoom);
        };
        if let Some(reason) = self.coop_room_bars(at, conn) {
            return refused(conn, CoopRequest::JoinRoom, reason);
        }
        let r = &mut self.coop.rooms[at];
        if r.password.is_some() && r.password != password.filter(|p| !p.is_empty()) {
            return refused(conn, CoopRequest::JoinRoom, Reject::WrongPassword);
        }
        if r.entry_count() >= MAX_ROOM_ENTRIES {
            return refused(conn, CoopRequest::JoinRoom, Reject::RoomFull);
        }
        let index = r.free_index();
        r.members.push(RoomMember {
            conn,
            index,
            ready: false,
            guests: Vec::new(),
        });
        let Some(view) = self.coop_room_view(at) else {
            return Outcome::default();
        };
        // The newcomer's own list comes in answer to its list watch, which it
        // asks for next; a push now would reach no watch yet.
        let mut outcome = Outcome::send(
            conn,
            coop(CoopMessage::RoomEntered {
                room: view,
                created: false,
            }),
        );
        let others = self.coop_room_members_push(at, Some(conn));
        outcome.effects.extend(others.effects);
        outcome
    }

    /// Leave the co-op room. The owner leaving ends it: nothing read from the
    /// client hands a room to another owner, and the break-up push is what it
    /// has for a room that is gone (CHOSEN).
    fn coop_leave_room(&mut self, conn: ConnId) -> Outcome {
        let Some(at) = self.coop_room_of(conn) else {
            return Outcome::default();
        };
        if self.coop.rooms[at].owner == conn {
            let room = self.coop.rooms.remove(at);
            let others: Vec<ConnId> = room.conns().into_iter().filter(|c| *c != conn).collect();
            return Outcome::default().with_broadcast(others, coop(CoopMessage::RoomBrokenUp));
        }
        self.coop.rooms[at].members.retain(|m| m.conn != conn);
        self.coop_room_members_push(at, None)
    }

    fn coop_update_member(
        &mut self,
        conn: ConnId,
        change: impl FnOnce(&mut RoomMember),
    ) -> Outcome {
        let Some(at) = self.coop_room_of(conn) else {
            return Outcome::default();
        };
        if let Some(m) = self.coop.rooms[at]
            .members
            .iter_mut()
            .find(|m| m.conn == conn)
        {
            change(m);
        }
        self.coop_room_members_push(at, None)
    }

    fn coop_set_room_options(
        &mut self,
        conn: ConnId,
        name: String,
        password: Option<String>,
        basic: RoomSettings,
        matching: RoomSettings,
    ) -> Outcome {
        let Some(at) = self.coop_room_of(conn) else {
            return Outcome::default();
        };
        let r = &mut self.coop.rooms[at];
        if r.owner != conn {
            return refused(conn, CoopRequest::Other, Reject::NotRoomOwner);
        }
        r.name = name;
        r.password = password.filter(|p| !p.is_empty());
        r.basic = basic;
        r.matching = matching;
        let others: Vec<ConnId> = r.conns().into_iter().filter(|c| *c != conn).collect();
        let Some(room) = self.coop_room_view(at) else {
            return Outcome::default();
        };
        Outcome::default().with_broadcast(
            others,
            coop(CoopMessage::RoomOptions { room, reply: false }),
        )
    }

    /// Replace the guests on this member's machine. Guests past the room's
    /// capacity are not seated.
    fn coop_set_room_guests(&mut self, conn: ConnId, guests: Vec<(Name, GuestKind)>) -> Outcome {
        let Some(at) = self.coop_room_of(conn) else {
            return Outcome::default();
        };
        let r = &mut self.coop.rooms[at];
        if let Some(m) = r.members.iter_mut().find(|m| m.conn == conn) {
            m.guests.clear();
        }
        for (name, kind) in guests {
            if r.entry_count() >= MAX_ROOM_ENTRIES {
                break;
            }
            let index = r.free_index();
            if let Some(m) = r.members.iter_mut().find(|m| m.conn == conn) {
                m.guests.push((
                    name,
                    if kind.is_guest() {
                        kind
                    } else {
                        GuestKind::Guest
                    },
                    index,
                ));
            }
        }
        self.coop_room_members_push(at, None)
    }

    /// The owner sends players to matching. They become one group, the owner
    /// its leader, and every member of the room is told which places went:
    /// the client moves on only if its own place is named (OBSERVED,
    /// `0x1410825b0`).
    fn coop_room_to_matching(&mut self, conn: ConnId, players: Vec<ProfileId>) -> Outcome {
        let Some(at) = self.coop_room_of(conn) else {
            return Outcome::default();
        };
        if self.coop.rooms[at].owner != conn {
            return refused(conn, CoopRequest::Other, Reject::NotRoomOwner);
        }
        let chosen: Vec<(ConnId, Vec<u8>)> = self.coop.rooms[at]
            .members
            .iter()
            .filter(|m| {
                m.conn == conn
                    || self
                        .profile_of(m.conn)
                        .is_some_and(|p| players.contains(&p.id))
            })
            .map(|m| {
                (
                    m.conn,
                    std::iter::once(m.index)
                        .chain(m.guests.iter().map(|g| g.2))
                        .collect(),
                )
            })
            .collect();
        let mut outcome = Outcome::default();
        let mut conns = vec![conn];
        conns.extend(chosen.iter().map(|(c, _)| *c).filter(|c| *c != conn));
        for c in &conns {
            let left = self.coop_cancel(*c);
            outcome.effects.extend(left.effects);
        }
        let id = self.next_coop_group();
        self.coop.groups.push(Group {
            id,
            leader: conn,
            conns,
            search: None,
        });
        let mut indices: Vec<u8> = chosen.into_iter().flat_map(|(_, i)| i).collect();
        indices.sort_unstable();
        let everyone = self.coop.rooms[at].conns();
        outcome.with_broadcast(everyone, coop(CoopMessage::RoomToMatching { indices }))
    }
}

/// The entries a leader listed, kept only where they belong to the group: a
/// player once, and a guest only beside a player of the group. A player of the
/// group the list left out is added, since the group cannot play without it,
/// and the whole is capped at [`MAX_GROUP_ENTRIES`], players first.
fn group_entries(members: &[ProfileId], listed: Vec<CoopEntry>) -> Vec<CoopEntry> {
    let mut players: Vec<CoopEntry> = Vec::new();
    let mut guests: Vec<CoopEntry> = Vec::new();
    for e in listed {
        if !members.contains(&e.profile) {
            continue;
        }
        if e.guest.is_guest() {
            guests.push(e);
        } else if !players.iter().any(|p| p.profile == e.profile) {
            players.push(e);
        }
    }
    for m in members {
        if !players.iter().any(|p| p.profile == *m) {
            players.push(CoopEntry::player(*m));
        }
    }
    players.extend(guests);
    players.truncate(MAX_GROUP_ENTRIES);
    players
}
