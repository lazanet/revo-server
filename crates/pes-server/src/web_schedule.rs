//! Create, edit and delete the competitions a deployment runs, from the panel:
//! `[[events]]`, `[[efootball_league]]`, `[[matchday]]` and `[[competitions]]`.
//!
//! The schedule the game handlers read (`SharedSchedule`) and the online
//! cups (`pes2013_compe::configure`) are swapped as soon as a change passes
//! the same checks the start-up path runs (`competitions_config::schedule`
//! and `offers`). The whole set is kept as JSON under the `schedule` server
//! setting, which wins over `revoserver.toml` at the next start; the file is
//! only the starting default. Every change is written to the audit log.
//!
//! A form edits the fields an operator normally sets. A TOML box edits one
//! whole item, for the rare fields the form does not show.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_era_keyvalue::competitions::{self as comp, SharedSchedule};
use pes_service_gate::http::HttpResponse;
use pes_world::command::Event;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::competitions_config as cc;
use crate::web::{csrf_field, esc, form_fields, page, Session, WebApp};

/// The `server_settings` key the whole set is kept under.
pub const SETTING_KEY: &str = "schedule";

/// Everything the four config sections define.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScheduleConfig {
    pub events: Vec<cc::EventConfig>,
    pub efootball_league: Vec<cc::LeagueConfig>,
    pub matchday: Vec<cc::MatchdayConfig>,
    pub competitions: Vec<cc::CompetitionConfig>,
}

impl ScheduleConfig {
    pub fn from_config(config: &crate::config::Config) -> Self {
        Self {
            events: config.events.clone(),
            efootball_league: config.efootball_league.clone(),
            matchday: config.matchday.clone(),
            competitions: config.competitions.clone(),
        }
    }

    /// The stored set if there is one, else the file's.
    pub fn resolve(config: &crate::config::Config, stored: Option<&str>) -> Self {
        match stored.map(serde_json::from_str::<Self>) {
            Some(Ok(set)) => set,
            Some(Err(e)) => {
                tracing::warn!(error = %e, "the stored schedule did not parse; using the configuration file");
                Self::from_config(config)
            }
            None => Self::from_config(config),
        }
    }

    pub fn build(
        &self,
    ) -> Result<(comp::Schedule, Vec<pes_era_keyvalue::pes2013_compe::Offer>), String> {
        let schedule = cc::schedule(&self.events, &self.efootball_league, &self.matchday)?;
        let offers = cc::offers(&self.competitions)?;
        Ok((schedule, offers))
    }
}

/// The live schedule and the set it was built from.
#[derive(Clone)]
pub struct ScheduleAdmin {
    pub shared: SharedSchedule,
    set: Arc<Mutex<ScheduleConfig>>,
}

impl ScheduleAdmin {
    pub fn new(shared: SharedSchedule, set: ScheduleConfig) -> Self {
        Self {
            shared,
            set: Arc::new(Mutex::new(set)),
        }
    }

    pub fn current(&self) -> ScheduleConfig {
        self.set.lock().expect("no panic holds this lock").clone()
    }

    /// Check `new`, make it the live schedule, and give back the JSON to keep.
    pub fn apply(&self, new: ScheduleConfig) -> Result<String, String> {
        let (schedule, offers) = new.build()?;
        let json = serde_json::to_string(&new).map_err(|e| e.to_string())?;
        self.shared.replace(schedule);
        pes_era_keyvalue::pes2013_compe::configure(offers);
        *self.set.lock().expect("no panic holds this lock") = new;
        Ok(json)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Event,
    League,
    Matchday,
    Competition,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Event, Kind::League, Kind::Matchday, Kind::Competition];

