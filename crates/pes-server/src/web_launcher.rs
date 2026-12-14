//! The device registration endpoints on the panel host: a client's hook or
//! launcher starts a registration, the person finishes it in a browser, and the
//! client polls until the key is bound. The wire contract is the registration
//! spec shipped with the client tools (CHOSEN there; this file follows it
//! field for field). The browser half is `/account/device`, in the panel.
//!
//! No endpoint here has a session: a request carries a public key or a device
//! code, never a secret worth a cookie. Binding happens only in the browser
//! step, after Steam has proved the id.

use std::net::IpAddr;

use pes_service_gate::http::{HttpRequest, HttpResponse};
use pes_service_gate::limit::RateLimiter;

use crate::web::{form_fields, WebApp};

/// What a `user_code` is drawn from: no 0, 1, I or O.
const USER_CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// How long a started registration stays open, in seconds.
pub(crate) const EXPIRES_IN: i64 = 600;

/// How often the client should poll, in seconds.
const INTERVAL: u32 = 3;

/// Limits from the spec (CHOSEN there): start 10 per address per hour, poll one
/// per 2 seconds per device code, status 60 per address per hour.
#[derive(Clone)]
pub(crate) struct LauncherLimits {
    start: RateLimiter<IpAddr>,
    poll: RateLimiter<String>,
    status: RateLimiter<IpAddr>,
}

impl Default for LauncherLimits {
    fn default() -> Self {
        Self {
            start: RateLimiter::per_hour(10),
            poll: RateLimiter::new(1, 0.5),
            status: RateLimiter::per_hour(60),
        }
    }
}

fn json(status: u16, body: serde_json::Value) -> HttpResponse {
    HttpResponse::json(status, body.to_string())
}

fn error(status: u16, name: &str) -> HttpResponse {
    json(status, serde_json::json!({ "error": name }))
}

fn rate_limited(retry_after: u32) -> HttpResponse {
    json(
        429,
        serde_json::json!({ "error": "rate_limited", "retry_after": retry_after }),
    )
}

/// `ABCD-EFGH` for a code of eight characters.
pub(crate) fn display_user_code(code: &str) -> String {
    if code.len() == 8 && code.is_ascii() {
        format!("{}-{}", &code[..4], &code[4..])
    } else {
        code.to_string()
    }
}

/// The eight characters of a user code as typed or linked: hyphen, spaces and
/// case ignored. `None` unless all eight are in the alphabet.
pub(crate) fn normalize_user_code(text: &str) -> Option<String> {
    let code: String = text
        .chars()
        .filter(|c| *c != '-' && !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (code.len() == 8 && code.bytes().all(|b| USER_CODE_ALPHABET.contains(&b))).then_some(code)
}

fn new_user_code() -> String {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).expect("the operating system has a random source");
    raw.iter()
        .map(|b| USER_CODE_ALPHABET[*b as usize % USER_CODE_ALPHABET.len()] as char)
        .collect()
}

