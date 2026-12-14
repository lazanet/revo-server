//! Problem reports from testers: a form on the account side,
//! a list with mark-resolved for admins. Child module of `web`.

use std::collections::HashMap;

use pes_proto::Title;
use pes_service_gate::http::HttpResponse;
use pes_storage_sqlite::NewProblemReport;

use super::{csrf_field, esc, form_fields, page, utc_time, Session, WebApp};

/// Longest each field may be, in characters. **Chosen.**
const MAX_SHORT: usize = 80;
const MAX_MENU_PATH: usize = 300;
const MAX_DESCRIPTION: usize = 4000;

fn clip(fields: &HashMap<String, String>, name: &str, max: usize) -> String {
    fields
        .get(name)
        .map(|v| v.trim().chars().take(max).collect())
        .unwrap_or_default()
}

impl WebApp {
    /// The titles this server serves, or all of them when none is configured.
    fn report_titles(&self) -> Vec<Title> {
        let served: Vec<Title> = Title::ALL
            .iter()
            .copied()
            .filter(|t| crate::client_config::serves_title(&self.config, *t))
            .collect();
        if served.is_empty() {
            Title::ALL.to_vec()
        } else {
            served
        }
    }

    fn report_form(
        &self,
        session: &Session,
        flash: Option<&str>,
        values: &NewProblemReport,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let player = if values.player.is_empty() {
            self.identity
                .lock()
                .expect("no panic holds this lock")
                .account_row(account)
                .ok()
                .flatten()
                .map(|r| r.username.unwrap_or(r.display_name))
                .unwrap_or_default()
        } else {
            values.player.clone()
        };
        let happened = if values.happened.is_empty() {
            format!("{} UTC", &utc_time(self.now())[..16])
        } else {
            values.happened.clone()
        };
        let options: String = self
            .report_titles()
            .iter()
            .map(|t| {
                let selected = if t.as_str() == values.title {
                    " selected"
                } else {
                    ""
                };
                format!(
                    "<option value=\"{}\"{selected}>{}</option>",
                    esc(t.as_str()),
                    esc(crate::web::ui::short_title(*t))
                )
            })
            .collect();
        let body = format!(
            "<div class=\"card\"><h2>Report a problem</h2>\
             <form method=\"post\" action=\"/account/report\">{csrf}\
             <label>Game <select name=\"title\">{options}</select></label>\
             <label>Error code <input type=\"text\" name=\"error_code\" maxlength=\"{MAX_SHORT}\" \
              placeholder=\"CODE:VNBP750\" value=\"{code}\"></label>\
             <label>Your player name <input type=\"text\" name=\"player\" maxlength=\"{MAX_SHORT}\" value=\"{player}\"></label>\
             <label>Other player name <input type=\"text\" name=\"other_player\" maxlength=\"{MAX_SHORT}\" value=\"{other}\"></label>\
             <label>When it happened <input type=\"text\" name=\"happened\" maxlength=\"{MAX_SHORT}\" value=\"{happened}\"></label>\
             <label>Menu path <input type=\"text\" name=\"menu_path\" maxlength=\"{MAX_MENU_PATH}\" value=\"{menu}\"></label>\
             <label>Description <textarea name=\"description\" rows=\"6\" maxlength=\"{MAX_DESCRIPTION}\" required>{description}</textarea></label>\
             <button type=\"submit\">Send</button></form></div>",
            csrf = csrf_field(session),
            code = esc(&values.error_code),
            player = esc(&player),
            other = esc(&values.other_player),
            happened = esc(&happened),
            menu = esc(&values.menu_path),
            description = esc(&values.description),
        );
        HttpResponse::html(200, page("Report a problem", session, flash, &body))
    }

    pub(super) fn report_page(&self, session: &Session) -> HttpResponse {
        let empty = NewProblemReport {
            title: String::new(),
            error_code: String::new(),
            player: String::new(),
            other_player: String::new(),
            happened: String::new(),
            menu_path: String::new(),
            description: String::new(),
        };
        self.report_form(session, None, &empty)
    }

