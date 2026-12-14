//! Groups, communities and clans in the panel.
//!
//! A PES 6 client lets a player join and leave a group and nothing more, so
//! the rest of a group's management lives here: a leader hands over, kicks,
//! answers applicants and disbands from `/groups`, anyone applies or leaves,
//! and an operator lists, renames, disbands and removes members from
//! `/admin/groups`. Every action is a `Command::PanelGroup` to the live World,
//! which applies the same group rules and pushes the same member lists and
//! events a client's own action would. The page reads the World's last
//! published [`GroupBoard`]; permission is checked here against that
//! snapshot for a plain refusal, and again by the World's rules.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_runtime::RuntimeMsg;
use pes_service_gate::http::HttpResponse;
use pes_world::command::Command;
use pes_world::groups::{GroupRole, MAX_GROUP_NAME_LEN};
use pes_world::ids::{GroupId, UserId};
use pes_world::world::{GroupBoard, GroupBoardMember, GroupBoardRow, PanelGroupAction};

use crate::web::{csrf_field, esc, page, ui, Session, WebApp};

/// The groups as the World last published them.
pub type GroupBoardShared = Arc<Mutex<GroupBoard>>;

/// What the group pages say they apply to: PES 6 and WE 2007 groups, PES 2011
/// to PES 2013 communities and PES 2018 to PES 2021 clans (`docs/titles.md`,
/// online modes: communities and clans).
const GAMES: &str =
    "PES 6 and WE 2007 groups, PES 2011 to PES 2013 communities, PES 2018 to PES 2021 clans";

fn role_label(role: GroupRole) -> &'static str {
    match role {
        GroupRole::Leader => "Leader",
        GroupRole::Recruiter => "Recruiter",
        GroupRole::Member => "Member",
        GroupRole::Applicant => "Applicant",
        GroupRole::None => "-",
    }
}

fn hidden(name: &str, value: impl std::fmt::Display) -> String {
    format!("<input type=\"hidden\" name=\"{name}\" value=\"{value}\">")
}

/// A one-button form posting `fields` to `action`.
fn button(session: &Session, action: &str, fields: &[(&str, String)], label: &str) -> String {
    let inputs: String = fields.iter().map(|(n, v)| hidden(n, esc(v))).collect();
    format!(
        "<form method=\"post\" action=\"{action}\" style=\"display:inline\">{csrf}{inputs}\
         {btn}</form>",
        csrf = csrf_field(session),
        btn = ui::button(
            label,
            match label {
                "Kick" | "Reject" | "Leave" | "Withdraw application" => ui::Kind::Danger,
                "Apply" | "Approve" => ui::Kind::Primary,
                _ => ui::Kind::Secondary,
            }
        ),
    )
}

fn parse_user(fields: &HashMap<String, String>, key: &str) -> Option<UserId> {
    fields.get(key)?.parse::<u32>().ok().map(UserId)
}

fn parse_group(fields: &HashMap<String, String>) -> Option<GroupId> {
    fields.get("group")?.parse::<i32>().ok().map(GroupId)
}

impl WebApp {
    fn group_snapshot(&self) -> GroupBoard {
        self.groups
            .lock()
            .expect("no panic holds this lock")
            .clone()
    }

    /// Hand a group action to the World. Refused with a 503 when nothing
    /// runs the game, so the panel never reports an action that went nowhere.
    fn submit_group(&self, by: Option<UserId>, group: GroupId, action: PanelGroupAction) -> bool {
        let command = Command::PanelGroup { by, group, action };
        if let Some(sink) = &self.group_sink {
            sink.lock().expect("no panic holds this lock").push(command);
            return true;
        }
        match &self.runtime {
            Some(rt) => rt.try_send(RuntimeMsg::Command(command)),
            None => false,
        }
    }

    fn group_unavailable() -> HttpResponse {
        HttpResponse::text(503, "No game World is running\n")
    }

    /// The group `account` belongs to or has applied to.
    fn group_of_account(board: &GroupBoard, account: UserId) -> Option<&GroupBoardRow> {
        board.groups.iter().find(|g| {
            g.members.iter().any(|m| m.user == account)
                || g.applicants.iter().any(|m| m.user == account)
        })
    }