fn new_device_code() -> String {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).expect("the operating system has a random source");
    pes_identity::signed::b64url_encode(&raw)
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl WebApp {
    /// Answer a `/launcher/*` request, or `None` for any other path.
    pub(crate) fn launcher_route(
        &self,
        request: &HttpRequest,
        path: &str,
        peer: Option<IpAddr>,
    ) -> Option<HttpResponse> {
        let method = request.method.as_str();
        let reply = match path {
            "/launcher/register/start" => {
                if method != "POST" {
                    return Some(error(405, "method_not_allowed"));
                }
                self.launcher_start(request, peer)
            }
            "/launcher/register/poll" => {
                if method != "POST" {
                    return Some(error(405, "method_not_allowed"));
                }
                self.launcher_poll(request)
            }
            "/launcher/status" => {
                if method != "GET" {
                    return Some(error(405, "method_not_allowed"));
                }
                self.launcher_status(request, peer)
            }
            _ => return None,
        };
        Some(reply)
    }

    fn launcher_start(&self, request: &HttpRequest, peer: Option<IpAddr>) -> HttpResponse {
        if let Some(ip) = peer {
            if !self.launcher_limits.start.check(&ip) {
                return rate_limited(30);
            }
        }
        let Ok(body) = serde_json::from_str::<serde_json::Value>(&request.body) else {
            return error(400, "bad_request");
        };
        let text = |name: &str| body.get(name).and_then(|v| v.as_str());
        let (Some(steam_id), Some(public_key)) = (text("steam_id"), text("public_key")) else {
            return error(400, "bad_request");
        };
        let valid_id = !steam_id.is_empty()
            && steam_id.len() <= 20
            && steam_id.bytes().all(|b| b.is_ascii_digit())
            && steam_id.parse::<u64>().is_ok_and(|n| n != 0);
        let title = text("title").unwrap_or("");
        // CHOSEN: informational, so any short lowercase word is kept as given.
        let valid_title = title.len() <= 16
            && title
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        let client = text("client").unwrap_or("");
        if !valid_id
            || pes_identity::signed::parse_public_key(public_key).is_none()
            || !valid_title
            || client.chars().count() > 32
            || client.chars().any(char::is_control)
        {
            return error(400, "bad_request");
        }
        let now = unix_now();
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        match identity.launcher_key_active(steam_id, public_key) {
            Ok(true) => return error(409, "already_bound"),
            Ok(false) => {}
            Err(e) => {
                tracing::error!(error = %e, "launcher registration: the account table did not answer");
                return error(500, "server_error");
            }
        }
        let pending = pes_storage_sqlite::PendingRegistration {
            device_code: new_device_code(),
            user_code: new_user_code(),
            steam_id: steam_id.to_string(),
            public_key: public_key.to_string(),
            title: title.to_string(),
            client: client.to_string(),
            created: now,
            expires: now + EXPIRES_IN,
            status: "pending".into(),
            account: None,
        };
        if let Err(e) = identity.create_pending_registration(&pending) {
            tracing::error!(error = %e, "launcher registration: could not record the request");
            return error(500, "server_error");
        }
        let verify_url = format!(
            "{}/account/device?code={}",
            self.config.web_public_url(),
            display_user_code(&pending.user_code)
        );
        json(
            200,
            serde_json::json!({
                "device_code": pending.device_code,
                "user_code": display_user_code(&pending.user_code),
                "verify_url": verify_url,
                "expires_in": EXPIRES_IN,
                "interval": INTERVAL,
            }),
        )
    }

    fn launcher_poll(&self, request: &HttpRequest) -> HttpResponse {
        let Ok(body) = serde_json::from_str::<serde_json::Value>(&request.body) else {
            return error(400, "bad_request");
        };
        let Some(device_code) = body.get("device_code").and_then(|v| v.as_str()) else {
            return error(400, "bad_request");
        };
        if device_code.len() != 43 || pes_identity::signed::b64url_decode(device_code).is_none() {
            return error(400, "bad_request");
        }
        if !self.launcher_limits.poll.check(&device_code.to_string()) {
            return rate_limited(2);
        }
        let identity = self.identity.lock().expect("no panic holds this lock");
        let found = match identity.pending_by_device_code(device_code) {
            Ok(found) => found,
            Err(e) => {
                tracing::error!(error = %e, "launcher registration: the account table did not answer");
                return error(500, "server_error");
            }
        };
        // CHOSEN: a code the server does not hold, such as one dropped after
        // expiry, is answered as expired; the spec has no other word for it.
        let Some(pending) = found else {
            return json(200, serde_json::json!({ "status": "expired" }));
        };
        match pending.status.as_str() {
            "bound" => {
                let name = pending
                    .account
                    .and_then(|a| identity.account_row(a).ok().flatten())
                    .map(|row| row.username.unwrap_or(row.display_name))
                    .unwrap_or_default();
                json(
                    200,
                    serde_json::json!({ "status": "bound", "account": name }),
                )
            }
            "denied" => json(200, serde_json::json!({ "status": "denied" })),
            _ if unix_now() >= pending.expires => {
                json(200, serde_json::json!({ "status": "expired" }))
            }
            _ => json(200, serde_json::json!({ "status": "pending" })),
        }
    }

    fn launcher_status(&self, request: &HttpRequest, peer: Option<IpAddr>) -> HttpResponse {
        if !self.config.launcher.status_endpoint {
            return HttpResponse::text(404, "Not found\n");
        }
        if let Some(ip) = peer {
            if !self.launcher_limits.status.check(&ip) {
                return rate_limited(30);
            }
        }
        let fields = form_fields(&request.query);
        let Some(steam_id) = fields.get("steam_id").map(String::as_str) else {
            return error(400, "bad_request");
        };
        if steam_id.is_empty()
            || steam_id.len() > 20
            || !steam_id.bytes().all(|b| b.is_ascii_digit())
        {
            return error(400, "bad_request");
        }
        let identity = self.identity.lock().expect("no panic holds this lock");
        match identity.steam_id_linked(steam_id) {
            Ok(registered) => json(200, serde_json::json!({ "registered": registered })),
            Err(e) => {
                tracing::error!(error = %e, "launcher status: the account table did not answer");
                error(500, "server_error")
            }
        }
    }
}
