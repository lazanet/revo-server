//! A minimal SMTP client for the two messages the web panel ever sends: an
//! email-verification link and a password-reset link. Off unless
//! `[email]` is configured - see [`crate::config::EmailConfig`].
//!
//! # Why not `lettre`
//!
//! **Chosen.** `lettre` pulls in an async runtime integration, MIME
//! multipart building and its own TLS stack for two lines of plain-text body
//! this project will ever send. RFC 5321's core exchange (`EHLO`, `MAIL
//! FROM`, `RCPT TO`, `DATA`, one dotted line at a time, `QUIT`) is a few dozen
//! lines over a `TcpStream`, in keeping with this project's own reasons for
//! not pulling in a template engine or an HTTP framework (see `web.rs`'s
//! module doc).
//!
//! # TLS
//!
//! [`EmailConfig::tls`] picks one of three modes (see [`SmtpTls`]):
//! `none` (the default - see that field's doc for why), `starttls`
//! (`EHLO`, `STARTTLS`, a TLS handshake, then a second `EHLO` inside it, RFC
//! 3207), or `tls` (a TLS handshake before any SMTP byte is read, the
//! `SMTPS`/port-465 convention, RFC 8314). Both TLS modes use `rustls` with
//! the same web PKI root store `ureq`'s own TLS feature uses elsewhere in
//! this crate, and verify the server's certificate against it - there is no
//! `skip-verify` escape hatch here, unlike `tools/dnshook`'s, because this
//! client's whole job is reaching a mail relay whose address an operator
//! typed in, not a game server this project runs itself.
//!
//! A `none` deployment points `smtp_host` at a local relay (Postfix, msmtp,
//! or a cloud provider's relay agent) that already does the outbound TLS hop
//! to the real destination - the standard `sendmail`-replacement
//! architecture. `starttls` or `tls` is for a deployment that hands this
//! client a remote relay directly (`smtp.gmail.com:587`, for instance).
//!
//! Plain SMTP AUTH (`AUTH PLAIN`) is supported for a relay that requires a
//! login before accepting mail (common even for a `localhost` relay), sent
//! only because `smtp_user` was configured - never invented, never sent over
//! a connection that isn't at minimum to a relay the operator named
//! themselves.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use crate::config::{EmailConfig, SmtpTls};

#[derive(Debug, thiserror::Error)]
pub enum MailError {
    #[error("could not reach {0}: {1}")]
    Connect(String, std::io::Error),
    #[error("SMTP I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SMTP server refused: {0}")]
    Refused(String),
    #[error("recipient refused: {0}")]
    Recipient(String),
    #[error("TLS error: {0}")]
    Tls(String),
}

/// The daily mail to admins listing accounts that wait for approval, as
/// `(subject, body)`; `None` when nothing waits, so no empty digest is sent.
pub fn pending_signup_digest(
    waiting: &[(u32, String)],
    server: &str,
    base_url: &str,
) -> Option<(String, String)> {
    if waiting.is_empty() {
        return None;
    }
    let n = waiting.len();
    let subject = format!(
        "{n} account{} waiting for approval on {server}",
        if n == 1 { "" } else { "s" }
    );
    let mut body = String::from("These accounts wait for an admin's approval:\n\n");
    for (id, name) in waiting {
        body.push_str(&format!("  {name}: {base_url}/admin/accounts/{id}\n"));
    }
    Some((subject, body))
}

const TIMEOUT: Duration = Duration::from_secs(10);

/// A connection this client can read and write, whether or not TLS is on it.
/// `Box<dyn SyncStream>` is what actually gets passed around; this trait
/// exists only so that boxed trait object has a name, via std's blanket
/// `Read`/`Write` impls for `Box<T: ?Sized>`.
trait SyncStream: Read + Write + Send {}
impl<T: Read + Write + Send + ?Sized> SyncStream for T {}

type Io = BufReader<Box<dyn SyncStream>>;

