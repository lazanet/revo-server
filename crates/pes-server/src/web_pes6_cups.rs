//! Create, edit, open, close and delete the competitions PES6's Competition
//! menu lists, from the panel.
//!
//! The live set (`pes6_compe::SharedCups`) is swapped as soon as a change
//! passes `pes6_compe::validate`, the check the start-up path runs on the
//! stored set. The whole set is kept as JSON under the `pes6_cups` server
//! setting, which wins over the built-in starting set at the next start, and
//! every change is written to the audit log. A rejected change re-renders the
//! form and leaves the live set as it was.
//!
//! The fields are the ones the client shows or the server enforces: name,
//! places, team mode (three clubs or the entrant's Master League team), match
//! time, the entry window, the match window, and an open switch. The match
//! window is also the start and end the client's list and detail carry.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_era_fixedbinary::pes6_compe::{self as compe, Cup, SharedCups};
use pes_service_gate::http::HttpResponse;
use pes_world::command::Event;
use serde::{Deserialize, Serialize};

use crate::web::{csrf_field, esc, form_fields, page, Session, WebApp};

/// The `server_settings` key the whole set is kept under.
pub const SETTING_KEY: &str = "pes6_cups";

/// One cup as it is stored. Times are Unix seconds, UTC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CupConfig {
    pub id: u32,
    pub name: String,
    pub capacity: u8,
    /// The entrant loads their Master League team instead of picking clubs.
    pub master_league: bool,
    pub match_minutes: Option<u8>,
    pub open: bool,
    pub entry_from: Option<i64>,
    pub entry_until: Option<i64>,
    pub match_from: Option<i64>,
    pub match_until: Option<i64>,
}

impl Default for CupConfig {
    fn default() -> Self {
        Self {
            id: *compe::COMPE_IDS.start(),
            name: String::new(),
            capacity: 8,
            master_league: false,
            match_minutes: None,
            open: true,
            entry_from: None,
            entry_until: None,
            match_from: None,
            match_until: None,
        }
    }
}

