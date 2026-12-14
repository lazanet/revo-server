//! The admin panel's cups page: the in-game Competition cups (see
//! `web_pes6_cups`) above, then the panel-run knockout cups: open a cup, enter players, activate it,
//! award a tie by walkover, and delete it. The rules are `pes_world::cup`'s; every action is
//! a `Command::AdminCup` to the live World, and the page reads the cups back
//! from storage, where each change lands as `Event::CupSaved`.

use std::collections::HashMap;

use pes_runtime::RuntimeMsg;
use pes_service_gate::http::HttpResponse;
use pes_world::command::Command;
use pes_world::cup::{CupAction, CupKind, CupStatus, TieStatus};
use pes_world::ids::ProfileId;

use crate::web::{esc, Session, WebApp};

impl WebApp {
    pub(crate) fn admin_cups_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let in_game = format!(
            "{}{}{}",
            crate::web::ui::games_line("PES 5, WE9, PES 6 and WE 2007"),
            Self::pes6_cups_flash(query),
            self.pes6_cups_section(session)
        );
        let Some(storage) = &self.storage else {
            return HttpResponse::html(
                200,
                crate::web::page(
                    "Cups",
                    session,
                    None,
                    &format!("{in_game}<p>No database configured.</p>"),
                ),
            );
        };
        let storage = storage.lock().expect("no panic holds this lock");
        let cups = storage.all_cups().unwrap_or_default();
        let names: HashMap<i32, String> = storage
            .all_profiles()
            .unwrap_or_default()
            .into_iter()
            .collect();
        drop(storage);
        let name = |p: ProfileId| names.get(&p.0).cloned().unwrap_or_else(|| p.0.to_string());
        let csrf = crate::web::csrf_field(session);
        let cards: String = cups
            .iter()
            .rev()
            .map(|c| {
                let entrants: String = c
                    .entrants
                    .iter()
                    .map(|e| {
                        let withdraw = if c.status == CupStatus::Open {
                            format!(
                                "<form method=\"post\" action=\"/admin/cups/withdraw\" style=\"display:inline\">{csrf}\
                                 <input type=\"hidden\" name=\"cup\" value=\"{}\"><input type=\"hidden\" name=\"profile\" value=\"{}\">\
                                 <button type=\"submit\" class=\" btn-danger\">Remove</button></form>",
                                c.id, e.profile.0
                            )
                        } else {
                            String::new()
                        };
                        format!(
                            "<tr><td>{}</td><td>{}</td><td>{:?}</td><td>{withdraw}</td></tr>",
                            if e.seed > 0 { e.seed.to_string() } else { "-".into() },
                            esc(&e.name),
                            e.status,
                        )
                    })
                    .collect();
                let ties: String = c
                    .ties
                    .iter()
                    .map(|t| {
                        let award = |winner: ProfileId, label: &str| {
                            format!(
                                "<form method=\"post\" action=\"/admin/cups/walkover\" style=\"display:inline\">{csrf}\
                                 <input type=\"hidden\" name=\"cup\" value=\"{}\"><input type=\"hidden\" name=\"home\" value=\"{}\">\
                                 <input type=\"hidden\" name=\"away\" value=\"{}\"><input type=\"hidden\" name=\"winner\" value=\"{}\">\
                                 <button type=\"submit\">{label}</button></form>",
                                c.id, t.home.0, t.away.0, winner.0
                            )
                        };
                        let action = if t.status == TieStatus::Pending {
                            format!("{} {}", award(t.home, "Walkover to home"), award(t.away, "Walkover to away"))
                        } else {
                            t.winner.map(|w| format!("won by {}", esc(&name(w)))).unwrap_or_default()
                        };
                        format!(
                            "<tr><td>{}</td><td>{}</td><td>{}</td><td>{:?}</td><td>{action}</td></tr>",
                            t.round,
                            esc(&name(t.home)),
                            esc(&name(t.away)),
                            t.status,
                        )
                    })
                    .collect();
                let open_forms = if c.status == CupStatus::Open {
                    format!(
                        "<form method=\"post\" action=\"/admin/cups/enter\">{csrf}\
                         <input type=\"hidden\" name=\"cup\" value=\"{id}\">\
                         <label>Player (id or name) <input type=\"text\" name=\"player\" required></label>\
                         <button type=\"submit\">Enter</button></form>\
                         <form method=\"post\" action=\"/admin/cups/activate\">{csrf}\
                         <input type=\"hidden\" name=\"cup\" value=\"{id}\">\
                         <button type=\"submit\">Activate</button></form>",
                        id = c.id
                    )
                } else {
                    String::new()
                };
                let delete = format!(
                    "<form method=\"post\" action=\"/admin/cups/delete\" \
                     onsubmit=\"return confirm('Delete this cup and the medals it awarded?')\">{csrf}\
                     <input type=\"hidden\" name=\"cup\" value=\"{}\"><button type=\"submit\" class=\" btn-danger\">Delete cup</button></form>",
                    c.id
                );
                format!(
                    "<div class=\"card\"><h2>{} ({}, {:?})</h2>\
                     <table><tr><th>Seed</th><th>Player</th><th>Status</th><th></th></tr>{entrants}</table>\
                     <table><tr><th>Round</th><th>Home</th><th>Away</th><th>Status</th><th></th></tr>{ties}</table>{open_forms}{delete}</div>",
                    esc(&c.name),
                    c.kind.as_str(),
                    c.status,
                )
            })
            .collect();
        let body = format!(
            "{in_game}<div class=\"card\" id=\"panel\">\
             <div class=\"card-head\"><h2>Panel-run knockout cups</h2></div>\
             <p class=\"muted\">You enter the players here and recorded room matches between them decide \
             each tie; the game has no screen for these. All entrants of a cup play the same game.</p>\
             <form method=\"post\" action=\"/admin/cups/create\">{csrf}\
             <label>Name <input type=\"text\" name=\"name\" required></label>\
             <label>Kind <select name=\"kind\"><option value=\"competition\">Competition</option>\
             <option value=\"winnerscup\">Winners' cup</option></select></label>\
             <button type=\"submit\">Open a knockout cup</button></form>\
             <p class=\"muted\">Players are seeded by points when the cup is activated. A tie is decided by a recorded \
             match between its two players in a lobby that records matches; the final's winner and \
             loser get a gold and a silver medal of the cup's kind.</p></div>{cards}"
        );
        HttpResponse::html(200, crate::web::page("Cups", session, None, &body))
    }

    /// The profile `typed` (an id or a name) names, if it may enter `cup`: a
    /// stored PES5/PES6-family profile, of the same title as the cup's other
    /// entrants, since a tie is decided by a match the two can only play in
    /// one game's lobby.
    fn cup_entrant(&self, cup: u32, typed: &str) -> Result<ProfileId, String> {
        let Some(storage) = &self.storage else {
            return Err("No database configured".into());
        };
        let storage = storage.lock().expect("no panic holds this lock");
        let all = storage.all_profiles().unwrap_or_default();
        let (id, name) = match typed.parse::<i32>() {
            Ok(id) => all.into_iter().find(|(p, _)| *p == id),
            Err(_) => all.into_iter().find(|(_, n)| n.eq_ignore_ascii_case(typed)),
        }
        .ok_or_else(|| format!("No PES5 or PES6 player is called {typed}"))?;
        let titles: HashMap<i32, String> = storage
            .profile_titles()
            .unwrap_or_default()
            .into_iter()
            .collect();
        let pool = |p: i32| {
            titles
                .get(&p)
                .map(|t| pes_world::records::ranking_pool(t))
                .filter(|p| !p.is_empty())
        };
        let fixed = |p: &str| {
            pes_proto::Title::from_str(p).is_some_and(|t| t.era() == pes_proto::Era::FixedBinary)
        };
        let mine = pool(id).filter(|p| fixed(p)).ok_or_else(|| {
            format!("{name} is not a PES5 or PES6 player; cups are for those titles")
        })?;
        let cups = storage.all_cups().unwrap_or_default();
        let other = cups.iter().find(|c| c.id == cup).and_then(|c| {
            c.entrants
                .iter()
                .filter_map(|e| pool(e.profile.0))
                .find(|p| *p != mine)
        });
        match other {
            Some(other) => Err(format!(
                "{name} plays {}, and this cup's players play {}",
                crate::web_public::pool_label(mine),
                crate::web_public::pool_label(other)
            )),
            None => Ok(ProfileId(id)),
        }
    }

    pub(crate) fn admin_cup_action(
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
        let num = |k: &str| fields.get(k).and_then(|v| v.trim().parse::<i64>().ok());
        let cup = num("cup").map(|c| c as u32);
        let player = |k: &str| num(k).map(|p| ProfileId(p as i32));
        let action = match path {
            "/admin/cups/create" => {
                let name = fields
                    .get("name")
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty());
                let kind = fields.get("kind").and_then(|k| CupKind::parse(k));
                name.zip(kind)
                    .map(|(name, kind)| CupAction::Create { name, kind })
            }
            "/admin/cups/enter" => {
                let typed = fields
                    .get("player")
                    .map(|p| p.trim().to_string())
                    .unwrap_or_default();
                match cup.map(|cup| self.cup_entrant(cup, &typed)) {
                    Some(Ok(profile)) => cup.map(|cup| CupAction::Enter { cup, profile }),
                    Some(Err(why)) => return HttpResponse::text(400, format!("{why}\n")),
                    None => None,
                }
            }
            "/admin/cups/delete" => cup.map(|cup| CupAction::Delete { cup }),
            "/admin/cups/withdraw" => cup
                .zip(player("profile"))
                .map(|(cup, profile)| CupAction::Withdraw { cup, profile }),
            "/admin/cups/activate" => cup.map(|cup| CupAction::Activate { cup }),
            "/admin/cups/walkover" => match (cup, player("home"), player("away"), player("winner"))
            {
                (Some(cup), Some(home), Some(away), Some(winner)) => Some(CupAction::Walkover {
                    cup,
                    home,
                    away,
                    winner,
                }),
                _ => None,
            },
            _ => None,
        };
        let Some(action) = action else {
            return HttpResponse::text(
                400,
                "That cup action is missing a field or names no player\n",
            );
        };
        self.audit(
            session,
            "cup",
            path.trim_start_matches("/admin/cups/"),
            &format!("{action:?}"),
        );
        match &self.runtime {
            Some(rt) => {
                rt.try_send(RuntimeMsg::Command(Command::AdminCup { action }));
            }
            None => return HttpResponse::text(503, "No game World is running\n"),
        }
        HttpResponse::redirect("/admin/cups#panel")
    }
}