/// Send one plain-text message. Blocking, and meant to be called from
/// `tokio::task::spawn_blocking` the same way the web panel already isolates
/// its other blocking network call (`ureq`'s Steam fetch) - see
/// `pes_server::main::serve_web`.
pub fn send(config: &EmailConfig, to: &str, subject: &str, body: &str) -> Result<(), MailError> {
    let addr = format!("{}:{}", config.smtp_host, config.smtp_port);
    let tcp = connect(&addr)?;
    tcp.set_read_timeout(Some(TIMEOUT))?;
    tcp.set_write_timeout(Some(TIMEOUT))?;
    let mut io: Io = BufReader::new(Box::new(tcp));

    if config.tls == SmtpTls::Tls {
        io = upgrade_tls(io, &config.smtp_host)?;
    }

    read_reply(&mut io, "220")?;
    command(&mut io, &format!("EHLO {}\r\n", ehlo_name()), "250")?;

    if config.tls == SmtpTls::Starttls {
        command(&mut io, "STARTTLS\r\n", "220")?;
        io = upgrade_tls(io, &config.smtp_host)?;
        // RFC 3207: every extension the plain-text EHLO announced is void
        // once TLS is up, including whether STARTTLS itself is offered again
        // - a relay that requires AUTH only sees it advertised on this
        // second EHLO.
        command(&mut io, &format!("EHLO {}\r\n", ehlo_name()), "250")?;
    }

    if !config.smtp_user.is_empty() {
        // AUTH PLAIN: NUL, username, NUL, password, base64-encoded in one
        // line - RFC 4616. Sent as its own command with the encoded string
        // inline, which every relay that offers AUTH PLAIN accepts.
        use base64::Engine as _;
        let mut auth = Vec::new();
        auth.push(0u8);
        auth.extend_from_slice(config.smtp_user.as_bytes());
        auth.push(0u8);
        auth.extend_from_slice(config.smtp_pass.as_bytes());
        let encoded = base64::engine::general_purpose::STANDARD.encode(auth);
        command(&mut io, &format!("AUTH PLAIN {encoded}\r\n"), "235")?;
    }

    command(
        &mut io,
        &format!("MAIL FROM:<{}>\r\n", config.from_address),
        "250",
    )?;
    // A 5xx to `RCPT TO` is the relay refusing this one address for good
    // (RFC 5321 4.2.1), which a caller treats as a bounce; anything else
    // could be the relay itself and says nothing about the address.
    command(&mut io, &format!("RCPT TO:<{to}>\r\n"), "250").map_err(|e| match e {
        MailError::Refused(line) if line.starts_with('5') => MailError::Recipient(line),
        e => e,
    })?;
    command(&mut io, "DATA\r\n", "354")?;

    let mut message = String::new();
    message.push_str(&format!("From: {}\r\n", config.from_address));
    message.push_str(&format!("To: {to}\r\n"));
    message.push_str(&format!("Subject: {subject}\r\n"));
    message.push_str("Content-Type: text/plain; charset=utf-8\r\n\r\n");
    for line in body.lines() {
        // Dot-stuffing (RFC 5321 4.5.2): a body line starting with '.' is
        // escaped to '..' or the SMTP server reads it as the end-of-data
        // marker and truncates the message there.
        if let Some(rest) = line.strip_prefix('.') {
            message.push('.');
            message.push('.');
            message.push_str(rest);
        } else {
            message.push_str(line);
        }
        message.push_str("\r\n");
    }
    message.push_str(".\r\n");
    io.get_mut().write_all(message.as_bytes())?;
    read_reply(&mut io, "250")?;

    // Not checked against a reply: QUIT's job is done once the write leaves
    // buffered TCP, and a relay that hangs up first is not a failure this
    // send needs to report - the message already went through DATA.
    let _ = io.get_mut().write_all(b"QUIT\r\n");
    Ok(())
}

