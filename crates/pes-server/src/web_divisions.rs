//! Divisions on the panel: `/admin/divisions` lists every ranked profile with
//! its division and points, and lets an admin correct them.
//!
//! Two kinds of title, two operations (READ from `pes_world::records` and
//! `pes_world::standings`):
//!
//! - A key-value title stores a standing: the division (1 is the top, up to
//!   `[divisions] divisions`) and the league points of the season under way.
//!   The admin sets either. The division is held between 1 and the last, the
//!   season points between 0 and what the season's matches can earn
//!   (`season_matches` times three plus the strength bonus), so the values are
//!   ones the rules can produce. A season that ends on its own still moves the
//!   division by those points, so a correction is not a lock.
//! - A PES5/PES6 title stores no division. It is worked out from the profile's
//!   points on every read (`PlayerStats::fixed_division`), and the points from
//!   the whole record. The only stored points are the ladder's, under
//!   `[ranking] points = "ladder"`: there the admin sets the ladder points
//!   (0 to 1000) and the division follows them. Under any other rule nothing
//!   but a correction to the matches moves a division, and the page says so.
//!
//! A change is sent to the World (`Command::AdminSetStanding`), which stores
//! the new totals as a recount does, and is written to the audit log with the
//! values before and after.

use std::collections::HashMap;

use pes_proto::Title;
use pes_service_gate::http::HttpResponse;
use pes_world::command::Command;
use pes_world::ids::ProfileId;
use pes_world::records::{scoring, PlayerStats, PointsRule};
use pes_world::standings::DivisionRules;

use crate::web::{csrf_field, esc, form_fields, page, Session, WebApp};
use crate::web_public::{fixed_scale, pool_label, standings, Standing};

/// Rows a title's table shows.
const ROWS: usize = 200;

/// The most league points a season's matches can earn under `rules`.
pub(crate) fn season_points_cap(rules: &DivisionRules) -> u32 {
    rules
        .season_matches
        .max(1)
        .saturating_mul(3 + rules.strength_bonus_max)
}

/// What a form asks the World to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Plan {
    pub division: Option<u8>,
    pub season_points: Option<u32>,
    pub ladder: Option<u32>,
}

/// A blank box keeps the value; anything else must be a number in range.
fn number(
    fields: &HashMap<String, String>,
    key: &str,
    lo: u32,
    hi: u32,
) -> Result<Option<u32>, ()> {
    match fields.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) => v
            .parse::<u32>()
            .ok()
            .filter(|n| (lo..=hi).contains(n))
            .map(Some)
            .ok_or(()),
    }
}

/// Check a form against the rules of the profile's title.
pub(crate) fn plan(
    fixed: bool,
    points_rule: PointsRule,
    rules: &DivisionRules,
    fields: &HashMap<String, String>,
) -> Result<Plan, &'static str> {
    if fixed {
        if points_rule != PointsRule::Ladder {
            return Err(
                "This title's division is worked out from the record; correct its matches\n",
            );
        }
        let ladder = number(fields, "ladder", 0, 1000)
            .map_err(|()| "Ladder points from 0 to 1000\n")?
            .ok_or("Ladder points from 0 to 1000\n")?;
        return Ok(Plan {
            ladder: Some(ladder),
            ..Plan::default()
        });
    }
    let division = number(fields, "division", 1, u32::from(rules.divisions.max(1)))
        .map_err(|()| "A division within the divisions in use\n")?;
    let season_points = number(fields, "season_points", 0, season_points_cap(rules))
        .map_err(|()| "Season points within what a season can earn\n")?;
    if division.is_none() && season_points.is_none() {
        return Err("Nothing to change\n");
    }
    Ok(Plan {
        division: division.map(|d| d as u8),
        season_points,
        ladder: None,
    })
}

