//! The lobby a group keeps for its members' rooms.
//!
//! PES 2011's Community Match opens a room list and offers "Create Match
//! Room" to the members of the community the player has made current
//! (OBSERVED, 2026-10-15: `CMD_REQWATCHL_ROOMLIST` follows
//! `CMD_SET_CURRENT_COMMU` with no block ever joined). Rooms live in lobbies,
//! so a group acts as a lobby: the room commands run unchanged, and only the
//! group's members can be in it, so only they see its rooms.
//!
//! CHOSEN: the lobby is created with the first member to enter and removed
//! when nobody is in it and it holds no room, so a group costs nothing while
//! it is idle. Its id comes from the range at and above
//! [`GROUP_LOBBY_FIRST`], which no configured lobby uses. Its capacity and
//! room limit are [`GROUP_LOBBY_CAPACITY`] and [`GROUP_LOBBY_MAX_ROOMS`]:
//! no client text states Konami's, and a group's own member limit already
//! bounds who can be there. Its name is the group's name and its type is an
//! ordinary lobby's.
//!
//! The lobby is kept out of every list of lobbies (a block list, a quick
//! match placement, the operator's lobby board and edits): it is reachable
//! only through [`Command::EnterGroupLobby`] and, for a member, by id.
//!
//! SEAM: a member who leaves the group, or a group that is disbanded, stays in
//! the lobby until the connection leaves it; the room commands do not check
//! membership again. A client that sets its current community again on its
//! next entry is refused then.

use super::*;

/// The first id a group's lobby may take. CHOSEN: above any lobby an operator
/// lists, and inside the `u16` a lobby id is.
pub const GROUP_LOBBY_FIRST: u16 = 0x8000;
/// How many connections a group's lobby holds. CHOSEN.
pub const GROUP_LOBBY_CAPACITY: u16 = 1000;
/// How many rooms a group's lobby holds. CHOSEN.
pub const GROUP_LOBBY_MAX_ROOMS: usize = 100;

impl World {
    /// Remove a group's lobby once nobody is in it and it holds no room.
    pub(super) fn drop_group_lobby_if_unused(&mut self, lobby: LobbyId) {
        self.lobbies.retain(|l| {
            l.config.id != lobby
                || l.group.is_none()
                || !l.occupants.is_empty()
                || !l.rooms.is_empty()
        });
    }

    /// Put the connection in `group`'s lobby, which only a member may enter.
    pub(super) fn on_enter_group_lobby(&mut self, conn: ConnId, group: GroupId) -> Outcome {
        let operation = Operation::EnterGroupLobby;
        let Some(session) = self.sessions.get(&conn) else {
            return Outcome::reject(conn, operation, Reject::NotAuthenticated);
        };
        let Some(account) = session.account.as_ref().map(|a| a.id) else {
            return Outcome::reject(conn, operation, Reject::NotAuthenticated);
        };
        if session.active_profile().is_none() {
            return Outcome::reject(conn, operation, Reject::NoProfileSelected);
        }
        if self.groups.get(group).is_none() {
            return Outcome::reject(conn, operation, Reject::NoSuchGroup);
        }
        if self.groups.group_of(account) != Some(group) {
            return Outcome::reject(conn, operation, Reject::NotInGroup);
        }
        let title = session.title;
        let current = session.lobby;
        let existing = self
            .lobbies
            .iter()
            .find(|l| l.group == Some(group) && l.config.title == title)
            .map(|l| l.config.id);
        if existing.is_some() && existing == current {
            return Outcome::send(conn, Message::Accepted { operation });
        }

        // Leave the old lobby first: its room goes with it, and a group lobby
        // it empties is dropped before a new id is chosen.
        let mut outcome = Outcome::default();
        if current.is_some() {
            outcome = self.on_leave_lobby(conn);
            outcome.effects.retain(|e| !is_left_notice_to(e, conn));
        }
        let id = match existing {
            Some(id) => id,
            None => {
                let taken: std::collections::HashSet<u16> =
                    self.lobbies.iter().map(|l| l.config.id.0).collect();
                let Some(free) = (GROUP_LOBBY_FIRST..=u16::MAX).find(|i| !taken.contains(i)) else {
                    return Outcome::reject(conn, operation, Reject::LobbyFull);
                };
                let name = self
                    .groups
                    .get(group)
                    .map(|g| g.name.clone())
                    .unwrap_or_default();
                self.lobbies.push(Lobby {
                    config: LobbyConfig {
                        id: LobbyId(free),
                        name,
                        capacity: GROUP_LOBBY_CAPACITY,
                        max_rooms: GROUP_LOBBY_MAX_ROOMS,
                        type_code: LOBBY_TYPE_DEFAULT,
                        title,
                    },
                    occupants: Vec::new(),
                    rooms: Vec::new(),
                    next_room_id: 1,
                    history: Vec::new(),
                    team_searches: Vec::new(),
                    session_rooms: Vec::new(),
                    group: Some(group),
                });
                LobbyId(free)
            }
        };
        if let Some(l) = self.lobby_mut(id) {
            l.occupants.push(conn);
        }
        if let Some(s) = self.sessions.get_mut(&conn) {
            s.lobby = Some(id);
        }
        outcome.with_send(conn, Message::Accepted { operation })
    }

    /// Take the connection out of its group's lobby. Not being in one is not
    /// an error: a client resets its current community whether or not it had
    /// entered a lobby.
    pub(super) fn on_leave_group_lobby(&mut self, conn: ConnId) -> Outcome {
        let operation = Operation::LeaveGroupLobby;
        let in_group_lobby = self
            .sessions
            .get(&conn)
            .and_then(|s| s.lobby)
            .and_then(|id| self.lobby(id))
            .is_some_and(|l| l.group.is_some());
        let mut outcome = Outcome::default();
        if in_group_lobby {
            outcome = self.on_leave_lobby(conn);
            outcome.effects.retain(|e| !is_left_notice_to(e, conn));
        }
        outcome.with_send(conn, Message::Accepted { operation })
    }
}

/// The `LobbyLeft` answer to the connection that asked to move, which answers
/// nothing it sent.
fn is_left_notice_to(effect: &crate::command::Effect, conn: ConnId) -> bool {
    matches!(
        effect,
        crate::command::Effect::Send { conn: c, message: Message::LobbyLeft { .. } } if *c == conn
    )
}