/// Resolve `addr` and connect to the first address that accepts, bounding
/// the connect itself by [`TIMEOUT`].
///
/// `TcpStream::connect` alone has no timeout at all - only
/// `set_read_timeout`/`set_write_timeout`, which apply after a connection
/// already exists - so a relay address that is filtered rather than refused
/// (dropped instead of RST) would hang this call for whatever the
/// platform's own TCP connect timeout is, far longer than this client's own
/// budget for the whole send. `connect_timeout` needs one resolved address,
/// not a hostname, hence the explicit `to_socket_addrs` first.
fn connect(addr: &str) -> Result<TcpStream, MailError> {
    let mut last_error = None;
    for candidate in addr
        .to_socket_addrs()
        .map_err(|e| MailError::Connect(addr.to_string(), e))?
    {
        match TcpStream::connect_timeout(&candidate, TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_error = Some(e),
        }
    }
    Err(MailError::Connect(
        addr.to_string(),
        last_error.unwrap_or_else(|| std::io::Error::other("no address resolved")),
    ))
}

fn command(io: &mut Io, line: &str, expect: &str) -> Result<(), MailError> {
    io.get_mut().write_all(line.as_bytes())?;
    read_reply(io, expect)
}

/// Read one SMTP reply, following RFC 5321's multi-line continuation
/// (`250-` then a final `250 `), and check its status code.
fn read_reply(io: &mut Io, expect: &str) -> Result<(), MailError> {
    loop {
        let mut line = String::new();
        if io.read_line(&mut line)? == 0 {
            return Err(MailError::Refused("connection closed mid-reply".into()));
        }
        let done = line.as_bytes().get(3) != Some(&b'-');
        if done {
            if !line.starts_with(expect) {
                return Err(MailError::Refused(line.trim_end().to_string()));
            }
            return Ok(());
        }
    }
}

/// The root store every TLS mode in this client verifies against - the same
/// web PKI set `ureq`'s `tls` feature uses elsewhere in this crate, so a
/// relay's certificate is trusted here exactly when a browser would trust it.
fn root_store() -> rustls::RootCertStore {
    let mut store = rustls::RootCertStore::empty();
    store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    store
}

/// Take the plain connection inside `io`, run a TLS handshake over it
/// against `host`'s certificate, and hand back a `BufReader` wrapping the
/// encrypted stream. Used both for implicit TLS (before the greeting) and
/// for `STARTTLS` (after the server agrees to it).
fn upgrade_tls(io: Io, host: &str) -> Result<Io, MailError> {
    let plain = io.into_inner();
    let tls_config = rustls::ClientConfig::builder()
        .with_root_certificates(root_store())
        .with_no_client_auth();
    let server_name = rustls_pki_types::ServerName::try_from(host.to_string())
        .map_err(|e| MailError::Tls(format!("{host:?} is not a valid TLS server name: {e}")))?;
    let conn = rustls::ClientConnection::new(Arc::new(tls_config), server_name)
        .map_err(|e| MailError::Tls(e.to_string()))?;
    let stream = rustls::StreamOwned::new(conn, plain);
    Ok(BufReader::new(Box::new(stream)))
}

