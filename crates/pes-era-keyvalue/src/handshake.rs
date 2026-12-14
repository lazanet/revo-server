//! The login handshake this era actually uses.
//!
//! Two commands, on every service and not only on the account one, and neither
//! of them is what the decompile notes named. Recorded from a recorded session
//! session in `corpus/seam/captured-kv-session.json`:
//!
//! ```text
//! MSG_REQCCODE  -> ack, then MSG_CHALLENGE  carrying ccode
//! MSG_REQAUTH   -> ack, then MSG_AUTHRESULT carrying first_login
//! ```
//!
//! # The correction
//!
//! This module replaces `CMD_LOGIN` and `CMD_AUTH_GAMEID` as the login path.
//! Those two came from a decompile's call-site list and appear nowhere on the
//! wire. They are still answered, because a command list that shrinks when a
//! better source arrives is a command a client can no longer send at all, and
//! nothing establishes that no build ever sends them.
//!
//! # Two frames per request
//!
//! Each command is acknowledged under its own name and then answered under a
//! second name, both stamped with the request's `rqid`. A server that sends only
//! the acknowledgement leaves a client waiting for a challenge that never
//! arrives, which is the silent failure this protocol family cannot diagnose.
//! See [`ContextHandler::follow_up`](crate::service::ContextHandler::follow_up).
//!
//! # Verification
//!
//! A retail PES 2013 computes `hash` as `md5(uname || challenge bytes ||
//! loginid_password)`, where `loginid_password` is what the HTTP
//! `GAMEID_AUTH` endpoint handed it. [`crate::konami_login`] checks it, against
//! the challenge this connection was issued, when a deployment wires one in;
//! see [`crate::catalog::CatalogHandler::with_konami_logins`]. The challenge is
//! therefore drawn per handler, and a handler is built per connection.

use pes_proto::KvMessage;

use crate::envelope::{self, ResultCode};

/// The client asks for a challenge.
pub const REQ_CCODE: &str = "MSG_REQCCODE";
/// The server's second frame, carrying it.
pub const CHALLENGE: &str = "MSG_CHALLENGE";
/// The client answers the challenge.
pub const REQ_AUTH: &str = "MSG_REQAUTH";
/// The server's second frame, carrying the outcome.
pub const AUTH_RESULT: &str = "MSG_AUTHRESULT";

/// Both commands, for a command list.
pub const HANDSHAKE_COMMANDS: &[&str] = &[REQ_CCODE, REQ_AUTH];

/// The challenge, as 32 lowercase hex characters.
pub const CCODE: &str = "ccode";
/// Whether this account has logged in before. Text `"YES"` or `"NO"`, not a
/// number, which is where this differs from the `account_first_login` the
/// decompile named for `CMD_LOGIN`.
pub const FIRST_LOGIN: &str = "first_login";

/// What the client says it is running, from `MSG_REQAUTH`.
///
/// A retail PES 2013 sends `ver="PC  1.00"`, `szPatchVersion="1.04"` and
/// `szDLContentsVersion="0.00"`. Worth keeping for the connection, because the
/// client compares versions against what this server reports and parks on
/// "There is a new Data Pack available." when the server's is higher -
/// showing only a spinner, so the cause is invisible from the client.
///
/// The gate cannot use this: it answers `CMD_GET_SVRVERSION` on its own
/// connection, before the client has authenticated anywhere and so before it
/// has claimed anything. What can use it is the same connection's later
/// replies, `CMD_GET_PLAYERINFO`'s `dlcontent` and `patch_version` among them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientVersions {
    pub ver: String,
    pub patch: String,
    pub dlc: String,
}

/// Where a connection remembers them. Shared by the handler that reads the
/// handshake and the handlers that answer later on the same connection.
pub type SharedVersions = std::sync::Arc<std::sync::Mutex<Option<ClientVersions>>>;

impl ClientVersions {
    /// Read out of a `MSG_REQAUTH` request, or `None` if it carries none.
    pub fn of(request: &KvMessage) -> Option<Self> {
        let dlc = request.text("szDLContentsVersion")?;
        Some(Self {
            ver: request.text("ver").unwrap_or_default().to_string(),
            patch: request
                .text("szPatchVersion")
                .unwrap_or_default()
                .to_string(),
            dlc: dlc.to_string(),
        })
    }
}

/// Fields the client sends with [`REQ_AUTH`].
///
/// Named because they are the whole credential surface of this era and nothing
/// yet reads them. Listing them is what makes the gap visible.
pub const AUTH_REQUEST_FIELDS: &[&str] =
    &["uname", "hash", "para_hash", "entry_hash", "tmpRegcode"];

/// Bytes of challenge. Sixteen, rendered as 32 hex characters.
pub const CCODE_BYTES: usize = 16;

/// Answers the two handshake commands.
///
/// Holds the challenge to issue, drawn fresh for each handler unless a test or
/// a capture replay fixes it with [`Handshake::challenge`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    challenge: String,
    first_login: bool,
}

impl Default for Handshake {
    fn default() -> Self {
        Self {
            challenge: default_challenge(),
            first_login: false,
        }
    }
}

