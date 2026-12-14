//! The account side of the panel that grows past `web.rs`: registration
//! invites for a closed test. Child module of `web`, so it reaches the
//! panel's private state the way the rest of `WebApp` does.

use std::collections::HashMap;

use pes_service_gate::http::HttpResponse;

use super::{csrf_field, esc, looks_like_an_email, page, sentence, weak_password, Session, WebApp};

/// Letters and digits with no `0/O` or `1/I/L`, so a code read aloud or
/// copied by hand survives. **Chosen.**
const INVITE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const INVITE_LEN: usize = 12;

/// An invite code as stored: upper case, without the dashes and spaces a
/// player may type or paste.
pub(super) fn normalise_invite(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn new_invite_code() -> String {
    let mut bytes = [0u8; INVITE_LEN];
    getrandom::fill(&mut bytes).expect("the operating system has a random source");
    bytes
        .iter()
        .map(|b| INVITE_ALPHABET[usize::from(*b) % INVITE_ALPHABET.len()] as char)
        .collect()
}

/// `ABCD-EFGH-JKMN`, for reading.
fn show_invite(code: &str) -> String {
    code.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join("-")
}

/// Longest an invite may live and most that one form makes. **Chosen.**
const MAX_INVITE_DAYS: i64 = 90;
const MAX_INVITES_AT_ONCE: usize = 50;

/// Length of a password the panel generates for an administrator-created
/// account. **Chosen.** Drawn from [`INVITE_ALPHABET`], so it survives being
/// read aloud, and cannot contain "1234".
const GENERATED_PASSWORD_LEN: usize = 14;

fn generated_password() -> String {
    let mut bytes = [0u8; GENERATED_PASSWORD_LEN];
    getrandom::fill(&mut bytes).expect("the operating system has a random source");
    bytes
        .iter()
        .map(|b| INVITE_ALPHABET[usize::from(*b) % INVITE_ALPHABET.len()] as char)
        .collect()
}

impl WebApp {
    fn admin_account_new_form(
        &self,
        session: &Session,
        error: Option<&str>,
        username: &str,
        email: &str,
    ) -> HttpResponse {
        let err = error
            .map(|e| format!("<p class=\"error\">{}</p>", esc(&sentence(e))))
            .unwrap_or_default();
        let body = format!(
            "<div class=\"card\"><h2>Create account</h2>\
             <p>Leave the password empty to generate one. It is shown once.</p>\
             <form method=\"post\" action=\"/admin/accounts/create\">{csrf}\
             <label>Username <input type=\"text\" name=\"username\" minlength=\"3\" maxlength=\"32\" value=\"{username}\" required></label>\
             <label>Password <input type=\"password\" name=\"password\" autocomplete=\"new-password\"></label>\
             <label>Email (optional) <input type=\"email\" name=\"email\" maxlength=\"254\" value=\"{email}\"></label>\
             <label><input type=\"checkbox\" name=\"admin\" value=\"1\"> Administrator</label>\
             <button type=\"submit\">Create</button></form>{err}</div>",
            csrf = csrf_field(session),
            username = esc(username),
            email = esc(email),
        );
        HttpResponse::html(200, page("Create account", session, None, &body))
    }

    pub(super) fn admin_account_new(&self, session: &Session) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        self.admin_account_new_form(session, None, "", "")
    }

    /// Same rules and storage as `do_register`, minus the invite, captcha and
    /// address allowance, which guard self-service. The account is active even
    /// with `signup_approval` on: the administrator is the approval.
    pub(super) fn admin_account_create(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let username = fields.get("username").map(|s| s.trim()).unwrap_or("");
        let typed = fields.get("password").map(String::as_str).unwrap_or("");
        let email = fields
            .get("email")
            .map(|e| e.trim())
            .filter(|e| !e.is_empty());
        let make_admin = fields.get("admin").is_some_and(|v| v == "1");
        let shown_email = email.unwrap_or("");
        let refuse =
            |why: &str| self.admin_account_new_form(session, Some(why), username, shown_email);
        if let Err(why) = pes_identity::username::validate(username) {
            return refuse(why);
        }
        let generated = typed.is_empty();
        let password = if generated {
            generated_password()
        } else {
            typed.to_string()
        };
        if password.len() < 8 {
            return refuse("a password is at least 8 characters");
        }
        if let Some(why) = weak_password(&password, username) {
            return refuse(why);
        }
        if let Some(email) = email {
            if !looks_like_an_email(email) {
                return refuse("that does not look like an email address");
            }
        }
        let hash = pes_identity::password::hash(&password);
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        let id = match identity.register_hashed(username, &hash) {
            Ok(id) => id,
            Err(e) => {
                drop(identity);
                return refuse(&e.to_string());
            }
        };
        let _ = identity.ensure_game_password(id);
        if let Some(email) = email {
            // The administrator vouches for the address, so the panel login is
            // not held behind a verification mail.
            if identity.set_email(id, email).is_ok() {
                let _ = identity.mark_email_verified(id);
            }
        }
        if make_admin {
            let _ = identity.set_admin(id, true);
        }
        drop(identity);
        self.audit(
            session,
            "account-create",
            &format!("account {}", id.get()),
            &format!("{username}{}", if make_admin { ", admin" } else { "" }),
        );
        let shown = if generated {
            format!(
                "<p>Password (shown once): <code>{}</code></p>",
                esc(&password)
            )
        } else {
            String::new()
        };
        let body = format!(
            "<div class=\"card\"><h2>Account created</h2>\
             <p><a href=\"/admin/accounts/{id}\">{name}</a></p>{shown}\
             <p><a href=\"/admin/accounts/new\">Create another</a></p></div>",
            id = id.get(),
            name = esc(username),
        );
        HttpResponse::html(200, page("Account created", session, None, &body))
    }
}