    fn slug(self) -> &'static str {
        match self {
            Kind::Event => "event",
            Kind::League => "league",
            Kind::Matchday => "matchday",
            Kind::Competition => "competition",
        }
    }

    fn from_slug(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.slug() == s)
    }

    fn label(self) -> &'static str {
        match self {
            Kind::Event => "Event",
            Kind::League => "eFootball League",
            Kind::Matchday => "Matchday",
            Kind::Competition => "Cup (Competition > Online)",
        }
    }

    /// The games this kind applies to, for [`ui::games_line`]. READ from the
    /// clients and observed on retail ones; see
    /// `docs/pes-online-events-and-myclub.md` and `docs/titles.md`.
    fn games(self) -> &'static str {
        match self {
            Kind::Event => "PES 2016 to PES 2021",
            Kind::League => "PES 2017 and PES 2021",
            Kind::Matchday => "PES 2021",
            Kind::Competition => "PES 2011 to PES 2019",
        }
    }

    /// Where a player finds this kind, and what is not available.
    fn note(self) -> &'static str {
        match self {
            Kind::Event => {
                "myClub online events. Played on PES 2018 to PES 2021 (vs COM); PES 2016 and \
                 PES 2017 are built but not played. Players find them under myClub (PES 2018: \
                 Club House, Match tab; PES 2019 and PES 2020: Match tab, What's On)."
            }
            Kind::League => "PES 2017 has the league main menu only.",
            Kind::Matchday => "PES 2017 has no Matchday.",
            Kind::Competition => {
                "PES 2020 has no online competition. Players find them under Competition > \
                 Online (PES 2018: Competition > Online Competition; PES 2019: Online > What's On)."
            }
        }
    }

    /// The key of this kind's list in [`ScheduleConfig`].
    fn key(self) -> &'static str {
        match self {
            Kind::Event => "events",
            Kind::League => "efootball_league",
            Kind::Matchday => "matchday",
            Kind::Competition => "competitions",
        }
    }

    fn first_id(self) -> i64 {
        if self == Kind::Competition {
            100
        } else {
            1
        }
    }

    fn fields(self) -> &'static [Field] {
        match self {
            Kind::Event => EVENT_FIELDS,
            Kind::League => LEAGUE_FIELDS,
            Kind::Matchday => MATCHDAY_FIELDS,
            Kind::Competition => COMPETITION_FIELDS,
        }
    }
}

#[derive(Clone, Copy)]
enum F {
    Text,
    Area,
    Num,
    OptNum,
    Bool,
    When,
    OptWhen,
    Choice(&'static [&'static str]),
    OptChoice(&'static [&'static str]),
    Ids,
    Windows,
}

struct Field {
    name: &'static str,
    label: &'static str,
    f: F,
}

const fn field(name: &'static str, label: &'static str, f: F) -> Field {
    Field { name, label, f }
}

const EVENT_FIELDS: &[Field] = &[
    field("id", "Id", F::Num),
    field("name", "Name", F::Text),
    field("mode", "Mode", F::Choice(comp::EVENT_MODES)),
    field("kind", "Kind", F::Choice(comp::COMPE_KINDS)),
    field("start", "Starts (UTC)", F::When),
    field("end", "Ends (UTC)", F::When),
    field("entry_type", "Entry rule", F::Choice(comp::ENTRY_TYPES)),
    field("entry_national_id", "Entry: national team id", F::OptNum),
    field("entry_team_id", "Entry: club id", F::OptNum),
    field("entry_player_num", "Entry: players", F::OptNum),
    field("cpu_level", "COM level", F::OptChoice(comp::CPU_LEVELS)),
    field("difficulty", "Difficulty", F::OptChoice(comp::DIFFICULTIES)),
    field("squad_bonus", "Squad bonus", F::Bool),
    field("coop", "Co-op", F::Bool),
    field("locked", "Locked", F::Bool),
    field("clear_match_num", "Matches in a run (0 never ends)", F::Num),
    field("clear_win_point", "League points to clear", F::Num),
    field("precondition", "Event to clear first (id)", F::OptNum),
    field("ball_id", "Ball id", F::OptNum),
    field("invite", "Invited player ids (empty is open)", F::Ids),
    field(
        "windows",
        "Matchmaking windows, one per line: days HH:MM minutes (days: daily, weekdays, weekend, or mon,tue,...)",
        F::Windows,
    ),
];

