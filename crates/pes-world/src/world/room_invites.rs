//! Invitations into a room, sent by name and read later from a list.
//!
//! PES 2009 names the player to invite (`0x4c20`, a 48-byte name) and keeps
//! received invitations in a list the player opens from its messages
//! (`0x4c00`). Nothing here is persisted: an invitation names a room, and a
//! room does not outlive the server (chosen).
//!
//! A child of `world` so it reaches the World's own state.

use super::World;
use crate::command::{Message, Operation, Outcome, Reject, RoomInvitation};
use crate::ids::ConnId;

/// Invitations a player holds at once; the oldest goes when a new one
/// arrives. The client reads at most ten (READ: `pes2009.exe` 0xd1b4d0).
pub const MAX_ROOM_INVITATIONS: usize = 10;

impl World {
    pub(super) fn on_invite_to_room(&mut self, conn: ConnId, name: String) -> Outcome {
        let Some(sender) = self.profile_of(conn).cloned() else {
            return Outcome::reject(conn, Operation::InviteToRoom, Reject::NoProfileSelected);
        };
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::InviteToRoom, Reject::NotInRoom);
        };
        let wanted = name.trim();
        let target = self
            .sessions
            .values()
            .filter_map(|s| s.active_profile())
            .find(|p| p.name.as_str().eq_ignore_ascii_case(wanted))
            .map(|p| p.id);
        let Some(target) = target else {
            return Outcome::reject(conn, Operation::InviteToRoom, Reject::PlayerNotHere);
        };
        if target == sender.id {
            return Outcome::reject(conn, Operation::InviteToRoom, Reject::CannotTargetSelf);
        }
        let list = self.room_invitations.entry(target).or_default();
        list.retain(|i| i.from != sender.id);
        if list.len() >= MAX_ROOM_INVITATIONS {
            list.remove(0);
        }
        let invitation = RoomInvitation {
            from: sender.id,
            name: sender.name.as_str().to_string(),
            lobby,
            room,
            at: self.now,
        };
        list.push(invitation.clone());
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            if !r.invited.contains(&target) {
                r.invited.push(target);
            }
        }
        let mut outcome = Outcome::send(
            conn,
            Message::Accepted {
                operation: Operation::InviteToRoom,
            },
        );
        let invited: Vec<ConnId> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.active_profile().is_some_and(|p| p.id == target))
            .map(|(c, _)| *c)
            .collect();
        for c in invited {
            outcome = outcome.with_send(c, Message::RoomInvitationReceived(invitation.clone()));
        }
        outcome
    }

    /// The owner switches the room between open and invite-only. The room
    /// keeps its invited list either way, so reopening and closing again does
    /// not forget who was asked.
    pub(super) fn on_set_room_invite_only(&mut self, conn: ConnId, invite_only: bool) -> Outcome {
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::reject(conn, Operation::SetRoomInviteOnly, Reject::NotInRoom);
        };
        if self.room_owner(lobby, room) != Some(conn) {
            return Outcome::reject(conn, Operation::SetRoomInviteOnly, Reject::NotRoomOwner);
        }
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.invite_only = invite_only;
        }
        Outcome::send(
            conn,
            Message::Accepted {
                operation: Operation::SetRoomInviteOnly,
            },
        )
    }

    pub(super) fn on_list_room_invitations(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(
                conn,
                Operation::ListRoomInvitations,
                Reject::NoProfileSelected,
            );
        };
        // An invitation to a room that has since closed is dropped rather
        // than listed: answering it could only fail.
        let open: Vec<RoomInvitation> = self
            .room_invitations
            .get(&me)
            .map(|l| {
                l.iter()
                    .filter(|i| self.lobby(i.lobby).and_then(|l| l.room(i.room)).is_some())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        self.room_invitations.insert(me, open.clone());
        Outcome::send(conn, Message::RoomInvitations(open))
    }
}
