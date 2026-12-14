//! Relaying an opaque body to the other occupants of a room.

use super::World;
use crate::command::{Message, Outcome, MAX_ROOM_RELAY_LEN};
use crate::ids::ConnId;

impl World {
    /// Push `body` to every occupant of the sender's room but the sender.
    ///
    /// Silent for a sender outside a room or an oversized body: the title
    /// answers the request itself, and a relay with nobody to hear it is not
    /// an error the client could act on.
    pub(super) fn on_relay_to_room(
        &mut self,
        conn: ConnId,
        channel: u16,
        body: Vec<u8>,
    ) -> Outcome {
        if body.len() > MAX_ROOM_RELAY_LEN {
            return Outcome::default();
        }
        let Some((lobby, room)) = self.room_of(conn) else {
            return Outcome::default();
        };
        let others: Vec<ConnId> = self
            .room_occupants(lobby, room)
            .into_iter()
            .filter(|c| *c != conn)
            .collect();
        Outcome::default().with_broadcast(others, Message::RoomRelayed { channel, body })
    }
}