const LEAGUE_FIELDS: &[Field] = &[
    field("id", "Id", F::Num),
    field("name", "Name", F::Text),
    field(
        "match_type",
        "Match type",
        F::Choice(comp::LEAGUE_MATCH_TYPES),
    ),
    field("myclub", "Played with myClub squads", F::Bool),
    field("start", "Starts (UTC)", F::When),
    field("end", "Ends (UTC)", F::When),
    field("entry_until", "Entry closes (UTC)", F::OptWhen),
    field("matches_until", "Last counting match (UTC)", F::OptWhen),
    field("entry_user_max", "Most entrants", F::OptNum),
    field("overview", "Overview shown in the client", F::Area),
    field("reward_info", "Rewards shown in the client", F::Area),
    field("team_ids", "Team ids", F::Ids),
    field("regulation_match_num", "Matches required", F::OptNum),
    field("ball_id", "Ball id", F::OptNum),
];

const MATCHDAY_FIELDS: &[Field] = &[
    field("id", "Id", F::Num),
    field("name", "Name", F::Text),
    field(
        "match_type",
        "Match type",
        F::Choice(comp::MATCHDAY_MATCH_TYPES),
    ),
    field("squad_type", "Squad", F::Choice(comp::MATCHDAY_SQUAD_TYPES)),
    field(
        "group_type",
        "Group type",
        F::Choice(comp::MATCHDAY_GROUP_TYPES),
    ),
    field(
        "rating_rank",
        "Rating rank",
        F::Choice(comp::MATCHDAY_RATING_RANKS),
    ),
    field("start", "Starts (UTC)", F::When),
    field("entry_until", "Side choice closes (UTC)", F::OptWhen),
    field("group_matches_until", "Group stage ends (UTC)", F::When),
    field("end", "Ends (UTC)", F::When),
    field("entry_user_max", "Most entrants", F::OptNum),
    field("group_a.name", "Side A name", F::Text),
    field("group_a.description", "Side A description", F::Area),
    field("group_a.team_ids", "Side A team ids", F::Ids),
    field("group_b.name", "Side B name", F::Text),
    field("group_b.description", "Side B description", F::Area),
    field("group_b.team_ids", "Side B team ids", F::Ids),
    field("ball_id", "Ball id", F::OptNum),
];

const COMPETITION_FIELDS: &[Field] = &[
    field("id", "Id (100 or more)", F::Num),
    field("name", "Name", F::Text),
    field("capacity", "Places (2, 4, 8 or 16)", F::Num),
    field("start", "Entry opens (UTC)", F::When),
    field("end", "Ends (UTC)", F::When),
];

fn get_path<'a>(v: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(v, |v, p| v.get(p))
}

fn set_path(v: &mut Value, path: &str, value: Value) {
    let mut cur = v;
    let mut parts = path.split('.').peekable();
    while let Some(p) = parts.next() {
        if !cur.is_object() {
            *cur = json!({});
        }
        let obj = cur.as_object_mut().expect("made an object above");
        if parts.peek().is_none() {
            obj.insert(p.to_string(), value);
            return;
        }
        cur = obj.entry(p.to_string()).or_insert_with(|| json!({}));
    }
}

