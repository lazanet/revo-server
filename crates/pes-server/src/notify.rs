//! Where an account-verification or password-reset message actually goes,
//! behind one interface the web panel calls instead of `crate::mail`
//! directly.
//!
//! # Channels
//!
//! - [`SmtpNotifier`] - `crate::mail`, looking the address up by account so
//!   every channel takes the same `account: UserId` rather than the caller
//!   passing an address around.
//! - [`GameChatNotifier`] - a line to every live connection of the account,
//!   via [`pes_world::command::Command::AdminNotifyAccount`], the same path
//!   an admin's mute or kick already reaches the World through
//!   (`pes_runtime::RuntimeHandle`).
//! - [`WebhookNotifier`] - one JSON `POST` to an operator-configured URL (a
//!   Discord, Matrix or Telegram bridge, typically), off unless a URL is
//!   configured.
//!
//! # Why the in-game channel never carries a credential
//!
//! **Chosen.** A password-reset link or code is a bearer credential: whoever
//! has it can set that account's password. Game chat has no channel-level
//! guarantee that only the account's own player reads it - a spectator in
//! the same room, a screen someone else is watching, a stream - the way an
//! email inbox is at least gated by that address's own mailbox. Konami's
//! chat is also plain text with no framing this project controls for
//! sensitive content once it leaves the World. So [`GameChatNotifier`]
//! answers [`AccountNotifier::carries_credential`] with `false` for every
//! purpose this module has, and [`NotifierChain`] never counts its delivery
//! as having satisfied a credential-bearing notification - see
//! [`NotifierChain::notify`].
//!
//! Email verification is judged the same way and not just for consistency:
//! verifying an address means proving the account controls *that address*,
//! which is only established by something arriving there. Handing the same
//! proof out over a channel that has nothing to do with that address would
//! let an account "verify" an email it does not control, which defeats the
//! feature. So [`GameChatNotifier`] sends a courtesy line for both purposes
//! ("a verification email was sent", "a password reset was requested")
//! naming where to look or who to ask, and nothing that could be typed into
//! either flow.
//!
//! A deployment with no email and no webhook configured therefore cannot
//! deliver a password reset through this module at all, and the web panel
//! says so plainly rather than claiming success - see
//! `WebApp::do_forgot_password`.

use std::sync::{Arc, Mutex};

use pes_runtime::RuntimeMsg;
use pes_world::command::Command;
use pes_world::ids::UserId;

use crate::config::EmailConfig;
use crate::web::OnlineBoard;

/// What a notification is for. Bound into [`Notification`] so a channel can
/// tell a reset from a verification without parsing `subject`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    VerifyEmail,
    ResetPassword,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Purpose::VerifyEmail => "verify-email",
            Purpose::ResetPassword => "reset-password",
        }
    }
}

/// One message to an account, in the two forms a channel might need.
pub struct Notification<'a> {
    pub purpose: Purpose,
    pub account: UserId,
    pub subject: &'a str,
    /// The full message, carrying the actual link. Only read by a channel
    /// whose [`AccountNotifier::carries_credential`] is `true`.
    pub credential_body: &'a str,
    /// A credential-free line safe for a channel that cannot carry the
    /// credential itself - what [`GameChatNotifier`] actually sends.
    pub courtesy: &'a str,
}

/// Whether a channel actually reached the player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Delivered,
    /// Human-readable, logged rather than shown to the player verbatim - see
    /// the callers in `web.rs`, which never repeat a channel's own reason
    /// back to an unauthenticated visitor.
    NotDelivered(String),
}

/// One way to reach an account with a notification.
pub trait AccountNotifier: Send + Sync {
    /// Whether this channel can carry `Notification::credential_body` at
    /// all. `true` by default; [`GameChatNotifier`] is the one exception in
    /// this module - see its module-level doc for why.
    fn carries_credential(&self) -> bool {
        true
    }

    fn notify(&self, n: &Notification) -> Delivery;
}

/// Tries each configured channel in order. See the module doc for why a
/// channel that cannot carry the credential never counts as delivery.
#[derive(Clone)]
pub struct NotifierChain(Vec<Arc<dyn AccountNotifier>>);

