//! Registration's captcha or proof-of-work gate. Off unless
//! [`CaptchaConfig`] names a provider - see its doc for why each field
//! exists.
//!
//! Three providers:
//!
//! - **hCaptcha** and **Turnstile** verify a browser-solved challenge with a
//!   server-to-server POST to the provider's own API. The HTTP call only
//!   happens when one of these is configured (never for `"none"` or
//!   `"pow"`), using `ureq`, already a dependency for the Steam profile
//!   fetch in `steam_verify.rs`.
//! - **`pow`** is self-hosted: no third party, no network call, and no
//!   server-side state either - the challenge is a signed, expiring value
//!   the same way `crate::tokens` signs a mailed link, so there is nothing
//!   to look up or clean up. The browser finds a nonce making
//!   `sha256(challenge ':' nonce)` start with enough zero bits, using
//!   `crypto.subtle`, which every browser this panel's users have ships
//!   built in - no crypto library shipped to the browser either.

use std::net::IpAddr;

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::config::CaptchaConfig;

type HmacSha256 = Hmac<Sha256>;

/// The HTML this provider needs inside the registration form: a widget (for
/// hCaptcha/Turnstile) or a challenge and a status line (for PoW). Empty for
/// `"none"`. `secret` is the same value [`verify`] checks against, kept here
/// only for `"pow"` since the other two need no per-request secret at all.
pub fn widget(config: &CaptchaConfig, secret: &[u8]) -> String {
    match config.provider.as_str() {
        "hcaptcha" => format!(
            "<script src=\"https://js.hcaptcha.com/1/api.js\" async defer></script>\
             <div class=\"h-captcha\" data-sitekey=\"{}\"></div>",
            html_escape(&config.site_key)
        ),
        "turnstile" => format!(
            "<script src=\"https://challenges.cloudflare.com/turnstile/v0/api.js\" async defer></script>\
             <div class=\"cf-turnstile\" data-sitekey=\"{}\"></div>",
            html_escape(&config.site_key)
        ),
        "pow" => pow_widget(issue_challenge(secret), config.pow_difficulty),
        _ => String::new(),
    }
}

/// Whether registration may proceed. `fields` is the submitted form, and
/// `peer` is the address hCaptcha/Turnstile are told solved the challenge -
/// **chosen**, since neither provider requires it and it only sharpens their
/// own fraud scoring.
///
/// `Ok(true)` for `"none"` unconditionally - a deployment that configured no
/// provider asked for no gate, and treating "unconfigured" as "always
/// refused" would just be captcha-by-accident with an unhelpful error message
/// instead of no captcha.
pub fn verify(
    config: &CaptchaConfig,
    secret: &[u8],
    fields: &std::collections::HashMap<String, String>,
    peer: Option<IpAddr>,
) -> bool {
    match config.provider.as_str() {
        "none" => true,
        "hcaptcha" => {
            let Some(token) = fields.get("h-captcha-response") else {
                return false;
            };
            verify_remote(
                "https://hcaptcha.com/siteverify",
                &config.secret_key,
                token,
                peer,
            )
        }
        "turnstile" => {
            let Some(token) = fields.get("cf-turnstile-response") else {
                return false;
            };
            verify_remote(
                "https://challenges.cloudflare.com/turnstile/v0/siteverify",
                &config.secret_key,
                token,
                peer,
            )
        }
        "pow" => {
            let (Some(challenge), Some(nonce)) =
                (fields.get("pow_challenge"), fields.get("pow_nonce"))
            else {
                return false;
            };
            verify_pow(secret, challenge, nonce, config.pow_difficulty)
        }
        // An unrecognised provider name refuses rather than silently
        // behaving like "none" - a typo in the config file should not turn
        // into "no captcha, and nobody notices".
        _ => false,
    }
}