fn when_text(v: &Value) -> String {
    match v {
        Value::Number(n) => n
            .as_i64()
            .map(|s| crate::web::utc_time(s).replace(" UTC", ""))
            .unwrap_or_default(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

fn days_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(","),
        _ => "daily".into(),
    }
}

/// One field's value as the form shows it.
fn show(f: &Field, v: Option<&Value>) -> String {
    let null = Value::Null;
    let v = v.unwrap_or(&null);
    match f.f {
        F::Text | F::Area | F::Choice(_) | F::OptChoice(_) => {
            v.as_str().unwrap_or_default().to_string()
        }
        F::Num | F::OptNum => v.as_i64().map(|n| n.to_string()).unwrap_or_default(),
        F::Bool => if v.as_bool().unwrap_or(false) {
            "on"
        } else {
            ""
        }
        .to_string(),
        F::When | F::OptWhen => when_text(v),
        F::Ids => v
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_i64)
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default(),
        F::Windows => v
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|w| {
                        format!(
                            "{} {} {}",
                            days_text(w.get("days").unwrap_or(&null)),
                            w.get("start").and_then(Value::as_str).unwrap_or("00:00"),
                            w.get("minutes").and_then(Value::as_i64).unwrap_or(0)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default(),
    }
}

/// The form values of an item.
fn values_of(kind: Kind, item: &Value) -> HashMap<String, String> {
    kind.fields()
        .iter()
        .map(|f| (f.name.to_string(), show(f, get_path(item, f.name))))
        .collect()
}

/// Put one posted value into `item`, or say what is wrong with it.
fn read_field(f: &Field, text: &str, item: &mut Value) -> Result<(), String> {
    let text = text.trim();
    let bad = |what: &str| format!("{}: {what}", f.label.split(',').next().unwrap_or(f.label));
    let value = match f.f {
        F::Text | F::Area | F::Choice(_) => Value::String(text.to_string()),
        F::OptChoice(_) => {
            if text.is_empty() {
                Value::Null
            } else {
                Value::String(text.to_string())
            }
        }
        F::Num => json!(text.parse::<i64>().map_err(|_| bad("a whole number"))?),
        F::OptNum => {
            if text.is_empty() {
                Value::Null
            } else {
                json!(text.parse::<i64>().map_err(|_| bad("a whole number"))?)
            }
        }
        F::Bool => Value::Bool(!text.is_empty()),
        F::When | F::OptWhen => {
            if text.is_empty() {
                if matches!(f.f, F::OptWhen) {
                    Value::Null
                } else {
                    return Err(bad("a UTC date and time, like 2026-10-01 18:00"));
                }
            } else {
                match text.parse::<i64>() {
                    Ok(n) => json!(n),
                    Err(_) => {
                        if pes_era_keyvalue::moment::parse_utc(text).is_none() {
                            return Err(bad("a UTC date and time, like 2026-10-01 18:00"));
                        }
                        Value::String(text.to_string())
                    }
                }
            }
        }
        F::Ids => {
            let ids: Result<Vec<i64>, _> = text
                .split([',', ' ', '\n'])
                .filter(|p| !p.is_empty())
                .map(str::parse::<i64>)
                .collect();
            json!(ids.map_err(|_| bad("whole numbers separated by commas"))?)
        }
        F::Windows => {
            let mut windows = Vec::new();
            for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
                let parts: Vec<&str> = line.split_whitespace().collect();
                let [days, start, minutes] = parts[..] else {
                    return Err(bad("each line is: days HH:MM minutes"));
                };
                let minutes: u32 = minutes
                    .parse()
                    .map_err(|_| bad("minutes must be a whole number"))?;
                let days = if days.contains(',') {
                    json!(days.split(',').collect::<Vec<_>>())
                } else {
                    json!(days)
                };
                windows.push(json!({"days": days, "start": start, "minutes": minutes}));
            }
            Value::Array(windows)
        }
    };
    set_path(item, f.name, value);
    Ok(())
}

fn iso_input(text: &str) -> String {
    esc(text)
}

fn input(f: &Field, value: &str, locked: bool) -> String {
    let name = f.name;
    let ro = if locked { " readonly" } else { "" };
    let control = match f.f {
        F::Text | F::When | F::OptWhen => {
            format!(
                "<input type=\"text\" name=\"{name}\" value=\"{}\"{ro}>",
                iso_input(value)
            )
        }
        F::Num | F::OptNum => format!(
            "<input type=\"text\" inputmode=\"numeric\" name=\"{name}\" value=\"{}\"{ro}>",
            esc(value)
        ),
        F::Bool => format!(
            "<input type=\"checkbox\" name=\"{name}\" value=\"on\"{}>",
            if value.is_empty() { "" } else { " checked" }
        ),
        F::Area => format!(
            "<textarea name=\"{name}\" rows=\"3\">{}</textarea>",
            esc(value)
        ),
        F::Windows => format!(
            "<textarea name=\"{name}\" rows=\"3\">{}</textarea>",
            esc(value)
        ),
        F::Ids => format!(
            "<input type=\"text\" name=\"{name}\" value=\"{}\">",
            esc(value)
        ),
        F::Choice(options) | F::OptChoice(options) => {
            let mut s = format!("<select name=\"{name}\"><option value=\"\"></option>");
            for o in options {
                s += &format!(
                    "<option value=\"{o}\"{}>{o}</option>",
                    if *o == value { " selected" } else { "" }
                );
            }
            s + "</select>"
        }
    };
    format!("<label>{} {control}</label>", esc(f.label))
}

/// The list value of one kind in a set.
fn list_of(set: &mut Value, kind: Kind) -> &mut Vec<Value> {
    let obj = set.as_object_mut().expect("a set is an object");
    obj.entry(kind.key())
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .expect("a list")
}

fn id_of(v: &Value) -> Option<i64> {
    v.get("id").and_then(Value::as_i64)
}

fn set_value(set: &ScheduleConfig) -> Value {
    serde_json::to_value(set).expect("a set serializes")
}

/// The item of `kind` with `id`, as TOML.
fn toml_of(item: &Value) -> String {
    toml::to_string(&without_nulls(item)).unwrap_or_default()
}

/// TOML has no null: an unset optional field is simply absent.
fn without_nulls(v: &Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), without_nulls(v)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(without_nulls).collect()),
        other => other.clone(),
    }
}