impl NotifierChain {
    pub fn new(channels: Vec<Arc<dyn AccountNotifier>>) -> Self {
        Self(channels)
    }

    /// Every configured channel is given the chance to send whatever it can
    /// (a credential-carrying channel gets a real shot at delivering the
    /// notification; a courtesy-only one like [`GameChatNotifier`] still
    /// fires, best-effort, so an online player at least hears something is
    /// happening) - but only a credential-carrying channel's own delivery
    /// decides what this method returns, and the first one to succeed stops
    /// the loop.
    pub fn notify(&self, n: &Notification) -> Delivery {
        let mut last = Delivery::NotDelivered("no delivery channel configured".into());
        for channel in &self.0 {
            let result = channel.notify(n);
            if !channel.carries_credential() {
                continue;
            }
            if result == Delivery::Delivered {
                return result;
            }
            last = result;
        }
        last
    }

    /// Whether any configured channel could actually carry a credential, for
    /// the page to say up front that nothing can be sent rather than trying
    /// and reporting a manufactured failure. See `WebApp::do_forgot_password`.
    pub fn has_credential_channel(&self) -> bool {
        self.0.iter().any(|c| c.carries_credential())
    }
}

/// Looks an account's email up and sends through `crate::mail`.
pub struct SmtpNotifier {
    identity: Arc<Mutex<pes_storage_sqlite::SqliteIdentity>>,
    config: EmailConfig,
}

impl SmtpNotifier {
    pub fn new(
        identity: Arc<Mutex<pes_storage_sqlite::SqliteIdentity>>,
        config: EmailConfig,
    ) -> Self {
        Self { identity, config }
    }
}

impl AccountNotifier for SmtpNotifier {
    fn notify(&self, n: &Notification) -> Delivery {
        if !self.config.enabled {
            return Delivery::NotDelivered("email not configured".into());
        }
        let email = match self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .email_of(n.account)
        {
            Ok(Some((email, _verified))) => email,
            Ok(None) => return Delivery::NotDelivered("no email on file".into()),
            Err(e) => {
                return Delivery::NotDelivered(format!("could not read the account's email: {e}"))
            }
        };
        match crate::mail::send(&self.config, &email, n.subject, n.credential_body) {
            Ok(()) => Delivery::Delivered,
            Err(e) => Delivery::NotDelivered(e.to_string()),
        }
    }
}

/// A line to every live connection of the account, via the World.
///
/// Never carries a credential - see the module doc. Whether the account is
/// online is read from the same cached board the admin panel's online list
/// already reads (`OnlineBoard`, refreshed about once a second by the
/// runtime's observer), not from a fresh World query: this call is on the
/// web panel's request path and must not block on the game runtime.
pub struct GameChatNotifier {
    runtime: pes_runtime::RuntimeHandle,
    online: OnlineBoard,
}

impl GameChatNotifier {
    pub fn new(runtime: pes_runtime::RuntimeHandle, online: OnlineBoard) -> Self {
        Self { runtime, online }
    }

    fn is_online(&self, account: UserId) -> bool {
        self.online
            .lock()
            .expect("no panic holds this lock")
            .iter()
            .any(|p| p.account == Some(account))
    }
}

impl AccountNotifier for GameChatNotifier {
    fn carries_credential(&self) -> bool {
        false
    }

    fn notify(&self, n: &Notification) -> Delivery {
        if !self.is_online(n.account) {
            return Delivery::NotDelivered("player offline".into());
        }
        let text = format!("{}: {}", n.subject, n.courtesy);
        if self
            .runtime
            .try_send(RuntimeMsg::Command(Command::AdminNotifyAccount {
                account: n.account,
                text,
            }))
        {
            Delivery::Delivered
        } else {
            Delivery::NotDelivered("the game runtime is not accepting commands".into())
        }
    }
}

/// One JSON `POST` to an operator-configured URL. Off unless a URL is
/// configured - see `crate::config::NotifyConfig::webhook_url`.
pub struct WebhookNotifier {
    url: String,
    timeout: std::time::Duration,
}

impl WebhookNotifier {
    pub fn new(url: String) -> Self {
        Self {
            url,
            timeout: std::time::Duration::from_secs(10),
        }
    }
}

