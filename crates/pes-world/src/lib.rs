//! Domain state machine for PES lobby servers.
//!
//! Contains no packet identifiers, byte offsets, framing or I/O. A title profile
//! renders [`command::Message`] values into wire form; the World never learns how.
//! That separation is what allows one domain implementation to serve several
//! titles, and it is easy to erode one convenience field at a time.

pub mod clock;
pub mod command;
pub mod competition;
pub mod competition_reports;
pub mod coop;
pub mod cup;
pub mod groups;
pub mod ids;
pub mod ladder;
pub mod mail;
pub mod member_challenge;
pub mod model;
pub mod records;
pub mod session_room;
pub mod social;
pub mod standings;
pub mod texts;
pub mod world;

pub use command::{Command, Effect, Event, Message, Outcome, Reject};
pub use ids::{ConnId, GroupId, LobbyId, MatchId, ProfileId, RoomId, UserId};
pub use world::{LobbyConfig, World};