impl WebApp {
    /// Whether any player has a stored record under `id` for this kind. A
    /// record is keyed by the id alone, so deleting an item leaves them, and
    /// an item created later under the same id would show and extend them.
    /// CHOSEN: refuse the reuse, since archiving would need a second key
    /// space every reader knows about. Cups keep their entrants in the
    /// World, not in these records, and are not checked here.
    fn has_records(&self, kind: Kind, id: i64) -> bool {
        let Some(view) = &self.tournaments else {
            return false;
        };
        let keys = match kind {
            Kind::Event => vec![comp::event_rating_key(id), comp::event_progress_key(id)],
            Kind::League => vec![comp::league_standing_key(id)],
            Kind::Matchday => vec![comp::matchday_entry_key(id)],
            Kind::Competition => return false,
        };
        keys.iter().any(|k| !view.settings.every(k).is_empty())
    }

    fn schedule_forms(&self, session: &Session, flash: &str) -> String {
        let Some(admin) = &self.schedule_admin else {
            return String::new();
        };
        let set = admin.current();
        let csrf = csrf_field(session);
        let value = set_value(&set);
        let mut out = String::new();
        if !flash.is_empty() {
            out += &format!("<p class=\"flash\">{}</p>", esc(flash));
        }
        for kind in Kind::ALL {
            let items = value
                .get(kind.key())
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let rows: String = items
                .iter()
                .map(|it| {
                    let id = id_of(it).unwrap_or(0);
                    format!(
                        "<tr><td>{id}</td><td>{}</td><td>{} to {}</td>\
                         <td><a class=\"btn\" href=\"/admin/events/edit?item={slug}&id={id}\">Edit</a> \
                         <form method=\"post\" action=\"/admin/events/delete\" style=\"display:inline\" \
                         onsubmit=\"return confirm('Delete this?')\">{csrf}\
                         <input type=\"hidden\" name=\"item\" value=\"{slug}\">\
                         <input type=\"hidden\" name=\"id\" value=\"{id}\">\
                         <button type=\"submit\" class=\" btn-danger\">Delete</button></form></td></tr>",
                        esc(it.get("name").and_then(Value::as_str).unwrap_or("")),
                        esc(&when_text(it.get("start").unwrap_or(&Value::Null))),
                        esc(&when_text(it.get("end").unwrap_or(&Value::Null))),
                        slug = kind.slug(),
                    )
                })
                .collect();
            out += &format!(
                "<div class=\"card\"><h2>{}</h2>{}<p class=\"muted\">{}</p><table><tr><th>Id</th><th>Name</th><th>Runs</th><th></th></tr>{rows}</table>\
                 <p><a class=\"btn\" href=\"/admin/events/edit?item={}\">New</a></p></div>",
                esc(kind.label()),
                crate::web::ui::games_line(kind.games()),
                esc(kind.note()),
                kind.slug(),
            );
        }
        out
    }