impl AccountNotifier for WebhookNotifier {
    fn notify(&self, n: &Notification) -> Delivery {
        if self.url.is_empty() {
            return Delivery::NotDelivered("no webhook url configured".into());
        }
        let body = serde_json::json!({
            "purpose": n.purpose.as_str(),
            "account": n.account.get(),
            "subject": n.subject,
            "body": n.credential_body,
        });
        let agent = ureq::AgentBuilder::new().timeout(self.timeout).build();
        match agent
            .post(&self.url)
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
        {
            Ok(response) if (200..300).contains(&response.status()) => Delivery::Delivered,
            Ok(response) => {
                Delivery::NotDelivered(format!("webhook returned {}", response.status()))
            }
            Err(e) => Delivery::NotDelivered(format!("webhook request failed: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn notification(purpose: Purpose) -> Notification<'static> {
        Notification {
            purpose,
            account: UserId(1),
            subject: "Subject",
            credential_body: "the real link",
            courtesy: "a courtesy line",
        }
    }

    struct Fake {
        credential: bool,
        result: Delivery,
        calls: AtomicUsize,
    }

    impl AccountNotifier for Fake {
        fn carries_credential(&self) -> bool {
            self.credential
        }
        fn notify(&self, _n: &Notification) -> Delivery {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.result.clone()
        }
    }

    #[test]
    fn the_first_credential_channel_to_deliver_stops_the_chain() {
        let first = Arc::new(Fake {
            credential: true,
            result: Delivery::Delivered,
            calls: AtomicUsize::new(0),
        });
        let second = Arc::new(Fake {
            credential: true,
            result: Delivery::Delivered,
            calls: AtomicUsize::new(0),
        });
        let chain = NotifierChain::new(vec![first.clone(), second.clone()]);
        assert_eq!(
            chain.notify(&notification(Purpose::VerifyEmail)),
            Delivery::Delivered
        );
        assert_eq!(first.calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            second.calls.load(Ordering::Relaxed),
            0,
            "the chain must not try a channel past one that delivered"
        );
    }

    #[test]
    fn falls_through_to_the_next_channel_when_the_first_does_not_deliver() {
        let first = Arc::new(Fake {
            credential: true,
            result: Delivery::NotDelivered("no email on file".into()),
            calls: AtomicUsize::new(0),
        });
        let second = Arc::new(Fake {
            credential: true,
            result: Delivery::Delivered,
            calls: AtomicUsize::new(0),
        });
        let chain = NotifierChain::new(vec![first, second.clone()]);
        assert_eq!(
            chain.notify(&notification(Purpose::VerifyEmail)),
            Delivery::Delivered
        );
        assert_eq!(second.calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_courtesy_only_channel_never_counts_as_delivery() {
        // A game-chat-shaped channel that "delivers" (the player is online
        // and the line went out) must not stop the chain from also trying an
        // email channel, because the courtesy line never carried the
        // credential.
        let game = Arc::new(Fake {
            credential: false,
            result: Delivery::Delivered,
            calls: AtomicUsize::new(0),
        });
        let email = Arc::new(Fake {
            credential: true,
            result: Delivery::Delivered,
            calls: AtomicUsize::new(0),
        });
        let chain = NotifierChain::new(vec![game.clone(), email.clone()]);
        assert_eq!(
            chain.notify(&notification(Purpose::ResetPassword)),
            Delivery::Delivered
        );
        assert_eq!(
            game.calls.load(Ordering::Relaxed),
            1,
            "the courtesy channel still fires"
        );
        assert_eq!(
            email.calls.load(Ordering::Relaxed),
            1,
            "but the chain still needs a real deliverer"
        );
    }

    #[test]
    fn no_configured_channel_is_not_delivered() {
        let chain = NotifierChain::new(vec![]);
        assert_eq!(
            chain.notify(&notification(Purpose::ResetPassword)),
            Delivery::NotDelivered("no delivery channel configured".into()),
        );
    }

    #[test]
    fn has_credential_channel_ignores_courtesy_only_ones() {
        let game: Arc<dyn AccountNotifier> = Arc::new(Fake {
            credential: false,
            result: Delivery::Delivered,
            calls: AtomicUsize::new(0),
        });
        assert!(!NotifierChain::new(vec![game.clone()]).has_credential_channel());
        let email: Arc<dyn AccountNotifier> = Arc::new(Fake {
            credential: true,
            result: Delivery::Delivered,
            calls: AtomicUsize::new(0),
        });
        assert!(NotifierChain::new(vec![game, email]).has_credential_channel());
    }

    #[test]
    fn game_chat_never_claims_to_carry_a_credential() {
        let notifier = GameChatNotifier::new(fake_runtime().0, Arc::new(Mutex::new(Vec::new())));
        assert!(!notifier.carries_credential());
    }

    #[test]
    fn game_chat_reports_not_delivered_when_the_account_is_offline() {
        let (handle, _rt) = fake_runtime();
        let notifier = GameChatNotifier::new(handle, Arc::new(Mutex::new(Vec::new())));
        assert_eq!(
            notifier.notify(&notification(Purpose::VerifyEmail)),
            Delivery::NotDelivered("player offline".into()),
        );
    }

    #[test]
    fn game_chat_sends_when_the_account_is_online() {
        let (handle, _rt) = fake_runtime();
        let online: OnlineBoard = Arc::new(Mutex::new(vec![pes_world::world::OnlinePlayer {
            profile: pes_world::ids::ProfileId(1),
            conn: pes_world::ids::ConnId(1),
            account: Some(UserId(1)),
            title: pes_proto::Title::Pes6,
            name: "p1".into(),
            lobby: None,
            room: None,
            playing: false,
            address: None,
        }]));
        let notifier = GameChatNotifier::new(handle, online);
        assert_eq!(
            notifier.notify(&notification(Purpose::VerifyEmail)),
            Delivery::Delivered
        );
    }

    /// A `RuntimeHandle` with nothing consuming its channel, just to exercise
    /// `try_send`'s success path without standing up a real World. The
    /// `Runtime` is kept alive alongside the handle: dropping it would close
    /// the channel and turn every `try_send` into a failure.
    fn fake_runtime() -> (pes_runtime::RuntimeHandle, pes_runtime::Runtime) {
        let world = pes_world::World::new(std::iter::empty());
        let (rt, handle) =
            pes_runtime::Runtime::new(world, pes_era_fixedbinary::Pes6Profile::new(), 8);
        (handle, rt)
    }

    #[test]
    fn smtp_not_delivered_when_email_is_disabled() {
        let identity = Arc::new(Mutex::new(
            pes_storage_sqlite::SqliteIdentity::open(":memory:").expect("open"),
        ));
        let notifier = SmtpNotifier::new(identity, EmailConfig::default());
        assert_eq!(
            notifier.notify(&notification(Purpose::ResetPassword)),
            Delivery::NotDelivered("email not configured".into()),
        );
    }

    #[test]
    fn webhook_not_delivered_with_no_url_configured() {
        let notifier = WebhookNotifier::new(String::new());
        assert_eq!(
            notifier.notify(&notification(Purpose::ResetPassword)),
            Delivery::NotDelivered("no webhook url configured".into()),
        );
    }

    #[test]
    fn webhook_posts_the_notification_as_json() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let received = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            let mut request_line = String::new();
            reader.read_line(&mut request_line).expect("request line");
            let mut content_length = 0usize;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).expect("header");
                if header == "\r\n" {
                    break;
                }
                if let Some(len) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_length = len.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0u8; content_length];
            std::io::Read::read_exact(&mut reader, &mut body).expect("body");
            writer
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .expect("respond");
            (request_line, String::from_utf8(body).expect("utf8"))
        });
        let notifier = WebhookNotifier::new(format!("http://127.0.0.1:{port}/hook"));
        assert_eq!(
            notifier.notify(&notification(Purpose::ResetPassword)),
            Delivery::Delivered
        );
        let (request_line, body) = received.join().expect("server thread");
        assert!(request_line.starts_with("POST"), "{request_line}");
        assert!(body.contains("\"reset-password\""), "{body}");
        assert!(body.contains("\"the real link\""), "{body}");
    }
}