impl CupConfig {
    fn to_cup(&self) -> Cup {
        Cup {
            compe: self.id,
            name: self.name.clone(),
            capacity: self.capacity,
            own_team: self.master_league,
            match_minutes: self.match_minutes,
            open: self.open,
            entry_from: self.entry_from,
            entry_until: self.entry_until,
            match_from: self.match_from,
            match_until: self.match_until,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pes6CupsConfig {
    pub cups: Vec<CupConfig>,
}

impl Pes6CupsConfig {
    /// The set a deployment starts with when nothing is stored: the built-in
    /// cups, with the file's `[pes6_competition]` match times applied.
    pub fn from_config(config: &crate::config::Config) -> Self {
        let minutes = &config.pes6_competition;
        let cups = compe::builtin()
            .into_iter()
            .map(|c| {
                let own = minutes
                    .cup
                    .iter()
                    .find(|o| o.compe == c.compe)
                    .map(|o| o.match_minutes);
                CupConfig {
                    id: c.compe,
                    name: c.name,
                    capacity: c.capacity,
                    master_league: c.own_team,
                    match_minutes: own,
                    ..CupConfig::default()
                }
            })
            .collect();
        Self { cups }
    }

    /// The stored set if there is one and it passes the same check, else the
    /// file's.
    pub fn resolve(config: &crate::config::Config, stored: Option<&str>) -> Self {
        match stored.map(serde_json::from_str::<Self>) {
            Some(Ok(set)) if set.build().is_ok() => set,
            Some(_) => {
                tracing::warn!("the stored PES6 cups did not load; using the built-in set");
                Self::from_config(config)
            }
            None => Self::from_config(config),
        }
    }

    pub fn build(&self) -> Result<Vec<Cup>, String> {
        let cups: Vec<Cup> = self.cups.iter().map(CupConfig::to_cup).collect();
        compe::validate(&cups)?;
        Ok(cups)
    }
}

/// The live set and the config it was built from.
#[derive(Clone)]
pub struct Pes6CupsAdmin {
    pub shared: SharedCups,
    set: Arc<Mutex<Pes6CupsConfig>>,
}

impl Pes6CupsAdmin {
    pub fn new(shared: SharedCups, set: Pes6CupsConfig) -> Self {
        Self {
            shared,
            set: Arc::new(Mutex::new(set)),
        }
    }

    pub fn current(&self) -> Pes6CupsConfig {
        self.set.lock().expect("no panic holds this lock").clone()
    }

    /// Check `new`, make it the live set, and give back the JSON to keep.
    pub fn apply(&self, new: Pes6CupsConfig) -> Result<String, String> {
        let cups = new.build()?;
        let json = serde_json::to_string(&new).map_err(|e| e.to_string())?;
        self.shared.replace(cups);
        *self.set.lock().expect("no panic holds this lock") = new;
        Ok(json)
    }
}

fn when_text(secs: Option<i64>) -> String {
    secs.map(|s| crate::web::utc_time(s).replace(" UTC", ""))
        .unwrap_or_default()
}

fn read_when(label: &str, text: &str) -> Result<Option<i64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<i64>()
        .ok()
        .or_else(|| pes_era_keyvalue::moment::parse_utc(text))
        .map(Some)
        .ok_or_else(|| format!("{label}: a UTC date and time, like 2026-10-01 18:00, or empty"))
}

/// A cup read out of a posted form, or what is wrong with it.
fn read_cup(fields: &HashMap<String, String>) -> Result<CupConfig, String> {
    let get = |k: &str| fields.get(k).map(|v| v.trim()).unwrap_or_default();
    let number = |k: &str, label: &str| {
        get(k)
            .parse::<u32>()
            .map_err(|_| format!("{label}: a whole number"))
    };
    let minutes = match get("match_minutes") {
        "" => None,
        m => Some(
            m.parse::<u8>()
                .map_err(|_| "Match time: minutes, or empty for the server's".to_string())?,
        ),
    };
    Ok(CupConfig {
        id: number("id", "Id")?,
        name: get("name").to_string(),
        capacity: number("capacity", "Places")?.try_into().unwrap_or(0),
        master_league: get("team_mode") == "master_league",
        match_minutes: minutes,
        open: !get("open").is_empty(),
        entry_from: read_when("Entry opens", get("entry_from"))?,
        entry_until: read_when("Entry closes", get("entry_until"))?,
        match_from: read_when("Matches start", get("match_from"))?,
        match_until: read_when("Matches end", get("match_until"))?,
    })
}

fn values_of(c: &CupConfig) -> HashMap<String, String> {
    let mut v = HashMap::new();
    let mut put = |k: &str, s: String| {
        v.insert(k.to_string(), s);
    };
    put("id", c.id.to_string());
    put("name", c.name.clone());
    put("capacity", c.capacity.to_string());
    put(
        "team_mode",
        if c.master_league {
            "master_league"
        } else {
            "clubs"
        }
        .into(),
    );
    put(
        "match_minutes",
        c.match_minutes.map(|m| m.to_string()).unwrap_or_default(),
    );
    put("open", if c.open { "on" } else { "" }.into());
    put("entry_from", when_text(c.entry_from));
    put("entry_until", when_text(c.entry_until));
    put("match_from", when_text(c.match_from));
    put("match_until", when_text(c.match_until));
    v
}

impl WebApp {
    /// Entrants of the running (unfinished) competition with this id.
    fn pes6_cup_entrants(&self, id: u32) -> usize {
        let Some(storage) = &self.storage else {
            return 0;
        };
        let all = crate::web_competitions::load(&storage.lock().expect("no panic holds this lock"));
        all.iter()
            .filter(|r| r.compe == id && !r.finished)
            .map(|r| r.entrants.len())
            .sum()
    }

    /// Stores and audits a swapped set. `Err` is a response to return.
    fn pes6_cups_commit(
        &self,
        session: &Session,
        new: Pes6CupsConfig,
        action: &str,
        target: &str,
    ) -> Result<(), String> {
        let (Some(admin), Some(events)) = (&self.pes6_cups_admin, &self.events) else {
            return Err("No database configured".into());
        };
        let stored = admin.apply(new)?;
        let _ = events.try_send(vec![Event::SettingSaved {
            key: SETTING_KEY.into(),
            value: stored,
        }]);
        self.audit(session, action, target, "");
        Ok(())
    }

    /// `GET /admin/pes6-cups` is the old address of the in-game cups, which now
    /// share the cups page with the panel-run knockout cups.
    pub(crate) fn admin_pes6_cups_page(&self, session: &Session) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        HttpResponse::redirect("/admin/cups#in-game")
    }

    /// The one-line result message for `?done=..` on the cups page.
    pub(crate) fn pes6_cups_flash(query: &str) -> String {
        let flash = match form_fields(query).get("done").map(String::as_str) {
            Some("create") => "Saved.",
            Some("edit") => "Changes saved.",
            Some("delete") => "Deleted.",
            Some("open") => "Opened.",
            Some("close") => "Closed.",
            _ => return String::new(),
        };
        format!("<p class=\"flash\">{flash}</p>")
    }

    /// The "In-game Competition cups" section of the cups page. Only the
    /// PES6 profile is given the editable cup set (`with_competition_cups`),
    /// and PES5 has no Competition menu in its client.
    pub(crate) fn pes6_cups_section(&self, session: &Session) -> String {
        let head = |action: &str| {
            format!(
                "<div class=\"card-head\"><h2>In-game Competition cups</h2>{action}</div>\
                 <p class=\"muted\">Players join these from the game's Competition menu. \
                 Served to PES 6 clients; PES 5 has no Competition menu.</p>"
            )
        };
        let Some(admin) = &self.pes6_cups_admin else {
            return format!(
                "<div class=\"card\" id=\"in-game\">{}<p class=\"muted\">No database configured.</p></div>",
                head("")
            );
        };
        let csrf = csrf_field(session);
        let now = self.now();
        let rows: String = admin
            .current()
            .cups
            .iter()
            .map(|c| {
                let cup = c.to_cup();
                let state = if !c.open {
                    "Closed"
                } else if cup.entry_open(now) && cup.match_open(now) {
                    "Open"
                } else if cup.entry_open(now) {
                    "Entries only"
                } else if cup.match_open(now) {
                    "Matches only"
                } else {
                    "Outside its windows"
                };
                let (toggle, label) = if c.open {
                    ("close", "Close")
                } else {
                    ("open", "Open")
                };
                format!(
                    "<tr><td>{id}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td>\
                     <td>{state}</td><td>{}</td>\
                     <td><a class=\"btn\" href=\"/admin/pes6-cups/edit?id={id}\">Edit</a> \
                     <form method=\"post\" action=\"/admin/pes6-cups/{toggle}\" style=\"display:inline\">{csrf}\
                     <input type=\"hidden\" name=\"id\" value=\"{id}\"><button type=\"submit\">{label}</button></form> \
                     <form method=\"post\" action=\"/admin/pes6-cups/delete\" style=\"display:inline\" \
                     onsubmit=\"return confirm('Delete this?')\">{csrf}\
                     <input type=\"hidden\" name=\"id\" value=\"{id}\"><button type=\"submit\" class=\" btn-danger\">Delete</button></form></td></tr>",
                    esc(&c.name),
                    c.capacity,
                    if c.master_league { "Master League" } else { "Clubs" },
                    admin_minutes(c),
                    self.pes6_cup_entrants(c.id),
                    id = c.id,
                )
            })
            .collect();
        let new = crate::web::ui::button_link(
            "New in-game cup",
            "/admin/pes6-cups/edit",
            crate::web::ui::Kind::Primary,
        );
        format!(
            "<div class=\"card\" id=\"in-game\">{}\
             <table><tr><th>Id</th><th>Name</th><th>Places</th><th>Teams</th><th>Match time</th>\
             <th>Now</th><th>Entrants</th><th></th></tr>{rows}</table>\
             <p class=\"muted\">Changes take effect at once and are kept in the database. \
             Times are UTC. A closed cup is listed with an X and refuses entries and play requests.</p></div>",
            head(&new)
        )
    }

    fn pes6_cup_form(
        &self,
        session: &Session,
        original: Option<u32>,
        values: &HashMap<String, String>,
        error: Option<&str>,
        status: u16,
    ) -> HttpResponse {
        let v = |k: &str| esc(values.get(k).map(String::as_str).unwrap_or_default());
        let text = |label: &str, name: &str| {
            format!(
                "<label>{label} <input type=\"text\" name=\"{name}\" value=\"{}\"></label>",
                v(name)
            )
        };
        let selected = |name: &str, option: &str| {
            if values.get(name).map(String::as_str) == Some(option) {
                " selected"
            } else {
                ""
            }
        };
        let times = ["", "5", "10", "15", "20", "25", "30"]
            .iter()
            .map(|m| {
                let label = if m.is_empty() { "Server default" } else { m };
                format!(
                    "<option value=\"{m}\"{}>{label}</option>",
                    selected("match_minutes", m)
                )
            })
            .collect::<String>();
        let error = error
            .map(|e| format!("<p class=\"flash\">{}</p>", esc(e)))
            .unwrap_or_default();
        let heading = if original.is_some() { "Edit" } else { "New" };
        let body = format!(
            "{error}<div class=\"card\"><h2>{heading} - in-game Competition cup</h2>\
             <form method=\"post\" action=\"/admin/pes6-cups/save\">{csrf}\
             <input type=\"hidden\" name=\"original\" value=\"{orig}\">\
             {id}{name}{capacity}\
             <label>Teams <select name=\"team_mode\">\
             <option value=\"clubs\"{clubs}>Three clubs picked at entry</option>\
             <option value=\"master_league\"{ml}>The entrant's Master League team</option></select></label>\
             <label>Match time (minutes) <select name=\"match_minutes\">{times}</select></label>\
             <label>Open <input type=\"checkbox\" name=\"open\" value=\"on\"{open}></label>\
             {entry_from}{entry_until}{match_from}{match_until}\
             <p class=\"muted\">Times are UTC, like 2026-10-01 18:00; empty is no limit. \
             The match window is also the start and end the game shows.</p>\
             <button type=\"submit\">Save</button></form>\
             <p><a href=\"/admin/cups#in-game\">Back</a></p></div>",
            csrf = csrf_field(session),
            orig = original.map(|o| o.to_string()).unwrap_or_default(),
            id = text(
                &format!(
                    "Id ({} to {})",
                    compe::COMPE_IDS.start(),
                    compe::COMPE_IDS.end()
                ),
                "id"
            ),
            name = text("Name", "name"),
            capacity = text("Places (2, 4, 8 or 16)", "capacity"),
            clubs = selected("team_mode", "clubs"),
            ml = selected("team_mode", "master_league"),
            open = if values.get("open").is_some_and(|o| !o.is_empty()) {
                " checked"
            } else {
                ""
            },
            entry_from = text("Entry opens", "entry_from"),
            entry_until = text("Entry closes", "entry_until"),
            match_from = text("Matches start", "match_from"),
            match_until = text("Matches end", "match_until"),
        );
        HttpResponse::html(status, page("PES 6 competitions", session, None, &body))
    }

    /// `GET /admin/pes6-cups/edit?id=..` (no id is a new cup).
    pub(crate) fn admin_pes6_cup_edit_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(admin) = &self.pes6_cups_admin else {
            return HttpResponse::text(404, "Not found\n");
        };
        let set = admin.current();
        let id = form_fields(query)
            .get("id")
            .and_then(|i| i.parse::<u32>().ok());
        let cup = match id {
            Some(id) => match set.cups.iter().find(|c| c.id == id) {
                Some(c) => c.clone(),
                None => return HttpResponse::text(404, "No such cup\n"),
            },
            None => CupConfig {
                id: set
                    .cups
                    .iter()
                    .map(|c| c.id + 1)
                    .max()
                    .unwrap_or(*compe::COMPE_IDS.start())
                    .max(*compe::COMPE_IDS.start()),
                ..CupConfig::default()
            },
        };
        self.pes6_cup_form(session, id, &values_of(&cup), None, 200)
    }