/// A challenge from the operating system's random source.
///
/// It is what a login's `hash` covers, so a value an observer could predict or
/// see repeated would let a recorded login be replayed.
fn default_challenge() -> String {
    let mut bytes = [0u8; CCODE_BYTES];
    getrandom::fill(&mut bytes).expect("the operating system has a random source");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Handshake {
    /// Issue this challenge instead of a derived one.
    ///
    /// For tests, and for a deployment reproducing a capture. Truncated or padded
    /// to the observed length, because a client reading a fixed-width field from a
    /// short value reads whatever follows it.
    pub fn challenge(mut self, ccode: &str) -> Self {
        let mut value: String = ccode.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        value.truncate(CCODE_BYTES * 2);
        while value.len() < CCODE_BYTES * 2 {
            value.push('0');
        }
        self.challenge = value;
        self
    }

    /// The challenge this handler issues, as the hex `MSG_CHALLENGE` carries.
    pub fn issued_challenge(&self) -> &str {
        &self.challenge
    }

    /// What to report in [`FIRST_LOGIN`]. See [`crate::account`] for the same
    /// seam under the name the decompile gave it.
    pub fn first_login(mut self, yes: bool) -> Self {
        self.first_login = yes;
        self
    }

    /// Whether this handler owns a command.
    pub fn handles(command: &str) -> bool {
        HANDSHAKE_COMMANDS.contains(&command)
    }

    /// The acknowledgement, which is the first of the two frames.
    pub fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !Self::handles(command) {
            return None;
        }
        Some(envelope::reply_to(request, ResultCode::NoErr))
    }

    /// The second frame, under its own name.
    pub fn follow_up(&self, request: &KvMessage) -> Vec<KvMessage> {
        self.follow_up_for(request, None)
    }

    /// The same, deciding `first_login` per account rather than for everyone.
    ///
    /// An account's first login is the one where it owns no profile yet, which
    /// is exactly the condition the client uses it for: it decides whether to
    /// run the registration flow or go straight on. A deployment with no store
    /// keeps the configured flag, which is what this did for every account
    /// before there was anywhere to look one up.
    pub fn follow_up_for(&self, request: &KvMessage, first_login: Option<bool>) -> Vec<KvMessage> {
        let first_login = first_login.unwrap_or(self.first_login);
        let Some(command) = request.command() else {
            return Vec::new();
        };
        let mut frame = envelope::reply_to(request, ResultCode::NoErr);
        match command {
            REQ_CCODE => {
                frame.set_text(envelope::MSG, CHALLENGE);
                frame.set_text(CCODE, &self.challenge);
            }
            REQ_AUTH => {
                frame.set_text(envelope::MSG, AUTH_RESULT);
                // Text rather than a number. The recorded session carries `"YES"`, and
                // this is one of the few fields where the two spellings are both
                // attested in this project: `CMD_LOGIN` carries the same idea as
                // `account_first_login` and reads as a number.
                frame.set_text(FIRST_LOGIN, yes_no(first_login));
            }
            _ => return Vec::new(),
        }
        vec![frame]
    }
}

fn yes_no(on: bool) -> &'static str {
    if on {
        "YES"
    } else {
        "NO"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 2);
        m.set_text(envelope::MSG, command);
        m
    }

    /// The shape the recorded session carries: an acknowledgement under the request's own
    /// name, then the challenge under a different one, both on the same `rqid`.
    #[test]
    fn a_challenge_request_draws_two_frames() {
        let h = Handshake::default().challenge("00112233445566778899aabbccddeeff");
        let ack = h.answer(&request(REQ_CCODE)).expect("answered");
        assert_eq!(ack.text(envelope::MSG), Some(REQ_CCODE));
        assert_eq!(
            ack.get(CCODE),
            None,
            "the challenge is not on the acknowledgement"
        );

        let extra = h.follow_up(&request(REQ_CCODE));
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].text(envelope::MSG), Some(CHALLENGE));
        assert_eq!(
            extra[0].text(CCODE),
            Some("00112233445566778899aabbccddeeff")
        );
        assert_eq!(
            extra[0].num(envelope::RQID),
            Some(2),
            "both frames carry the request's rqid"
        );
    }

    #[test]
    fn an_auth_request_answers_under_its_own_name() {
        let h = Handshake::default();
        let extra = h.follow_up(&request(REQ_AUTH));
        assert_eq!(extra[0].text(envelope::MSG), Some(AUTH_RESULT));
        assert_eq!(extra[0].text(FIRST_LOGIN), Some("NO"));
        assert_eq!(
            Handshake::default()
                .first_login(true)
                .follow_up(&request(REQ_AUTH))[0]
                .text(FIRST_LOGIN),
            Some("YES"),
        );
    }

    /// A short or dirty value still leaves a field the observed width, because a
    /// client reading a fixed number of characters would otherwise read past it.
    #[test]
    fn the_challenge_is_always_the_observed_width() {
        for given in ["", "abc", "ZZZZ", &"f".repeat(80)] {
            let h = Handshake::default().challenge(given);
            let ccode = h.follow_up(&request(REQ_CCODE))[0]
                .text(CCODE)
                .unwrap()
                .to_string();
            assert_eq!(ccode.len(), CCODE_BYTES * 2, "for {given:?}");
            assert!(
                ccode.chars().all(|c| c.is_ascii_hexdigit()),
                "for {given:?}"
            );
        }
    }

    /// A login's `hash` covers the challenge, so two connections must not be
    /// handed the same one.
    #[test]
    fn the_default_challenge_is_not_a_constant() {
        assert_eq!(default_challenge().len(), CCODE_BYTES * 2);
        assert!(default_challenge().chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(default_challenge(), default_challenge());
    }

    #[test]
    fn nothing_else_is_claimed() {
        assert!(Handshake::default()
            .answer(&request("CMD_GET_PLAYERLIST"))
            .is_none());
        assert!(Handshake::default()
            .follow_up(&request("CMD_GET_PLAYERLIST"))
            .is_empty());
    }
}
