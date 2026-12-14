//! The browser half of device registration, and the account page's key list.
//!
//! A game's hook or launcher starts a registration through the `/launcher/*`
//! endpoints (`crate::web_launcher`) and opens `/account/device?code=` here.
//! The page shows what is being registered and, on confirm, runs the same Steam
//! OpenID sign-in the account page uses to link an id. Only a sign-in that proves
//! the id the game reported binds the key; any other id denies the request. The
//! binding therefore rests on Steam's proof, never on the claim in the request.

use std::collections::HashMap;

use pes_service_gate::http::HttpResponse;
use pes_storage_sqlite::BindOutcome;

use super::ui::{self, Kind, Tone};
use super::{csrf_field, esc, page, unix_now, utc_time, OpenIdPending, Session, WebApp};
use crate::config::SteamVerifyMode;
use crate::web_launcher::{display_user_code, normalize_user_code};

/// The games the signed login is built for. Said on every page of it.
const GAMES: &str = "PES 2017 to PES 2021 and FL27";

/// The game a request names. FL27 is not a title of its own in the registry.
fn game_label(key: &str) -> String {
    if key == "fl27" {
        "FL27".to_string()
    } else {
        ui::game_name(key)
    }
}

impl WebApp {
    /// `GET /account/device?code=`: what is being registered, and the confirm
    /// button. Public, so a person who is not signed in can read the code and
    /// is told to sign in first.
    pub(super) fn device_page(&self, session: &Session, query: &str) -> HttpResponse {
        let fields = super::form_fields(query);
        let typed = fields.get("code").map(String::as_str).unwrap_or("");
        let Some(code) = normalize_user_code(typed) else {
            return self.device_message(
                session,
                "That code is not valid. Open the link the game showed again.",
            );
        };
        let pending = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .pending_by_user_code(&code)
            .ok()
            .flatten();
        let Some(pending) = pending else {
            return self.device_message(
                session,
                "No registration is waiting under that code. Start again from the game.",
            );
        };
        let shown = display_user_code(&code);
        let details = format!(
            "<div class=\"kv\"><label>Code</label><strong><code>{code}</code></strong></div>\
             <div class=\"kv\"><label>Steam ID</label><span>{id}</span></div>\
             <div class=\"kv\"><label>Game</label><span>{title}</span></div>\
             <div class=\"kv\"><label>Device</label><span>{client}</span></div>",
            code = esc(&shown),
            id = esc(&pending.steam_id),
            title = esc(&game_label(&pending.title)),
            client = if pending.client.is_empty() {
                "-".to_string()
            } else {
                esc(&pending.client)
            },
        );
        let action = match pending.status.as_str() {
            "bound" => "<p>This device is registered.</p>".to_string(),
            "denied" => "<p>This request was denied. Start again from the game.</p>".to_string(),
            _ if unix_now() >= pending.expires => {
                "<p>This request has expired. Start again from the game.</p>".to_string()
            }
            _ if session.account.is_none() => "<p>Sign in or register on this site first, then open this page again.</p>\
                 <p><a class=\"btn btn-primary\" href=\"/login\">Log in</a> <a class=\"btn\" href=\"/register\">Register</a></p>"
                .to_string(),
            _ if self.steam_verify != SteamVerifyMode::OpenId => {
                "<p>Steam sign-in is not enabled on this server, so a device cannot be registered here. \
                 Link your Steam account on the account page and log in once from the game instead.</p>"
                    .to_string()
            }
            _ => format!(
                "<p>Check that the code above is the one the game or launcher shows. Then confirm and sign in \
                 with Steam as the account that owns Steam ID {id}. Another Steam account is refused.</p>\
                 <form method=\"post\" action=\"/account/device/confirm\">{csrf}\
                 <input type=\"hidden\" name=\"code\" value=\"{code}\">{button}</form>",
                id = esc(&pending.steam_id),
                csrf = csrf_field(session),
                code = esc(&shown),
                button = ui::button("Confirm and sign in with Steam", Kind::Primary),
            ),
        };
        let body = format!(
            "{}<div class=\"card\">{details}{action}</div>",
            ui::games_line(GAMES)
        );
        HttpResponse::html(200, page("Register this device", session, None, &body))
    }

    fn device_message(&self, session: &Session, text: &str) -> HttpResponse {
        let body = format!(
            "{}<div class=\"card\"><p>{}</p></div>",
            ui::games_line(GAMES),
            esc(text)
        );
        HttpResponse::html(200, page("Register this device", session, None, &body))
    }

    /// `POST /account/device/confirm`: send the browser to Steam to prove the
    /// id. The request's code rides in the session's pending sign-in, so the
    /// callback finishes it in this browser only.
    pub(super) fn device_confirm(
        &self,
        session: &mut Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(account) => account,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        if self.steam_verify != SteamVerifyMode::OpenId {
            return self.device_message(session, "Steam sign-in is not enabled on this server.");
        }
        let Some(code) = fields.get("code").and_then(|c| normalize_user_code(c)) else {
            return self.device_message(session, "That code is not valid.");
        };
        let open = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .pending_by_user_code(&code)
            .ok()
            .flatten()
            .is_some_and(|p| p.status == "pending" && unix_now() < p.expires);
        if !open {
            return self.device_message(
                session,
                "That registration has expired or was already settled. Start again from the game.",
            );
        }
        let state = super::random_hex(16);
        let return_to = self.openid_return_to(&state);
        session.steam_openid = Some(OpenIdPending {
            state,
            issued: std::time::Instant::now(),
            account,
            device: Some(code),
        });
        HttpResponse::redirect(&super::steam_openid::login_url(
            &return_to,
            &self.config.web_public_url(),
        ))
    }