    pub(super) fn report_submit(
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
        let report = NewProblemReport {
            title: clip(fields, "title", MAX_SHORT),
            error_code: clip(fields, "error_code", MAX_SHORT),
            player: clip(fields, "player", MAX_SHORT),
            other_player: clip(fields, "other_player", MAX_SHORT),
            happened: clip(fields, "happened", MAX_SHORT),
            menu_path: clip(fields, "menu_path", MAX_MENU_PATH),
            description: clip(fields, "description", MAX_DESCRIPTION),
        };
        if Title::from_str(&report.title).is_none() {
            return self.report_form(session, Some("choose a game"), &report);
        }
        if report.description.is_empty() {
            return self.report_form(session, Some("describe the problem"), &report);
        }
        if !self.limits.reports.check(&account) {
            return self.report_form(
                session,
                Some("too many reports; wait a while before sending another"),
                &report,
            );
        }
        let stored = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .add_problem_report(account, self.now(), &report);
        match stored {
            Ok(_) => self.account_page(session, Some("report sent, thank you"), ""),
            Err(_) => self.report_form(session, Some("the report could not be saved"), &report),
        }
    }

    pub(super) fn admin_reports_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let reports = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .problem_reports()
            .unwrap_or_default();
        let wanted = super::ui::game_wanted(&form_fields(query));
        let present = super::ui::games_present(reports.iter().map(|r| r.report.title.as_str()));
        let rows: String = reports
            .iter()
            .filter(|r| wanted.is_none_or(|w| w.as_str() == r.report.title))
            .map(|r| {
                let state = if r.resolved_at != 0 {
                    format!("Resolved {}", utc_time(r.resolved_at))
                } else {
                    format!(
                        "Open <form method=\"post\" action=\"/admin/reports/resolve\" style=\"display:inline\">{csrf}\
                         <input type=\"hidden\" name=\"id\" value=\"{id}\">\
                         <button type=\"submit\" class=\"small\">Mark resolved</button></form>",
                        csrf = csrf_field(session),
                        id = r.id,
                    )
                };
                format!(
                    "<tr><td>{id}</td><td>{created}</td><td>{account}</td><td>{title}</td>\
                     <td><code>{code}</code></td><td>{player}</td><td>{other}</td><td>{happened}</td>\
                     <td>{menu}</td><td>{description}</td><td>{state}</td></tr>",
                    id = r.id,
                    created = utc_time(r.created),
                    account = r.account.get(),
                    title = esc(&super::ui::game_name(&r.report.title)),
                    code = esc(&r.report.error_code),
                    player = esc(&r.report.player),
                    other = esc(&r.report.other_player),
                    happened = esc(&r.report.happened),
                    menu = esc(&r.report.menu_path),
                    description = esc(&r.report.description),
                )
            })
            .collect();
        let body = format!(
            "<div class=\"card\"><h2>Problem reports</h2>{filter}\
             <table><tr><th>#</th><th>Sent</th><th>Account</th><th>Game</th><th>Code</th>\
             <th>Player</th><th>Other player</th><th>Happened</th><th>Menu path</th>\
             <th>Description</th><th>State</th></tr>{rows}</table></div>",
            filter = super::ui::game_filter("/admin/reports", &present, wanted, &[]),
        );
        HttpResponse::html(200, page("Problem reports", session, None, &body))
    }

    pub(super) fn admin_reports_resolve(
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
        let (Some(admin), Some(id)) = (
            session.account,
            fields.get("id").and_then(|v| v.trim().parse::<i64>().ok()),
        ) else {
            return HttpResponse::text(400, "Bad request\n");
        };
        let _ = self
            .identity
            .lock()
            .expect("no panic holds this lock")
            .resolve_problem_report(id, self.now(), admin);
        self.audit(session, "report-resolve", &id.to_string(), "");
        HttpResponse::redirect("/admin/reports")
    }
}