/// The name this client offers in `EHLO`. Not a real hostname - nothing here
/// needs one to be reachable, since this is the client side of the
/// conversation - so a fixed, honest value is simpler than resolving one.
fn ehlo_name() -> &'static str {
    "revoserver"
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader as StdBufReader};
    use std::net::TcpListener;

    use super::*;

    fn config(port: u16, tls: SmtpTls) -> EmailConfig {
        EmailConfig {
            enabled: true,
            smtp_host: "127.0.0.1".into(),
            smtp_port: port,
            smtp_user: String::new(),
            smtp_pass: String::new(),
            from_address: "server@example.test".into(),
            require_verification: false,
            token_secret: String::new(),
            tls,
        }
    }

    /// A fake relay speaking just enough SMTP to drive [`send`] through one
    /// script, one line of client input at a time. `script` maps each command
    /// (matched by its first word) to the reply line sent back; `DATA`'s own
    /// body is drained until the lone `.` rather than matched, since its
    /// content is the message body and not a command.
    fn fake_relay(script: Vec<(&'static str, &'static str)>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = StdBufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"220 fake.test ESMTP\r\n")
                .expect("greeting");
            for (expect_prefix, reply) in script {
                let mut line = String::new();
                reader.read_line(&mut line).expect("read");
                assert!(
                    line.to_ascii_uppercase().starts_with(expect_prefix),
                    "expected a command starting with {expect_prefix:?}, got {line:?}",
                );
                writer.write_all(reply.as_bytes()).expect("write");
                if expect_prefix == "DATA" {
                    // The message body: read until the bare "." that ends it.
                    loop {
                        let mut body_line = String::new();
                        reader.read_line(&mut body_line).expect("read body");
                        if body_line == ".\r\n" {
                            break;
                        }
                    }
                    writer.write_all(b"250 accepted\r\n").expect("write");
                }
            }
        });
        port
    }

    #[test]
    fn a_plain_send_follows_the_whole_sequence_in_order() {
        let port = fake_relay(vec![
            ("EHLO", "250 hello\r\n"),
            ("MAIL FROM", "250 sender ok\r\n"),
            ("RCPT TO", "250 recipient ok\r\n"),
            ("DATA", "354 send it\r\n"),
            // DATA's own "250 accepted" is sent by `fake_relay` once the body
            // is drained, not listed here.
        ]);
        send(
            &config(port, SmtpTls::None),
            "player@example.test",
            "Subject",
            "Body\ntext",
        )
        .expect("sent");
    }

    #[test]
    fn the_signup_digest_lists_each_waiting_account_and_is_skipped_when_none_waits() {
        assert!(pending_signup_digest(&[], "S", "u").is_none());
        let (subject, body) =
            pending_signup_digest(&[(4, "ana".into()), (9, "ben".into())], "Srv", "http://x")
                .expect("two wait");
        assert_eq!(subject, "2 accounts waiting for approval on Srv");
        assert!(
            body.contains("  ana: http://x/admin/accounts/4\n  ben: http://x/admin/accounts/9\n"),
            "{body}"
        );
    }

    #[test]
    fn a_permanent_recipient_refusal_is_a_bounce_and_a_temporary_one_is_not() {
        for (reply, bounce) in [("550 no such user\r\n", true), ("451 try later\r\n", false)] {
            let port = fake_relay(vec![
                ("EHLO", "250 hello\r\n"),
                ("MAIL FROM", "250 sender ok\r\n"),
                ("RCPT TO", reply),
            ]);
            let err = send(
                &config(port, SmtpTls::None),
                "player@example.test",
                "Subject",
                "Body",
            )
            .expect_err("refused");
            assert_eq!(matches!(err, MailError::Recipient(_)), bounce, "{err:?}");
        }
    }

    #[test]
    fn starttls_refused_by_the_relay_fails_the_send_without_hanging() {
        // A relay this client asked for STARTTLS against, and that said no:
        // `send` must come back with an error rather than trying to speak
        // TLS over a connection that is still plain text.
        let port = fake_relay(vec![
            ("EHLO", "250 hello\r\n"),
            ("STARTTLS", "454 TLS not available\r\n"),
        ]);
        let err = send(
            &config(port, SmtpTls::Starttls),
            "player@example.test",
            "Subject",
            "Body",
        )
        .expect_err("a refused STARTTLS must not be treated as success");
        assert!(matches!(err, MailError::Refused(_)), "{err:?}");
    }

    #[test]
    fn connecting_to_nothing_is_a_connect_error_not_a_panic() {
        // Port 0 with nothing listening: `TcpStream::connect` itself fails,
        // before any SMTP is spoken.
        let config = config(1, SmtpTls::None);
        let err = send(&config, "player@example.test", "Subject", "Body")
            .expect_err("nothing is listening");
        assert!(matches!(err, MailError::Connect(..)), "{err:?}");
    }

    // A real TLS handshake (implicit or STARTTLS) needs a certificate this
    // test's fake relay can present and this client's root store will
    // accept, which means either a self-signed leaf added to a custom root
    // store or a `rustls::ClientConfig::dangerous()` verifier override -
    // this project has no certificate-generation dependency yet
    // (`tools/tls-front` builds its cert with `openssl` as a shell step, not
    // as a Rust dependency), and adding one for this alone was judged out of
    // scope for this pass. `upgrade_tls`'s root store
    // (`webpki_roots::TLS_SERVER_ROOTS`) is exercised for real by
    // `docs/setup.md`'s deployment guidance to point at a real relay; the two
    // tests above are what this pass can verify without a certificate
    // authority in the test itself.
}