    /// `GET /admin/events`.
    pub(crate) fn admin_events_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let flash = match form_fields(query).get("done").map(String::as_str) {
            Some("create") => "Saved.",
            Some("edit") => "Changes saved.",
            Some("delete") => "Deleted.",
            _ => "",
        };
        let now = self.now();
        let status = match &self.tournaments {
            Some(view) => crate::web_events::admin_body(view, now),
            None => String::new(),
        };
        let body = format!(
            "{}{status}<p class=\"muted\">Changes take effect at once and are kept in the database. \
             The configuration file is only the starting set.</p>",
            self.schedule_forms(session, flash)
        );
        HttpResponse::html(200, page("Events", session, None, &body))
    }

    #[allow(clippy::too_many_arguments)]
    fn event_form(
        &self,
        session: &Session,
        kind: Kind,
        original: Option<i64>,
        values: &HashMap<String, String>,
        advanced: &str,
        error: Option<&str>,
        status: u16,
    ) -> HttpResponse {
        let csrf = csrf_field(session);
        let fields: String = kind
            .fields()
            .iter()
            .map(|f| {
                let v = values.get(f.name).map(String::as_str).unwrap_or_default();
                input(f, v, false)
            })
            .collect();
        let error = error
            .map(|e| format!("<p class=\"flash\">{}</p>", esc(e)))
            .unwrap_or_default();
        let orig = original.map(|o| o.to_string()).unwrap_or_default();
        let heading = if original.is_some() { "Edit" } else { "New" };
        let body = format!(
            "{error}<div class=\"card\"><h2>{heading} - {}</h2>{}<p class=\"muted\">{}</p>\
             <form method=\"post\" action=\"/admin/events/save\">{csrf}\
             <input type=\"hidden\" name=\"item\" value=\"{}\">\
             <input type=\"hidden\" name=\"original\" value=\"{orig}\">\
             {fields}\
             <details><summary>Advanced: the whole item as TOML</summary>\
             <p class=\"muted\">If you change this box, it replaces the item and the fields above are ignored.</p>\
             <input type=\"hidden\" name=\"advanced_was\" value=\"{adv}\">\
             <textarea name=\"advanced\" rows=\"14\">{adv}</textarea></details>\
             <button type=\"submit\">Save</button></form>\
             <p><a href=\"/admin/events\">Back</a></p></div>",
            esc(kind.label()),
            crate::web::ui::games_line(kind.games()),
            esc(kind.note()),
            kind.slug(),
            adv = esc(advanced),
        );
        HttpResponse::html(status, page("Events", session, None, &body))
    }

    /// `GET /admin/events/edit?item=..&id=..` (no id is a new item).
    pub(crate) fn admin_event_edit_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let Some(admin) = &self.schedule_admin else {
            return HttpResponse::text(404, "Not found\n");
        };
        let q = form_fields(query);
        let Some(kind) = q.get("item").and_then(|k| Kind::from_slug(k)) else {
            return HttpResponse::text(404, "Not found\n");
        };
        let mut set = set_value(&admin.current());
        let id = q.get("id").and_then(|i| i.parse::<i64>().ok());
        let item = match id {
            Some(id) => match list_of(&mut set, kind)
                .iter()
                .find(|v| id_of(v) == Some(id))
            {
                Some(item) => item.clone(),
                None => return HttpResponse::text(404, "No such item\n"),
            },
            None => {
                let next = list_of(&mut set, kind)
                    .iter()
                    .filter_map(id_of)
                    .max()
                    .map_or(kind.first_id(), |m| (m + 1).max(kind.first_id()));
                let mut item = match kind {
                    Kind::Event => json!({"mode": "EVENT", "kind": "ONEMATCH"}),
                    Kind::League => json!({"match_type": comp::LEAGUE_MATCH_TYPES[0]}),
                    Kind::Competition => json!({"capacity": 8}),
                    Kind::Matchday => json!({}),
                };
                item["id"] = json!(next);
                item
            }
        };
        let values = values_of(kind, &item);
        self.event_form(session, kind, id, &values, &toml_of(&item), None, 200)
    }

    /// `POST /admin/events/save`: create when `original` is empty, else edit.
    pub(crate) fn admin_event_save(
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
        let (Some(admin), Some(events)) = (&self.schedule_admin, &self.events) else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let Some(kind) = fields.get("item").and_then(|k| Kind::from_slug(k)) else {
            return HttpResponse::text(404, "Not found\n");
        };
        let original = fields.get("original").and_then(|o| o.parse::<i64>().ok());
        let advanced = fields
            .get("advanced")
            .map(String::as_str)
            .unwrap_or_default();
        let advanced_was = fields
            .get("advanced_was")
            .map(String::as_str)
            .unwrap_or_default();
        let posted: HashMap<String, String> = fields
            .iter()
            .filter(|(k, _)| kind.fields().iter().any(|f| f.name == k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let fail =
            |msg: &str| self.event_form(session, kind, original, &posted, advanced, Some(msg), 400);

        let mut set = set_value(&admin.current());
        let existing = original.and_then(|id| {
            list_of(&mut set, kind)
                .iter()
                .find(|v| id_of(v) == Some(id))
                .cloned()
        });
        if original.is_some() && existing.is_none() {
            return HttpResponse::text(404, "No such item\n");
        }
        let mut item = existing.clone().unwrap_or_else(|| json!({}));
        if advanced.trim() != advanced_was.trim() {
            match toml::from_str::<Value>(advanced) {
                Ok(v) => item = v,
                Err(e) => return fail(&format!("The TOML did not parse: {e}")),
            }
        } else {
            for f in kind.fields() {
                // An unchecked box is absent from a form post.
                let text = posted.get(f.name).map(String::as_str).unwrap_or_default();
                if let Err(e) = read_field(f, text, &mut item) {
                    return fail(&e);
                }
            }
        }
        let Some(id) = id_of(&item) else {
            return fail("Id: a whole number");
        };
        let list = list_of(&mut set, kind);
        if original != Some(id) && list.iter().any(|v| id_of(v) == Some(id)) {
            return fail("That id is already used");
        }
        if original != Some(id) && self.has_records(kind, id) {
            return fail(
                "That id has stored player records from an earlier item. Use another id, \
                 so the new one does not inherit them",
            );
        }
        match original {
            Some(o) => {
                if let Some(slot) = list.iter_mut().find(|v| id_of(v) == Some(o)) {
                    *slot = item;
                }
            }
            None => list.push(item),
        }
        let new: ScheduleConfig = match serde_json::from_value(set) {
            Ok(n) => n,
            Err(e) => return fail(&format!("Not accepted: {e}")),
        };
        let stored = match admin.apply(new) {
            Ok(json) => json,
            Err(e) => return fail(&e),
        };
        let _ = events.try_send(vec![Event::SettingSaved {
            key: SETTING_KEY.into(),
            value: stored,
        }]);
        let (action, done) = if original.is_some() {
            ("event-edit", "edit")
        } else {
            ("event-create", "create")
        };
        self.audit(session, action, &format!("{} {id}", kind.slug()), "");
        HttpResponse::redirect(&format!("/admin/events?done={done}"))
    }

    /// `POST /admin/events/delete`.
    pub(crate) fn admin_event_delete(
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
        let (Some(admin), Some(events)) = (&self.schedule_admin, &self.events) else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let (Some(kind), Some(id)) = (
            fields.get("item").and_then(|k| Kind::from_slug(k)),
            fields.get("id").and_then(|i| i.parse::<i64>().ok()),
        ) else {
            return HttpResponse::text(404, "Not found\n");
        };
        let mut set = set_value(&admin.current());
        let list = list_of(&mut set, kind);
        let before = list.len();
        list.retain(|v| id_of(v) != Some(id));
        if list.len() == before {
            return HttpResponse::text(404, "No such item\n");
        }
        let new: ScheduleConfig = match serde_json::from_value(set) {
            Ok(n) => n,
            Err(e) => return HttpResponse::text(400, format!("Not accepted: {e}\n")),
        };
        let stored = match admin.apply(new) {
            Ok(json) => json,
            Err(e) => return HttpResponse::text(400, format!("{e}\n")),
        };
        let _ = events.try_send(vec![Event::SettingSaved {
            key: SETTING_KEY.into(),
            value: stored,
        }]);
        self.audit(
            session,
            "event-delete",
            &format!("{} {id}", kind.slug()),
            "",
        );
        HttpResponse::redirect("/admin/events?done=delete")
    }
}