    pub(crate) fn groups_page(&self, session: &Session) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        let board = self.group_snapshot();
        let body = match Self::group_of_account(&board, account) {
            Some(group) => Self::own_group_card(session, group, account),
            None => Self::apply_card(session, &board, account),
        };
        let body = format!("{}{body}", ui::games_line(GAMES));
        HttpResponse::html(200, page("Groups", session, None, &body))
    }

    fn member_name(m: &GroupBoardMember) -> String {
        format!(
            "{}{}",
            esc(&m.name),
            if m.online { " (online)" } else { "" }
        )
    }

    fn own_group_card(session: &Session, group: &GroupBoardRow, account: UserId) -> String {
        let is_leader = group.leader == account;
        let applied = group.applicants.iter().any(|m| m.user == account);
        let gid = group.id.0.to_string();
        let members: Vec<Vec<String>> = group
            .members
            .iter()
            .map(|m| {
                let manage = if is_leader && m.user != account {
                    format!(
                        "{} {}",
                        button(
                            session,
                            "/groups/handover",
                            &[("group", gid.clone()), ("user", m.user.get().to_string())],
                            "Hand over",
                        ),
                        button(
                            session,
                            "/groups/kick",
                            &[("group", gid.clone()), ("user", m.user.get().to_string())],
                            "Kick",
                        ),
                    )
                } else {
                    String::new()
                };
                vec![
                    Self::member_name(m),
                    ui::badge(
                        role_label(m.role),
                        if m.role == GroupRole::Leader {
                            ui::Tone::Good
                        } else {
                            ui::Tone::Neutral
                        },
                    ),
                    format!("<div class=\"actions\" style=\"margin:0\">{manage}</div>"),
                ]
            })
            .collect();
        let applicants: String = if is_leader && !group.applicants.is_empty() {
            let rows: Vec<Vec<String>> = group
                .applicants
                .iter()
                .map(|m| {
                    let user = m.user.get().to_string();
                    vec![
                        Self::member_name(m),
                        format!(
                            "<div class=\"actions\" style=\"margin:0\">{}{}</div>",
                            button(
                                session,
                                "/groups/decide",
                                &[
                                    ("group", gid.clone()),
                                    ("user", user.clone()),
                                    ("accept", "1".into())
                                ],
                                "Approve",
                            ),
                            button(
                                session,
                                "/groups/decide",
                                &[
                                    ("group", gid.clone()),
                                    ("user", user),
                                    ("accept", "0".into())
                                ],
                                "Reject",
                            )
                        ),
                    ]
                })
                .collect();
            format!("<h3>Applications</h3>{}", ui::table(&["Player", ""], rows))
        } else {
            String::new()
        };
        let actions = if applied {
            button(
                session,
                "/groups/cancel",
                &[("group", gid.clone())],
                "Withdraw application",
            )
        } else if is_leader {
            format!(
                "<form method=\"post\" action=\"/groups/disband\" \
                 onsubmit=\"return confirm('Disband this group?')\">{}{}\
                 <button type=\"submit\" class=\"btn btn-danger\">Disband</button></form>",
                csrf_field(session),
                hidden("group", &gid),
            )
        } else {
            button(session, "/groups/leave", &[("group", gid.clone())], "Leave")
        };
        let state = if applied {
            "<p>Your application is waiting for the leader.</p>"
        } else {
            ""
        };
        format!(
            "<div class=\"card\"><div class=\"card-head\"><h2>{}{}</h2>{}</div>{state}\
             {}{applicants}<div class=\"actions\">{actions}</div></div>",
            ui::icon("people-group"),
            esc(&group.name),
            ui::badge(&group.title, ui::Tone::Neutral),
            ui::table(&["Player", "Role", ""], members),
        )
    }

    fn apply_card(session: &Session, board: &GroupBoard, account: UserId) -> String {
        let mine = board.titles.get(&account);
        let rows: Vec<Vec<String>> = board
            .groups
            .iter()
            .filter(|g| mine.is_none_or(|t| g.title.is_empty() || &g.title == t))
            .map(|g| {
                vec![
                    esc(&g.name),
                    esc(&g.title),
                    g.members.len().to_string(),
                    button(
                        session,
                        "/groups/apply",
                        &[("group", g.id.0.to_string())],
                        "Apply",
                    ),
                ]
            })
            .collect();
        if rows.is_empty() {
            return format!(
                "<div class=\"card\"><h2>{}Groups</h2>{}</div>",
                ui::icon("people-group"),
                ui::empty_state("No groups yet. Groups are created in the game.", None)
            );
        }
        format!(
            "<div class=\"card\"><h2>{}Groups</h2><p>You are not in a group. Apply to one below.</p>{}</div>",
            ui::icon("people-group"),
            ui::table(&["Name", "Title", "Members", ""], rows)
        )
    }

    /// Run one player-side action: signed in, a valid form, and the
    /// permission `allowed` checks against the published board.
    fn group_action(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
        allowed: impl Fn(&GroupBoardRow, UserId, &HashMap<String, String>) -> bool,
        build: impl Fn(&HashMap<String, String>) -> Option<PanelGroupAction>,
        apply_to_any: bool,
    ) -> HttpResponse {
        let account = match self.require_login(session) {
            Ok(id) => id,
            Err(r) => return r,
        };
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let (Some(group), Some(action)) = (parse_group(fields), build(fields)) else {
            return HttpResponse::text(400, "Bad request\n");
        };
        let board = self.group_snapshot();
        let Some(row) = board.groups.iter().find(|g| g.id == group) else {
            return HttpResponse::text(404, "No such group\n");
        };
        if !apply_to_any && !allowed(row, account, fields) {
            return HttpResponse::text(403, "Not allowed\n");
        }
        if apply_to_any && Self::group_of_account(&board, account).is_some() {
            return HttpResponse::text(400, "Already in a group\n");
        }
        if !self.submit_group(Some(account), group, action) {
            return Self::group_unavailable();
        }
        HttpResponse::redirect("/groups")
    }

    pub(crate) fn groups_post(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
        path: &str,
    ) -> HttpResponse {
        type F = HashMap<String, String>;
        let is_leader = |g: &GroupBoardRow, a: UserId, _: &F| g.leader == a;
        let is_member = |g: &GroupBoardRow, a: UserId, _: &F| g.members.iter().any(|m| m.user == a);
        let has_applied =
            |g: &GroupBoardRow, a: UserId, _: &F| g.applicants.iter().any(|m| m.user == a);
        // A leader acts on a member of their own group, never on themselves.
        let on_member = |g: &GroupBoardRow, a: UserId, f: &F| {
            g.leader == a
                && parse_user(f, "user")
                    .is_some_and(|u| u != a && g.members.iter().any(|m| m.user == u))
        };
        let on_applicant = |g: &GroupBoardRow, a: UserId, f: &F| {
            g.leader == a
                && parse_user(f, "user").is_some_and(|u| g.applicants.iter().any(|m| m.user == u))
        };
        match path {
            "/groups/apply" => self.group_action(
                session,
                fields,
                |_, _, _| true,
                |_| Some(PanelGroupAction::Apply),
                true,
            ),
            "/groups/cancel" => self.group_action(
                session,
                fields,
                has_applied,
                |_| Some(PanelGroupAction::CancelApplication),
                false,
            ),
            "/groups/leave" => self.group_action(
                session,
                fields,
                is_member,
                |_| Some(PanelGroupAction::Leave),
                false,
            ),
            "/groups/disband" => self.group_action(
                session,
                fields,
                is_leader,
                |_| Some(PanelGroupAction::Disband),
                false,
            ),
            "/groups/handover" => self.group_action(
                session,
                fields,
                on_member,
                |f| parse_user(f, "user").map(|target| PanelGroupAction::Handover { target }),
                false,
            ),
            "/groups/kick" => self.group_action(
                session,
                fields,
                on_member,
                |f| parse_user(f, "user").map(|target| PanelGroupAction::Kick { target }),
                false,
            ),
            "/groups/decide" => self.group_action(
                session,
                fields,
                on_applicant,
                |f| {
                    Some(PanelGroupAction::Decide {
                        applicant: parse_user(f, "user")?,
                        accept: f.get("accept").is_some_and(|a| a == "1"),
                    })
                },
                false,
            ),
            _ => HttpResponse::text(404, "Not found\n"),
        }
    }

    // --- Admin -----------------------------------------------------------

    pub(crate) fn admin_groups_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let board = self.group_snapshot();
        let wanted = ui::game_wanted(&crate::web::form_fields(query));
        let present = ui::games_present(board.groups.iter().map(|g| g.title.as_str()));
        let mut groups: Vec<&GroupBoardRow> = board
            .groups
            .iter()
            .filter(|g| wanted.is_none_or(|w| w.as_str() == g.title))
            .collect();
        groups.sort_by(|a, b| (&a.title, a.id.0).cmp(&(&b.title, b.id.0)));
        let cards: String = groups
            .iter()
            .map(|g| {
                let gid = g.id.0.to_string();
                let members: String = g
                    .members
                    .iter()
                    .map(|m| {
                        format!(
                            "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                            Self::member_name(m),
                            role_label(m.role),
                            if m.role == GroupRole::Leader {
                                String::new()
                            } else {
                                button(
                                    session,
                                    "/admin/groups/remove",
                                    &[("group", gid.clone()), ("user", m.user.get().to_string())],
                                    "Remove",
                                )
                            },
                        )
                    })
                    .collect();
                let applicants: String = g
                    .applicants
                    .iter()
                    .map(|m| format!("<tr><td>{}</td><td>Applicant</td><td></td></tr>", Self::member_name(m)))
                    .collect();
                format!(
                    "<div class=\"card\"><h2>{name} ({title})</h2>\
                     <table><tr><th>Player</th><th>Role</th><th></th></tr>{members}{applicants}</table>\
                     <form method=\"post\" action=\"/admin/groups/rename\">{csrf}{gidf}\
                     <label>Name <input type=\"text\" name=\"name\" value=\"{name}\" maxlength=\"{MAX_GROUP_NAME_LEN}\" required></label>\
                     <button type=\"submit\">Rename</button></form>\
                     <form method=\"post\" action=\"/admin/groups/disband\" \
                     onsubmit=\"return confirm('Disband this group?')\">{csrf}{gidf}\
                     <button type=\"submit\">Disband</button></form></div>",
                    name = esc(&g.name),
                    title = esc(&ui::game_name(&g.title)),
                    csrf = csrf_field(session),
                    gidf = hidden("group", &gid),
                )
            })
            .collect();
        let cards = if cards.is_empty() {
            "<div class=\"card\"><h2>Groups</h2><p>No groups.</p></div>".to_string()
        } else {
            cards
        };
        let body = format!(
            "{}{}{cards}",
            ui::games_line(GAMES),
            ui::game_filter("/admin/groups", &present, wanted, &[])
        );
        HttpResponse::html(200, page("Groups", session, None, &body))
    }

    pub(crate) fn admin_groups_post(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
        path: &str,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !Self::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let Some(group) = parse_group(fields) else {
            return HttpResponse::text(400, "Bad request\n");
        };
        let board = self.group_snapshot();
        let Some(row) = board.groups.iter().find(|g| g.id == group) else {
            return HttpResponse::text(404, "No such group\n");
        };
        let target = format!("group {} ({})", group.0, row.name);
        let (action, name, detail) = match path {
            "/admin/groups/disband" => (PanelGroupAction::Disband, "group-disband", String::new()),
            "/admin/groups/rename" => {
                let new = fields
                    .get("name")
                    .map(|n| n.trim().to_string())
                    .unwrap_or_default();
                if new.is_empty() || new.len() > MAX_GROUP_NAME_LEN {
                    return HttpResponse::text(400, "A group name is 1 to 48 characters\n");
                }
                let detail = format!("to {new}");
                (
                    PanelGroupAction::Rename { name: new },
                    "group-rename",
                    detail,
                )
            }
            "/admin/groups/remove" => {
                let Some(user) = parse_user(fields, "user") else {
                    return HttpResponse::text(400, "Bad request\n");
                };
                if row.leader == user || !row.members.iter().any(|m| m.user == user) {
                    return HttpResponse::text(400, "Not a removable member\n");
                }
                (
                    PanelGroupAction::Kick { target: user },
                    "group-remove-member",
                    format!("account {}", user.get()),
                )
            }
            _ => return HttpResponse::text(404, "Not found\n"),
        };
        if !self.submit_group(None, group, action) {
            return Self::group_unavailable();
        }
        self.audit(session, name, &target, &detail);
        HttpResponse::redirect("/admin/groups")
    }
}