    /// `POST /admin/pes6-cups/save`: create when `original` is empty, else edit.
    pub(crate) fn admin_pes6_cup_save(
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
        let Some(admin) = &self.pes6_cups_admin else {
            return HttpResponse::text(404, "Not found\n");
        };
        let original = fields.get("original").and_then(|o| o.parse::<u32>().ok());
        let fail = |msg: &str| self.pes6_cup_form(session, original, fields, Some(msg), 400);
        let cup = match read_cup(fields) {
            Ok(c) => c,
            Err(e) => return fail(&e),
        };
        let mut set = admin.current();
        match original {
            Some(o) => {
                let Some(slot) = set.cups.iter_mut().find(|c| c.id == o) else {
                    return HttpResponse::text(404, "No such cup\n");
                };
                // A running competition keeps the places and bracket it was
                // started with; changing them under its entrants is refused.
                if (cup.id != o || cup.capacity != slot.capacity) && self.pes6_cup_entrants(o) > 0 {
                    return fail("This cup has entrants: its id and places cannot change");
                }
                *slot = cup.clone();
            }
            None => set.cups.push(cup.clone()),
        }
        let action = if original.is_some() {
            "pes6-cup-edit"
        } else {
            "pes6-cup-create"
        };
        if let Err(e) = self.pes6_cups_commit(session, set, action, &format!("cup {}", cup.id)) {
            return fail(&e);
        }
        let done = if original.is_some() { "edit" } else { "create" };
        HttpResponse::redirect(&format!("/admin/cups?done={done}#in-game"))
    }