    /// Settle a registration once Steam has proved `steamid` for `account`.
    /// Returns the message for the next page.
    pub(super) fn finish_device(
        &self,
        account: pes_world::ids::UserId,
        code: &str,
        steamid: &str,
    ) -> String {
        let now = unix_now();
        let pending = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .pending_by_user_code(code)
            .ok()
            .flatten();
        let Some(pending) = pending.filter(|p| p.status == "pending" && now < p.expires) else {
            return "That registration has expired; start again from the game".into();
        };
        let settle = |status: &str, who: Option<pes_world::ids::UserId>| {
            let _ = self
                .identity
                .lock()
                .expect("no panic holds this lock")
                .settle_pending_registration(code, status, who);
        };
        if pending.steam_id != steamid {
            settle("denied", None);
            return "Denied: the Steam account you signed in with is not the one the game reported"
                .into();
        }
        let linked = self.link_proven_steamid(account, steamid);
        if linked != "Steam account linked" {
            settle("denied", None);
            return format!("Denied: {linked}");
        }
        let label = if pending.client.is_empty() {
            game_label(&pending.title)
        } else {
            pending.client.clone()
        };
        let outcome = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .bind_launcher_key(account, steamid, &pending.public_key, &label, now);
        match outcome {
            Ok(BindOutcome::Bound | BindOutcome::AlreadyBound) => {
                settle("bound", Some(account));
                "Device registered. You can go back to the game".into()
            }
            Ok(BindOutcome::TooManyKeys) => {
                settle("denied", None);
                format!(
                    "Denied: this account already has {} keys; revoke one below and start again",
                    pes_storage_sqlite::MAX_LAUNCHER_KEYS
                )
            }
            Err(_) => {
                settle("denied", None);
                "Denied: could not store the key".into()
            }
        }
    }

    /// The account page's card of bound keys, or nothing for a deployment
    /// that serves no Steam title when the account holds no key either.
    pub(super) fn launcher_keys_card(
        &self,
        session: &Session,
        account: pes_world::ids::UserId,
    ) -> String {
        let keys = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .launcher_keys(account)
            .unwrap_or_default();
        if keys.is_empty() && !self.serves_steam_title() {
            return String::new();
        }
        let intro = format!(
            "{}<p class=\"muted\">A key lets the game sign your login instead of only naming your Steam ID. \
             While a key is active, a login for its Steam ID without the signature is refused. \
             Revoke the key to log in without the hook again.</p>",
            ui::games_line(GAMES)
        );
        if keys.is_empty() {
            return format!(
                "<h2 id=\"keys\">Signed login keys</h2><div class=\"card\">{intro}\
                 <p>No key is registered. The game or launcher registers one on this site the first time it runs.</p></div>"
            );
        }
        let rows: Vec<Vec<String>> = keys
            .iter()
            .map(|k| {
                let state = if k.revoked {
                    ui::badge("Revoked", Tone::Bad)
                } else {
                    ui::badge("Active", Tone::Good)
                };
                let action = if k.revoked {
                    String::new()
                } else {
                    format!(
                        "<form method=\"post\" action=\"/account/keys/revoke\">{csrf}\
                         <input type=\"hidden\" name=\"key\" value=\"{id}\">{button}</form>",
                        csrf = csrf_field(session),
                        id = k.id,
                        button = ui::button("Revoke", Kind::Danger),
                    )
                };
                vec![
                    if k.client.is_empty() {
                        "-".into()
                    } else {
                        esc(&k.client)
                    },
                    esc(&k.steam_id),
                    esc(&utc_time(k.created)),
                    if k.last_used > 0 {
                        esc(&utc_time(k.last_used))
                    } else {
                        "Never".into()
                    },
                    state,
                    action,
                ]
            })
            .collect();
        let table = ui::table(
            &["Device", "Steam ID", "Added", "Last used", "State", ""],
            rows,
        );
        let reset = format!(
            "<form method=\"post\" action=\"/account/keys/reset\" \
             onsubmit=\"return confirm('Revoke every key? Each device must register again.')\">{csrf}{button}</form>",
            csrf = csrf_field(session),
            button = ui::button("Reset all", Kind::Danger),
        );
        format!(
            "<h2 id=\"keys\">Signed login keys</h2><div class=\"card\">{intro}{table}{reset}</div>"
        )
    }

    pub(super) fn revoke_launcher_key(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let revoked = fields
            .get("key")
            .and_then(|k| k.parse::<i64>().ok())
            .map(|id| {
                self.identity
                    .lock()
                    .expect("no panic holds this lock")
                    .revoke_launcher_key(account, id)
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        let flash = if revoked {
            "Key revoked. It no longer verifies logins"
        } else {
            "No such key"
        };
        self.account_page(session, Some(flash), "")
    }

    pub(super) fn reset_launcher_keys(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let n = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .revoke_all_launcher_keys(account)
            .unwrap_or(0);
        self.account_page(
            session,
            Some(&format!("{n} key(s) revoked. Each device registers again")),
            "",
        )
    }
}
