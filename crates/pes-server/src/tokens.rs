//! Signed, expiring, single-purpose tokens for a link sent by email: "verify
//! this address" and "reset this password". Neither the database nor a
//! server-held session backs these - the token itself carries everything
//! needed to check it, which is what lets a password-reset link work in a
//! mail client that opens it hours later in a different browser with no
//! cookie from this session at all.
//!
//! # Why not a random value looked up in a table
//!
//! That would work too, and is what a session cookie already does elsewhere
//! in this panel. The reason this is different: an HMAC needs no table to
//! clean up, no migration, and no lock - the three things a mailed link,
//! which nothing guarantees is ever clicked, would otherwise leave behind
//! indefinitely. The cost is the one this module exists to manage: the
//! secret that signs a token must survive a restart, or every outstanding
//! link breaks at once - see [`Config`](crate::config::Config)'s
//! `web.token_secret`.

use hmac::{Hmac, Mac};
use pes_world::ids::UserId;
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

/// Signed and time-limited. `purpose` is bound into the signature but never
/// carried in the token itself, so a link issued to verify an email cannot be
/// replayed at the password-reset endpoint even though both share this
/// format: [`verify`] only accepts a signature matching the purpose it was
/// asked to check.
pub fn issue(secret: &[u8], purpose: &str, account: UserId, ttl: std::time::Duration) -> String {
    let expires = now_unix() + ttl.as_secs();
    let sig = sign(secret, account, expires, purpose);
    format!("{}.{expires}.{sig}", account.get())
}

/// The account `token` names, if its signature is valid for `purpose`, it has
/// not expired, and `secret` matches what issued it. One failure reason
/// covers all three: telling a forged token apart from an expired one gives
/// an attacker a free oracle for neither reason to hand out.
pub fn verify(secret: &[u8], purpose: &str, token: &str) -> Option<UserId> {
    let mut parts = token.splitn(3, '.');
    let account: u32 = parts.next()?.parse().ok()?;
    let expires: u64 = parts.next()?.parse().ok()?;
    let sig = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if now_unix() > expires {
        return None;
    }
    let account = UserId(account);
    let expected = sign(secret, account, expires, purpose);
    // Constant-time: a timing difference between "wrong by the first byte"
    // and "wrong by the last" is exactly the oracle a MAC comparison exists
    // to deny an attacker guessing it one byte at a time.
    if expected.as_bytes().ct_eq(sig.as_bytes()).into() {
        Some(account)
    } else {
        None
    }
}

/// How long a six-digit code lives: it is good for the 15-minute window it
/// was issued in and the one after, so a player has between 15 and 30
/// minutes. **Chosen.**
pub const CODE_WINDOW_SECS: u64 = 15 * 60;

/// The six-digit code for `account` and `binding` (the address it confirms),
/// for the window containing `now`. Nothing is stored: the same inputs give
/// the same digits, and the code is bound to the address so one issued for an
/// old address confirms nothing after a change.
pub fn code_at(secret: &[u8], purpose: &str, account: UserId, binding: &str, now: u64) -> String {
    let window = now / CODE_WINDOW_SECS;
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts a key of any length");
    mac.update(b"code:");
    mac.update(purpose.as_bytes());
    mac.update(b":");
    mac.update(account.get().to_be_bytes().as_slice());
    mac.update(window.to_be_bytes().as_slice());
    mac.update(binding.to_ascii_lowercase().as_bytes());
    let digest = mac.finalize().into_bytes();
    let n = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    format!("{:06}", n % 1_000_000)
}

/// [`code_at`] for now.
pub fn code(secret: &[u8], purpose: &str, account: UserId, binding: &str) -> String {
    code_at(secret, purpose, account, binding, now_unix())
}

/// Whether `typed` is the current or the previous window's code.
pub fn check_code_at(
    secret: &[u8],
    purpose: &str,
    account: UserId,
    binding: &str,
    typed: &str,
    now: u64,
) -> bool {
    let typed = typed.trim();
    [now, now.saturating_sub(CODE_WINDOW_SECS)]
        .iter()
        .any(|at| {
            let expected = code_at(secret, purpose, account, binding, *at);
            bool::from(expected.as_bytes().ct_eq(typed.as_bytes()))
        })
}

