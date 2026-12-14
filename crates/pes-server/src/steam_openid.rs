//! "Sign in through Steam": Steam's OpenID 2.0 provider, which proves to this
//! server that a browser's user owns a SteamID64 without an API key.
//!
//! The protocol facts here (endpoint, parameter names, the claimed-id URL
//! shape, the `is_valid:true` answer) are from the OpenID 2.0 specification
//! and Steam's own published provider documentation. **Inferred**: nothing in
//! this repository has captured a live exchange with Steam.
//!
//! The one outbound request, `check_authentication`, sits behind
//! [`SteamOpenIdVerifier`] for the same reason profile fetches sit behind
//! `steam_verify::SteamProfileFetcher`: every panel test runs against
//! [`FakeSteamOpenIdVerifier`] and never touches the network.

use std::time::Duration;

use crate::steam_verify::FetchError;

#[cfg(test)]
type RecordedRequest = Vec<(String, String)>;

/// Steam's OpenID provider endpoint. The browser is sent here to sign in,
/// the assertion must name it as `openid.op_endpoint`, and it is where the
/// assertion is posted back for verification.
pub const STEAM_OPENID_ENDPOINT: &str = "https://steamcommunity.com/openid/login";

const OPENID_NS: &str = "http://specs.openid.net/auth/2.0";
const IDENTIFIER_SELECT: &str = "http://specs.openid.net/auth/2.0/identifier_select";
const CLAIMED_ID_PREFIX: &str = "https://steamcommunity.com/openid/id/";

/// Where to send the browser to sign in. `return_to` is where Steam sends it
/// back with the assertion; `realm` is what Steam shows the player as the
/// site asking.
pub fn login_url(return_to: &str, realm: &str) -> String {
    let params = [
        ("openid.ns", OPENID_NS),
        ("openid.mode", "checkid_setup"),
        ("openid.return_to", return_to),
        ("openid.realm", realm),
        ("openid.identity", IDENTIFIER_SELECT),
        ("openid.claimed_id", IDENTIFIER_SELECT),
    ];
    let query: Vec<String> = params
        .iter()
        .map(|(k, v)| format!("{k}={}", percent_encode(v)))
        .collect();
    format!("{STEAM_OPENID_ENDPOINT}?{}", query.join("&"))
}

/// Percent-encode everything outside RFC 3986's unreserved set, which is
/// always safe inside a query value whatever the receiving parser.
pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The SteamID64 an `openid.claimed_id` names, if it is exactly
/// `https://steamcommunity.com/openid/id/7656119` followed by ten digits.
pub fn claimed_steamid(claimed_id: &str) -> Option<&str> {
    let id = claimed_id.strip_prefix(CLAIMED_ID_PREFIX)?;
    (id.len() == 17 && id.starts_with("7656119") && id.bytes().all(|b| b.is_ascii_digit()))
        .then_some(id)
}

/// Whether a `check_authentication` answer, OpenID's key-value form (one
/// `key:value` per line), says the assertion is valid.
pub fn is_valid_response(body: &str) -> bool {
    body.lines()
        .any(|line| line.trim_end_matches('\r') == "is_valid:true")
}

/// Asks Steam whether an assertion it supposedly issued is genuine.
pub trait SteamOpenIdVerifier: Send + Sync {
    /// `params` is every `openid.*` field from the callback, with
    /// `openid.mode` already set to `check_authentication`. `Ok(true)` only
    /// when Steam answered `is_valid:true`.
    fn check_authentication(&self, params: &[(String, String)]) -> Result<bool, FetchError>;
}

/// The real verifier: one form-encoded `POST` to Steam through `ureq`, run
/// on the web panel's blocking thread like the profile fetcher.
pub struct HttpSteamOpenIdVerifier {
    timeout: Duration,
}

impl Default for HttpSteamOpenIdVerifier {
    fn default() -> Self {
        Self {
            timeout: crate::steam_verify::FETCH_TIMEOUT,
        }
    }
}