impl WebApp {
    pub(super) fn admin_invites_page(&self, session: &Session) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let now = self.now();
        let invites = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .invites()
            .unwrap_or_default();
        let rows: String = invites
            .iter()
            .map(|i| {
                let state = if i.used_at != 0 {
                    match i.used_by {
                        Some(a) => format!("used by account {}", a.get()),
                        None => "used".to_string(),
                    }
                } else if i.expires <= now {
                    "expired".to_string()
                } else {
                    "unused".to_string()
                };
                format!(
                    "<tr><td><code>{code}</code></td><td>{state}</td><td>{expires}</td><td>\
                     <form method=\"post\" action=\"/admin/invites/delete\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"code\" value=\"{raw}\">\
                     <button type=\"submit\" class=\"small btn-danger\">Delete</button></form></td></tr>",
                    code = esc(&show_invite(&i.code)),
                    expires = super::utc_time(i.expires),
                    raw = esc(&i.code),
                    csrf = csrf_field(session),
                )
            })
            .collect();
        let mode = &self.config.web.registration;
        let body = format!(
            "<div class=\"card\"><h2>Invites</h2>\
             <p>Registration is <strong>{mode}</strong> (<code>[web] registration</code>). \
             An invite works once and stops working when it expires.</p>\
             <form method=\"post\" action=\"/admin/invites/create\">{csrf}\
             <label>Days valid <input type=\"number\" name=\"days\" min=\"1\" max=\"{MAX_INVITE_DAYS}\" value=\"7\"></label>\
             <label>How many <input type=\"number\" name=\"count\" min=\"1\" max=\"{MAX_INVITES_AT_ONCE}\" value=\"1\"></label>\
             <button type=\"submit\">Create</button></form>\
             <table><tr><th>Code</th><th>State</th><th>Expires</th><th></th></tr>{rows}</table></div>",
            mode = esc(mode),
            csrf = csrf_field(session),
        );
        HttpResponse::html(200, page("Invites", session, None, &body))
    }

    pub(super) fn admin_invites_create(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let number = |name: &str, default: i64| {
            fields
                .get(name)
                .and_then(|v| v.trim().parse::<i64>().ok())
                .unwrap_or(default)
        };
        let days = number("days", 7);
        let count = number("count", 1);
        if !(1..=MAX_INVITE_DAYS).contains(&days)
            || !(1..=MAX_INVITES_AT_ONCE as i64).contains(&count)
        {
            return HttpResponse::text(400, "Days or count out of range\n");
        }
        let (Some(admin), now) = (session.account, self.now()) else {
            return HttpResponse::redirect("/login");
        };
        let mut identity = self.identity.lock().expect("no panic holds this lock");
        for _ in 0..count {
            let _ = identity.create_invite(&new_invite_code(), now, now + days * 86_400, admin);
        }
        drop(identity);
        self.audit(
            session,
            "invite-create",
            &count.to_string(),
            &format!("{days} days"),
        );
        HttpResponse::redirect("/admin/invites")
    }

    pub(super) fn admin_invites_delete(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let code = normalise_invite(fields.get("code").map(String::as_str).unwrap_or(""));
        let _ = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .delete_invite(&code);
        self.audit(session, "invite-delete", &code, "");
        HttpResponse::redirect("/admin/invites")
    }
}

impl WebApp {
    /// `POST /account/email/code`: the six digits from the verification mail.
    pub(super) fn confirm_email_code(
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
        if self.config.email.token_secret.is_empty() {
            return self.account_page(session, Some("this server cannot check email codes"), "");
        }
        let on_file = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .email_of(account)
            .unwrap_or(None);
        let Some((email, verified)) = on_file else {
            return self.account_page(session, Some("no email address on file"), "");
        };
        if verified {
            return self.account_page(session, Some("already verified"), "");
        }
        // Every attempt spends one, so a script cannot walk the codes.
        if !self.limits.email_code.check(&account) {
            return self.account_page(
                session,
                Some("too many attempts; wait a while or use the link in the email"),
                "",
            );
        }
        let typed = fields.get("code").map(String::as_str).unwrap_or("");
        if !crate::tokens::check_code(
            self.config.email.token_secret.as_bytes(),
            "verify-email",
            account,
            &email,
            typed,
        ) {
            return self.account_page(session, Some("that code is wrong or has expired"), "");
        }
        let _ = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .mark_email_verified(account);
        self.account_page(session, Some("email confirmed"), "")
    }
}
