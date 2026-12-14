//! Identifier newtypes.
//!
//! These are distinct types rather than bare integers because the protocol mixes
//! several unrelated id spaces of the same width. Confusing a room id for a profile id is a
//! class of bug worth making impossible.

macro_rules! id_type {
    ($(#[$m:meta])* $name:ident, $inner:ty) => {
        $(#[$m])*
        // `Default` is zero, which the wire already uses to mean absent: an
        // empty profile slot and a room id of zero for "in the lobby itself"
        // both travel as zero. So a default is a real value here rather than a
        // placeholder waiting to be noticed.
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[derive(serde::Serialize, serde::Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub $inner);

        impl $name {
            #[inline]
            pub const fn get(self) -> $inner {
                self.0
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

id_type!(
    /// A live connection. Generational, so a reused slot never aliases a stale id.
    ConnId, u64
);
id_type!(
    /// An account. Stable across sessions.
    UserId, u32
);
id_type!(
    /// One of an account's player profiles. This is what other players see.
    ProfileId, i32
);
id_type!(
    /// A lobby. Fixed at startup from configuration.
    LobbyId, u16
);
id_type!(
    /// A room within a lobby. Allocated at runtime.
    RoomId, i32
);
id_type!(
    /// A completed match.
    MatchId, u64
);
id_type!(
    /// A short mail. Allocated by the World, and signed and four bytes wide
    /// because PES 2013 reads `smail_id` as an `i32` (read from the client's
    /// `CMD_GET_SENDSHORTMAILLIST` parser).
    MailId, i32
);
id_type!(
    /// A group, called a club in game. Allocated at runtime.
    ///
    /// Signed and four bytes wide, like [`RoomId`], because that is what the
    /// wire carries: `0x5024` names one with an `i32` and the group list rows
    /// carry the same.
    GroupId, i32
);

/// A profile id as every key-value title's wire carries it. OBSERVED (PES 2020): ids built
/// from a Steam account or title pid exceed 2^31, and the client reads a negative integer
/// as 0, so the id goes out as its unsigned 32-bit value. Clients send the same form back.
pub fn wire_pid(id: i32) -> i64 {
    i64::from(id as u32)
}