/// POST `token` (and `remote_ip` when known) to `endpoint`, exactly the
/// hCaptcha/Turnstile siteverify contract both providers share. Any failure
/// to reach the provider, parse its reply, or a `success: false` in it is a
/// refusal - there is no "fail open" here, since the entire point of this
/// gate is refusing what it cannot confirm.
fn verify_remote(endpoint: &str, secret: &str, token: &str, remote_ip: Option<IpAddr>) -> bool {
    if secret.is_empty() {
        return false;
    }
    let mut body = format!("secret={}&response={}", urlencode(secret), urlencode(token));
    if let Some(ip) = remote_ip {
        body.push_str(&format!("&remoteip={}", urlencode(&ip.to_string())));
    }
    let reply = ureq::post(endpoint)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .timeout(std::time::Duration::from_secs(10))
        .send_string(&body);
    let Ok(response) = reply else { return false };
    let Ok(json) = response.into_string() else {
        return false;
    };
    // Only the one field this needs, read without a JSON dependency this
    // project does not otherwise carry in this crate - `"success":true` is
    // the fixed, documented shape of both providers' reply, and a stray
    // whitespace variant is not worth a parser for.
    json.contains("\"success\":true") || json.contains("\"success\": true")
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// --- Self-hosted proof of work ------------------------------------------

const POW_TTL_SECS: u64 = 300;

/// A signed, expiring challenge string: `"{expires}.{random}.{sig}"`. Nothing
/// server-side remembers having issued it - [`verify_pow`] recomputes the
/// same signature and only additionally checks the submitted nonce, so this
/// carries no state at all between the two calls beyond what is in the
/// string itself.
fn issue_challenge(secret: &[u8]) -> String {
    let expires = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        + POW_TTL_SECS;
    let random = crate::web::random_hex(8);
    let sig = sign_challenge(secret, expires, &random);
    format!("{expires}.{random}.{sig}")
}

fn sign_challenge(secret: &[u8], expires: u64, random: &str) -> String {
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC accepts a key of any length");
    mac.update(expires.to_be_bytes().as_slice());
    mac.update(random.as_bytes());
    use base64::Engine as _;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

fn verify_pow(secret: &[u8], challenge: &str, nonce: &str, difficulty: u32) -> bool {
    let mut parts = challenge.splitn(3, '.');
    let Some(expires) = parts.next().and_then(|s| s.parse::<u64>().ok()) else {
        return false;
    };
    let Some(random) = parts.next() else {
        return false;
    };
    let Some(sig) = parts.next() else {
        return false;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if now > expires {
        return false;
    }
    let expected = sign_challenge(secret, expires, random);
    if !bool::from(expected.as_bytes().ct_eq(sig.as_bytes())) {
        return false;
    }
    let digest = Sha256::digest(format!("{challenge}:{nonce}").as_bytes());
    leading_zero_bits(&digest) >= difficulty
}

fn leading_zero_bits(bytes: &[u8]) -> u32 {
    let mut bits = 0;
    for byte in bytes {
        if *byte == 0 {
            bits += 8;
            continue;
        }
        bits += byte.leading_zeros();
        break;
    }
    bits
}

/// The form fragment for `"pow"`: a hidden challenge field, a status line,
/// and the inline script that solves it with `crypto.subtle` before the
/// submit button is enabled. No library: `crypto.subtle.digest` is the one
/// piece of SHA-256 this needs and every target browser already has it.
fn pow_widget(challenge: String, difficulty: u32) -> String {
    format!(
        "<input type=\"hidden\" name=\"pow_challenge\" value=\"{challenge}\">\
         <input type=\"hidden\" name=\"pow_nonce\" id=\"pow_nonce\" value=\"\">\
         <p id=\"pow_status\">Proving you are not a script&hellip;</p>\
         <script>\
         (async () => {{\
           const challenge = {challenge:?};\
           const difficulty = {difficulty};\
           const enc = new TextEncoder();\
           const submit = document.querySelector('button[type=submit]');\
           if (submit) submit.disabled = true;\
           let nonce = 0;\
           while (true) {{\
             const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', enc.encode(challenge + ':' + nonce)));\
             let bits = 0;\
             for (const byte of digest) {{\
               if (byte === 0) {{ bits += 8; continue; }}\
               bits += Math.clz32(byte) - 24;\
               break;\
             }}\
             if (bits >= difficulty) break;\
             nonce++;\
           }}\
           document.getElementById('pow_nonce').value = nonce;\
           document.getElementById('pow_status').textContent = 'Verified.';\
           if (submit) submit.disabled = false;\
         }})();\
         </script>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"pow test secret, long enough";

    #[test]
    fn a_freshly_issued_pow_challenge_is_solvable_and_verifies() {
        let challenge = issue_challenge(SECRET);
        // Difficulty low enough for a test to solve in microseconds, not a
        // real deployment's value.
        let difficulty = 4;
        let mut nonce = 0u64;
        loop {
            let digest = Sha256::digest(format!("{challenge}:{nonce}").as_bytes());
            if leading_zero_bits(&digest) >= difficulty {
                break;
            }
            nonce += 1;
        }
        assert!(verify_pow(
            SECRET,
            &challenge,
            &nonce.to_string(),
            difficulty
        ));
    }

    #[test]
    fn a_wrong_nonce_does_not_verify() {
        let challenge = issue_challenge(SECRET);
        assert!(
            !verify_pow(SECRET, &challenge, "0", 32),
            "vanishingly unlikely to solve difficulty 32 by luck"
        );
    }

    #[test]
    fn a_tampered_challenge_does_not_verify() {
        let challenge = issue_challenge(SECRET);
        let forged = challenge.replacen('.', "9999999999.", 1);
        assert!(!verify_pow(SECRET, &forged, "0", 1));
    }

    #[test]
    fn an_expired_challenge_does_not_verify() {
        let expired = format!("1.{}.{}", "aaaa", sign_challenge(SECRET, 1, "aaaa"));
        assert!(!verify_pow(SECRET, &expired, "0", 1));
    }

    #[test]
    fn none_always_passes_and_every_other_named_provider_needs_its_field() {
        let none = CaptchaConfig::default();
        assert!(verify(&none, SECRET, &Default::default(), None));

        let mut hcaptcha = CaptchaConfig {
            provider: "hcaptcha".into(),
            ..CaptchaConfig::default()
        };
        hcaptcha.secret_key = "s".into();
        assert!(
            !verify(&hcaptcha, SECRET, &Default::default(), None),
            "no response token submitted"
        );

        let unknown = CaptchaConfig {
            provider: "made-up".into(),
            ..CaptchaConfig::default()
        };
        assert!(
            !verify(&unknown, SECRET, &Default::default(), None),
            "an unrecognised provider must refuse"
        );
    }
}