impl SteamOpenIdVerifier for HttpSteamOpenIdVerifier {
    fn check_authentication(&self, params: &[(String, String)]) -> Result<bool, FetchError> {
        let agent = ureq::AgentBuilder::new().timeout(self.timeout).build();
        let form: Vec<(&str, &str)> = params
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let response = agent
            .post(STEAM_OPENID_ENDPOINT)
            .send_form(&form)
            .map_err(|e| FetchError::Network(e.to_string()))?;
        let body = response
            .into_string()
            .map_err(|e| FetchError::Network(e.to_string()))?;
        Ok(is_valid_response(&body))
    }
}

/// A verifier with a fixed answer, for tests. Records what it was asked.
#[cfg(test)]
#[derive(Clone)]
pub struct FakeSteamOpenIdVerifier {
    answer: Result<bool, ()>,
    pub requests: std::sync::Arc<std::sync::Mutex<Vec<RecordedRequest>>>,
}

#[cfg(test)]
impl FakeSteamOpenIdVerifier {
    pub fn answering(valid: bool) -> Self {
        Self {
            answer: Ok(valid),
            requests: Default::default(),
        }
    }

    pub fn failing() -> Self {
        Self {
            answer: Err(()),
            requests: Default::default(),
        }
    }

    pub fn request_count(&self) -> usize {
        self.requests
            .lock()
            .expect("no panic holds this lock")
            .len()
    }
}

#[cfg(test)]
impl Default for FakeSteamOpenIdVerifier {
    fn default() -> Self {
        Self::answering(true)
    }
}

#[cfg(test)]
impl SteamOpenIdVerifier for FakeSteamOpenIdVerifier {
    fn check_authentication(&self, params: &[(String, String)]) -> Result<bool, FetchError> {
        self.requests
            .lock()
            .expect("no panic holds this lock")
            .push(params.to_vec());
        self.answer
            .map_err(|()| FetchError::Network("fake network failure".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_url_carries_every_openid_parameter_encoded() {
        let url = login_url(
            "https://pes.example.com/cb?state=ab12",
            "https://pes.example.com",
        );
        let (endpoint, query) = url.split_once('?').unwrap();
        assert_eq!(endpoint, STEAM_OPENID_ENDPOINT);
        let pairs: Vec<&str> = query.split('&').collect();
        assert_eq!(
            pairs,
            [
                "openid.ns=http%3A%2F%2Fspecs.openid.net%2Fauth%2F2.0",
                "openid.mode=checkid_setup",
                "openid.return_to=https%3A%2F%2Fpes.example.com%2Fcb%3Fstate%3Dab12",
                "openid.realm=https%3A%2F%2Fpes.example.com",
                "openid.identity=http%3A%2F%2Fspecs.openid.net%2Fauth%2F2.0%2Fidentifier_select",
                "openid.claimed_id=http%3A%2F%2Fspecs.openid.net%2Fauth%2F2.0%2Fidentifier_select",
            ]
        );
    }

    #[test]
    fn only_a_steam_claimed_id_with_a_steamid64_is_accepted() {
        assert_eq!(
            claimed_steamid("https://steamcommunity.com/openid/id/76561198000000042"),
            Some("76561198000000042")
        );
        for bad in [
            "http://steamcommunity.com/openid/id/76561198000000042",
            "https://steamcommunity.com/openid/id/7656119800000004",
            "https://steamcommunity.com/openid/id/765611980000000421",
            "https://steamcommunity.com/openid/id/12345678901234567",
            "https://steamcommunity.com/openid/id/76561198000000042/",
            "https://steamcommunity.com.evil.example/openid/id/76561198000000042",
            "https://steamcommunity.com/openid/id/7656119800000004x",
        ] {
            assert_eq!(claimed_steamid(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_an_is_valid_true_line_is_valid() {
        assert!(is_valid_response(
            "ns:http://specs.openid.net/auth/2.0\nis_valid:true\n"
        ));
        assert!(is_valid_response(
            "ns:http://specs.openid.net/auth/2.0\r\nis_valid:true\r\n"
        ));
        assert!(!is_valid_response(
            "ns:http://specs.openid.net/auth/2.0\nis_valid:false\n"
        ));
        assert!(!is_valid_response("is_valid:truex\n"));
        assert!(!is_valid_response(""));
    }

    #[test]
    fn the_real_verifier_gives_steam_five_seconds() {
        assert_eq!(
            HttpSteamOpenIdVerifier::default().timeout,
            Duration::from_secs(5)
        );
    }
}