/// [`check_code_at`] for now.
pub fn check_code(
    secret: &[u8],
    purpose: &str,
    account: UserId,
    binding: &str,
    typed: &str,
) -> bool {
    check_code_at(secret, purpose, account, binding, typed, now_unix())
}

fn sign(secret: &[u8], account: UserId, expires: u64, purpose: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts a key of any length");
    mac.update(account.get().to_be_bytes().as_slice());
    mac.update(expires.to_be_bytes().as_slice());
    mac.update(b":");
    mac.update(purpose.as_bytes());
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"test secret, at least this long";

    #[test]
    fn a_freshly_issued_token_verifies_for_its_own_purpose() {
        let token = issue(
            SECRET,
            "verify-email",
            UserId(7),
            std::time::Duration::from_secs(3600),
        );
        assert_eq!(verify(SECRET, "verify-email", &token), Some(UserId(7)));
    }

    #[test]
    fn a_token_does_not_verify_for_a_different_purpose() {
        let token = issue(
            SECRET,
            "verify-email",
            UserId(7),
            std::time::Duration::from_secs(3600),
        );
        assert_eq!(
            verify(SECRET, "reset-password", &token),
            None,
            "purpose-crossing replay must fail"
        );
    }

    #[test]
    fn a_token_does_not_verify_under_a_different_secret() {
        let token = issue(
            SECRET,
            "verify-email",
            UserId(7),
            std::time::Duration::from_secs(3600),
        );
        assert_eq!(
            verify(b"a different secret entirely", "verify-email", &token),
            None
        );
    }

    #[test]
    fn an_expired_token_is_refused() {
        let token = issue(
            SECRET,
            "verify-email",
            UserId(7),
            std::time::Duration::from_secs(0),
        );
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert_eq!(verify(SECRET, "verify-email", &token), None);
    }

    #[test]
    fn a_tampered_account_id_is_refused() {
        let token = issue(
            SECRET,
            "verify-email",
            UserId(7),
            std::time::Duration::from_secs(3600),
        );
        let forged = token.replacen("7.", "8.", 1);
        assert_eq!(verify(SECRET, "verify-email", &forged), None);
    }

    #[test]
    fn a_code_is_six_digits_and_holds_for_two_windows_only() {
        let at = 10 * CODE_WINDOW_SECS;
        let code = code_at(SECRET, "verify-email", UserId(7), "A@b.c", at);
        assert_eq!(code.len(), 6);
        assert!(code.bytes().all(|b| b.is_ascii_digit()));
        let ok = |typed: &str, now: u64| {
            check_code_at(SECRET, "verify-email", UserId(7), "a@B.c", typed, now)
        };
        assert!(ok(&code, at + 5));
        assert!(ok(&code, at + CODE_WINDOW_SECS + 5), "the next window");
        assert!(!ok(&code, at + 2 * CODE_WINDOW_SECS + 5), "expired");
        assert!(!check_code_at(
            SECRET,
            "verify-email",
            UserId(8),
            "a@b.c",
            &code,
            at
        ));
        assert!(!check_code_at(
            SECRET,
            "verify-email",
            UserId(7),
            "x@b.c",
            &code,
            at
        ));
        assert!(!check_code_at(
            SECRET,
            "reset-password",
            UserId(7),
            "a@b.c",
            &code,
            at
        ));
        assert!(!ok("", at) && !ok("12345", at));
    }

    #[test]
    fn garbage_input_does_not_panic() {
        assert_eq!(verify(SECRET, "verify-email", ""), None);
        assert_eq!(verify(SECRET, "verify-email", "not.a.token"), None);
        assert_eq!(verify(SECRET, "verify-email", "only-one-part"), None);
        assert_eq!(verify(SECRET, "verify-email", "1.2.3.4"), None);
    }
}