    /// `POST /admin/pes6-cups/{open,close,delete}`.
    pub(crate) fn admin_pes6_cup_action(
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
        let Some(admin) = &self.pes6_cups_admin else {
            return HttpResponse::text(404, "Not found\n");
        };
        let action = path.trim_start_matches("/admin/pes6-cups/");
        let Some(id) = fields.get("id").and_then(|i| i.parse::<u32>().ok()) else {
            return HttpResponse::text(404, "Not found\n");
        };
        let mut set = admin.current();
        let Some(at) = set.cups.iter().position(|c| c.id == id) else {
            return HttpResponse::text(404, "No such cup\n");
        };
        match action {
            "open" | "close" => set.cups[at].open = action == "open",
            "delete" => {
                if self.pes6_cup_entrants(id) > 0 {
                    return HttpResponse::text(
                        400,
                        "This cup has entrants. Close it instead, or remove them first.\n",
                    );
                }
                set.cups.remove(at);
            }
            _ => return HttpResponse::text(404, "Not found\n"),
        }
        match self.pes6_cups_commit(
            session,
            set,
            &format!("pes6-cup-{action}"),
            &format!("cup {id}"),
        ) {
            Ok(()) => HttpResponse::redirect(&format!("/admin/cups?done={action}#in-game")),
            Err(e) => HttpResponse::text(400, format!("{e}\n")),
        }
    }
}

fn admin_minutes(c: &CupConfig) -> String {
    c.match_minutes
        .map_or_else(|| "default".to_string(), |m| format!("{m} min"))
}