fn title_links(active: Option<&str>, pools: &[&'static str], needle: &str) -> String {
    let mut options = vec![(String::new(), "All games".to_string())];
    options.extend(pools.iter().map(|p| (p.to_string(), pool_label(p))));
    crate::web::ui::filter_select_keeping(
        "/admin/divisions",
        "title",
        "Game",
        &options,
        active,
        &[("q", needle)],
    )
}

/// What the page says it applies to (`docs/titles.md`, online modes: no
/// divisions in PES 4 and PES 2014).
const GAMES: &str =
    "PES 5, WE9, PES 6, WE 2007, PES 2008 to PES 2013 and PES 2015 to PES 2021. PES 4 and PES 2014 have no divisions.";

fn row(s: &Standing, rules: &DivisionRules, ladder: bool, csrf: &str) -> String {
    let fixed = fixed_scale(s.pool);
    let (division, season, form) = if fixed {
        let name = s.division.map_or("-".to_string(), |d| d.to_string());
        let form = if ladder {
            format!(
                "<form method=\"post\" action=\"/admin/divisions/set\" style=\"margin:0\">{csrf}\
                 <input type=\"hidden\" name=\"profile\" value=\"{}\">\
                 <input type=\"number\" name=\"ladder\" min=\"0\" max=\"1000\" value=\"{}\" required>\
                 <button type=\"submit\">Set points</button></form>",
                s.profile, s.stats.ladder
            )
        } else {
            "<span class=\"muted\">Derived from the record</span>".to_string()
        };
        (name, "-".to_string(), form)
    } else {
        let st = rules.placed(s.stats.standing);
        let form = format!(
            "<form method=\"post\" action=\"/admin/divisions/set\" style=\"margin:0\">{csrf}\
             <input type=\"hidden\" name=\"profile\" value=\"{}\">\
             <label>Division <input type=\"number\" name=\"division\" min=\"1\" max=\"{}\" \
             value=\"{}\"></label> \
             <label>Season points <input type=\"number\" name=\"season_points\" min=\"0\" \
             max=\"{}\" value=\"{}\"></label>\
             <button type=\"submit\">Set</button></form>",
            s.profile,
            rules.divisions.max(1),
            st.division,
            season_points_cap(rules),
            st.season_points
        );
        (
            st.division.to_string(),
            format!("{} of {}", st.season_played, rules.season_matches),
            form,
        )
    };
    format!(
        "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
        s.rank,
        esc(&s.name),
        division,
        s.points,
        season,
        form
    )
}

impl WebApp {
    /// `GET /admin/divisions`: every ranked profile of each title.
    pub(crate) fn admin_divisions_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(storage) = &self.storage else {
            return HttpResponse::html(
                200,
                page("Divisions", session, None, "<p>No database configured.</p>"),
            );
        };
        let all = standings(&storage.lock().expect("no panic holds this lock"));
        let fields = form_fields(query);
        let wanted = fields.get("title").map(String::as_str);
        let needle = fields
            .get("q")
            .map(|q| q.trim().to_lowercase())
            .unwrap_or_default();
        let mut pools: Vec<&'static str> = all.iter().map(|s| s.pool).collect();
        pools.dedup();
        let rules = self.config.divisions;
        let ladder = scoring().points == PointsRule::Ladder;
        let csrf = csrf_field(session);
        let notice = match fields.get("done").map(String::as_str) {
            Some("set") => "<p class=\"flash\">Standing saved.</p>",
            _ => "",
        };
        let mut cards = String::new();
        for pool in &pools {
            if wanted.is_some_and(|w| w != *pool) {
                continue;
            }
            let rows: String = all
                .iter()
                .filter(|s| s.pool == *pool)
                .filter(|s| needle.is_empty() || s.name.to_lowercase().contains(&needle))
                .take(ROWS)
                .map(|s| row(s, &rules, ladder, &csrf))
                .collect();
            let note = if fixed_scale(pool) {
                if ladder {
                    "Division follows the ladder points, 250, 450, 600 and 750 between divisions."
                } else {
                    "Division and points are worked out from the profile's record on every read. \
                     Correct a match on the matches page to move them."
                }
            } else {
                "Division 1 is the top. Season points count toward the next promotion or relegation."
            };
            cards += &format!(
                "<div class=\"card\"><h2>{}</h2><p class=\"muted\">{note}</p>\
                 <table><tr><th>Rank</th><th>Player</th><th>Division</th><th>Points</th>\
                 <th>Season</th><th></th></tr>{rows}</table></div>",
                esc(&pool_label(pool)),
            );
        }
        if cards.is_empty() {
            cards = "<div class=\"card\"><p class=\"muted\">No ranked players.</p></div>".into();
        }
        let body =
            format!(
            "{notice}{games}{links}<div class=\"card\"><form method=\"get\" action=\"/admin/divisions\">\
             <label>Search <input type=\"text\" name=\"q\" value=\"{q}\"></label>{keep}\
             <button type=\"submit\">Search</button></form></div>{cards}",
            games = crate::web::ui::games_line(GAMES),
            links = title_links(wanted, &pools, &needle),
            q = esc(&needle),
            keep = wanted
                .map(|w| format!("<input type=\"hidden\" name=\"title\" value=\"{}\">", esc(w)))
                .unwrap_or_default(),
        );
        HttpResponse::html(200, page("Divisions", session, None, &body))
    }

    /// `POST /admin/divisions/set`: move one profile.
    pub(crate) fn admin_divisions_set(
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
        let Some(storage) = &self.storage else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let Some(profile) = fields
            .get("profile")
            .and_then(|p| p.trim().parse::<i32>().ok())
        else {
            return HttpResponse::text(404, "No such player\n");
        };
        let (title, before): (Option<Title>, PlayerStats) = {
            let storage = storage.lock().expect("no panic holds this lock");
            let tag = storage
                .profile_titles()
                .unwrap_or_default()
                .into_iter()
                .find(|(p, _)| *p == profile)
                .map(|(_, t)| t);
            (
                tag.and_then(|t| Title::from_str(pes_world::records::ranking_pool(&t))),
                storage.stats(profile).unwrap_or_default(),
            )
        };
        let Some(title) = title else {
            return HttpResponse::text(404, "No such player\n");
        };
        let rules = self.config.divisions;
        let fixed = fixed_scale(title.as_str());
        let plan = match plan(fixed, scoring().points, &rules, fields) {
            Ok(p) => p,
            Err(e) => return HttpResponse::text(400, e),
        };
        if !self.submit_admin_command(Command::AdminSetStanding {
            profile: ProfileId(profile),
            division: plan.division,
            season_points: plan.season_points,
            ladder: plan.ladder,
        }) {
            return HttpResponse::text(503, "No game World is running\n");
        }
        let was = rules.placed(before.standing);
        let mut detail = vec![title.as_str().to_string()];
        if let Some(d) = plan.division {
            detail.push(format!("division {} -> {d}", was.division));
        }
        if let Some(p) = plan.season_points {
            detail.push(format!("season points {} -> {p}", was.season_points));
        }
        if let Some(l) = plan.ladder {
            detail.push(format!("ladder {} -> {l}", before.ladder));
        }
        self.audit(
            session,
            "division-set",
            &format!("profile {profile}"),
            &detail.join(", "),
        );
        HttpResponse::redirect(&format!(
            "/admin/divisions?title={}&done=set",
            title.as_str()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_key_value_form_is_held_to_the_rules() {
        let rules = DivisionRules::default();
        let ok = plan(
            false,
            PointsRule::Default,
            &rules,
            &fields(&[("division", "3"), ("season_points", "")]),
        );
        assert_eq!(
            ok,
            Ok(Plan {
                division: Some(3),
                ..Plan::default()
            })
        );
        for bad in [
            fields(&[("division", "0")]),
            fields(&[("division", "13")]),
            fields(&[("division", "x")]),
            fields(&[("season_points", "51")]),
            fields(&[("division", ""), ("season_points", "")]),
        ] {
            assert!(
                plan(false, PointsRule::Default, &rules, &bad).is_err(),
                "{bad:?}"
            );
        }
        // Ten matches at three points and up to two bonus points each.
        assert_eq!(season_points_cap(&rules), 50);
    }

    #[test]
    fn a_fixed_binary_division_moves_only_through_the_ladder() {
        let rules = DivisionRules::default();
        let f = fields(&[("ladder", "640")]);
        assert!(plan(true, PointsRule::Default, &rules, &f).is_err());
        assert_eq!(
            plan(true, PointsRule::Ladder, &rules, &f),
            Ok(Plan {
                ladder: Some(640),
                ..Plan::default()
            })
        );
        assert!(plan(
            true,
            PointsRule::Ladder,
            &rules,
            &fields(&[("ladder", "1001")])
        )
        .is_err());
        assert!(plan(true, PointsRule::Ladder, &rules, &fields(&[])).is_err());
    }
}
