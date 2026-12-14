//! Team-rank matching: a room of players searches as one team, and two
//! searching rooms in the same lobby are paired into one match.
//!
//! PES 2013 calls this the widget match. What its client sends and reads is in
//! `docs/pes2013-live-commands.md` (lobby section 2): the room's owner starts
//! the search naming its room, and every member then waits for a push listing
//! both teams, each player with a side, whether it leads its team, whether it
//! hosts the match, and its NTL addresses. After that the host sets up the
//! match exactly as a room's owner does. OBSERVED, from the client.
//!
//! INFERRED, because nothing in the client says how the server keeps two
//! teams: the paired rooms become one. The team that searched first is home
//! and keeps its room; the other team's players leave their room and join it.
//! Everything that follows (the host's sides, the in-match reports, the result
//! both sides are sent) is room-scoped, so one room is what lets it all run
//! unchanged. CHOSEN: a room leaves the search when anyone leaves it, since
//! the team it offered is no longer the team it has, and two teams are not
//! paired when a player of one refuses a player of the other.
//!
//! PES 2013's Inter Community Match is this matching run from a
//! `TEAM_RANK_MATCH` session (READ, `docs/pes2013-live-commands.md`, "Inter
//! Community Match sessions"): once the session's match is set up, its owner
//! sends `CMD_START_WIDGET_MATCHING` with the session's room. Two such
//! sessions are paired only with each other, and only across two
//! communities (CHOSEN, after the client's help text: one community's team
//! takes on another's). Their members are not moved out of their sessions:
//! the away team is seated in the home team's room for the match, keeps its
//! own session, and goes back to its own room after the match
//! (`world::session_rooms`).

use super::World;
use crate::command::{Message, Outcome, Reject, TeamMatchUpdate, TeamMatchUser};
use crate::ids::{ConnId, LobbyId, RoomId};
use crate::model::{RejectList, Side};

impl World {
    pub(super) fn on_start_team_match(&mut self, conn: ConnId) -> Outcome {
        let refuse =
            |reason| Outcome::send(conn, Message::TeamMatch(TeamMatchUpdate::Refused(reason)));
        let Some((lobby, room)) = self.room_of(conn) else {
            return refuse(Reject::NotInRoom);
        };
        if self.room_owner(lobby, room) != Some(conn) {
            return refuse(Reject::NotRoomOwner);
        }
        let searching = self
            .lobby(lobby)
            .map(|l| l.team_searches.clone())
            .unwrap_or_default();
        if searching.contains(&room) {
            return refuse(Reject::AlreadySearching);
        }
        match searching
            .into_iter()
            .find(|other| self.teams_pairable(lobby, *other, room))
        {
            Some(home) => self.pair_teams(conn, lobby, home, room),
            None => {
                if let Some(l) = self.lobby_mut(lobby) {
                    l.team_searches.push(room);
                }
                Outcome::send(
                    conn,
                    Message::TeamMatch(TeamMatchUpdate::Searching { room }),
                )
            }
        }
    }

    /// Never refused: a room that is not searching is already where the
    /// client wants it, and the client retries a cancel that fails.
    pub(super) fn on_cancel_team_match(&mut self, conn: ConnId) -> Outcome {
        if let Some((lobby, room)) = self.room_of(conn) {
            self.stop_team_search(lobby, room);
        }
        Outcome::send(conn, Message::TeamMatch(TeamMatchUpdate::Cancelled))
    }

    pub(super) fn stop_team_search(&mut self, lobby: LobbyId, room: RoomId) {
        if let Some(l) = self.lobby_mut(lobby) {
            l.team_searches.retain(|r| *r != room);
        }
    }

    /// Whether two rooms can be paired: both still there with players in
    /// them, and nobody in one refusing anybody in the other.
    fn teams_pairable(&self, lobby: LobbyId, a: RoomId, b: RoomId) -> bool {
        if a == b {
            return false;
        }
        if self.session_teams_pairable(lobby, a, b) == Some(false) {
            return false;
        }
        let users = |room: RoomId| -> Vec<crate::ids::UserId> {
            self.room_occupants(lobby, room)
                .iter()
                .filter_map(|c| self.profile_of(*c).map(|p| p.user))
                .collect()
        };
        let (ua, ub) = (users(a), users(b));
        !ua.is_empty()
            && !ub.is_empty()
            && !ua.iter().any(|x| {
                ub.iter()
                    .any(|y| self.social.rejects_either(RejectList::Match, *x, *y))
            })
    }

    /// Move the away team into the home team's room and tell everyone who
    /// they are playing with.
    fn pair_teams(&mut self, conn: ConnId, lobby: LobbyId, home: RoomId, away: RoomId) -> Outcome {
        self.stop_team_search(lobby, home);
        self.stop_team_search(lobby, away);
        let home_team = self.room_occupants(lobby, home);
        let away_team = self.room_occupants(lobby, away);
        let password = {
            let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(home)) else {
                return Outcome::send(
                    conn,
                    Message::TeamMatch(TeamMatchUpdate::Refused(Reject::NoSuchRoom)),
                );
            };
            let both = (home_team.len() + away_team.len()).min(u8::MAX as usize) as u8;
            r.capacity = r.capacity.max(both);
            r.password.clone()
        };

        // The starter is answered first: it asked, and the pairing is what its
        // search found.
        let mut outcome = Outcome::send(
            conn,
            Message::TeamMatch(TeamMatchUpdate::Searching { room: away }),
        );
        if self.session_waiting(lobby, home) {
            // Two Inter Community Match sessions: each member stays in its
            // own session, which it goes back to after the match.
            self.pair_session_teams(lobby, home, away);
        } else {
            for member in &away_team {
                for step in [
                    self.remove_from_room(*member),
                    self.on_join_room(*member, home, password.clone()),
                ] {
                    outcome.effects.extend(step.effects);
                    outcome.events.extend(step.events);
                }
            }
        }

        let user = |world: &World, c: ConnId, side: Side, leader: bool, owner: bool| {
            let session = world.sessions.get(&c)?;
            Some(TeamMatchUser {
                profile: session.active_profile()?.clone(),
                addresses: session.addresses.clone(),
                side,
                owner,
                leader,
            })
        };
        let mut users = Vec::new();
        for (i, c) in home_team.iter().enumerate() {
            users.extend(user(self, *c, Side::Home, i == 0, i == 0));
        }
        for (i, c) in away_team.iter().enumerate() {
            users.extend(user(self, *c, Side::Away, i == 0, false));
        }
        let everyone: Vec<ConnId> = home_team.into_iter().chain(away_team).collect();
        outcome.with_broadcast(
            everyone,
            Message::TeamMatch(TeamMatchUpdate::Found { room: home, users }),
        )
    }
}
