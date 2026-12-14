//! `/admin/myclub`: the PES 2021 myClub catalogue's runtime tuning.
//!
//! The catalogue is built at start-up from `[myclub]` and the game database.
//! This page sets the few values that can change under a running server (see
//! `pes_era_keyvalue::pes2021_myclub_tuning`): an agent's prices, cards per
//! use, uses per player, draw rates and opening window, and the same for the
//! eFootball point store's products. A form shows the values in force, and a
//! field left at the configured value is stored as no change, so clearing a
//! tuning returns the configuration's own. The set is kept as the `myclub_tuning`
//! server setting and put back at the next start.
//!
//! The PES 2015 to PES 2020 card agents have the same overlay
//! (`pes_era_keyvalue::pes2017_myclub_tuning`): per title, an agent's GP price,
//! players per use, opening window and Off. They are kept as the
//! `card_agent_tuning` server setting. Their draw weights are not tunable: those
//! titles' draw is uniform and every card has the lowest rarity.
//!
//! What is not here, and why: players, managers, pools, presents and
//! achievements. They are built from the game database, and changing them
//! under a running server needs the catalogue rebuilt, which is a restart with
//! an edited `[myclub]`.

use std::collections::HashMap;

use pes_era_keyvalue::pes2021_myclub_config::Rates;
use pes_era_keyvalue::pes2021_myclub_tuning::{Tuning, Window, SETTING_KEY};
use pes_service_gate::http::HttpResponse;
use pes_world::command::Event;

use crate::web::{csrf_field, esc, form_fields, page, utc_time, Session, WebApp};

/// What the page says it applies to: the PES 2021 economy and the card
/// agents of PES 2015 to PES 2020 (`docs/admin.md`, "myClub tuning").
const GAMES: &str =
    "PES 2015 to PES 2021 (PES 2021 agents and store, PES 2015 to PES 2020 card agents)";

/// What the configuration says about an agent, to tell a changed field from
/// an unchanged one.
struct AgentBase {
    gp: i64,
    coins: i64,
    draws: i64,
    limit: i64,
    opens: Option<i64>,
    closes: Option<i64>,
    rates: Rates,
}

struct ProductBase {
    price: i64,
    limit: i64,
    opens: Option<i64>,
    closes: Option<i64>,
}

fn when(v: Option<i64>) -> String {
    v.filter(|s| *s != i64::MIN)
        .map(|s| utc_time(s).replace(" UTC", ""))
        .unwrap_or_default()
}

fn number(f: &HashMap<String, String>, key: &str) -> Result<i64, String> {
    f.get(key)
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{key}: a number"))?
        .parse::<i64>()
        .map_err(|_| format!("{key}: a whole number"))
}

fn moment(f: &HashMap<String, String>, key: &str) -> Result<Option<i64>, String> {
    match f.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(text) => pes_era_keyvalue::moment::parse_utc(text)
            .map(Some)
            .ok_or_else(|| format!("{key}: a UTC date like 2026-10-01 18:00")),
    }
}

/// The window a form describes, or `None` when it is the configured one.
fn window(
    f: &HashMap<String, String>,
    base: (Option<i64>, Option<i64>),
) -> Result<Option<Window>, String> {
    let now = (moment(f, "opens")?, moment(f, "closes")?);
    Ok((now != base).then_some(Window {
        opens: now.0,
        closes: now.1,
    }))
}

fn agent_tuning(base: &AgentBase, f: &HashMap<String, String>) -> Result<Tuning, String> {
    let (gp, coins) = (number(f, "gp")?, number(f, "coins")?);
    let (draws, limit) = (number(f, "draws")?, number(f, "limit")?);
    let rates = Rates {
        white: number(f, "rate_white")?,
        bronze: number(f, "rate_bronze")?,
        silver: number(f, "rate_silver")?,
        gold: number(f, "rate_gold")?,
        black: number(f, "rate_black")?,
    };
    Ok(Tuning {
        gp: (gp != base.gp).then_some(gp),
        coins: (coins != base.coins).then_some(coins),
        draws: (draws != base.draws).then_some(draws),
        limit: (limit != base.limit).then_some(limit),
        rates: (rates != base.rates).then_some(rates),
        window: window(f, (base.opens, base.closes))?,
        off: f.get("off").is_some_and(|v| v == "1"),
        ..Tuning::default()
    })
}

fn product_tuning(base: &ProductBase, f: &HashMap<String, String>) -> Result<Tuning, String> {
    let (price, limit) = (number(f, "price")?, number(f, "limit")?);
    Ok(Tuning {
        price: (price != base.price).then_some(price),
        limit: (limit != base.limit).then_some(limit),
        window: window(f, (base.opens, base.closes))?,
        off: f.get("off").is_some_and(|v| v == "1"),
        ..Tuning::default()
    })
}

/// The product a "Define a product" form describes. The catalogue checks it
/// against the database when the set is applied.
fn defined_product(
    f: &HashMap<String, String>,
) -> Result<pes_era_keyvalue::pes2021_myclub_config::ProductConfig, String> {
    use pes_era_keyvalue::pes2021_myclub_config::{PresentConfig, ProductConfig};
    let text = |key: &str| f.get(key).map(|v| v.trim().to_string()).unwrap_or_default();
    let present_type = text("present_type");
    let mut present = PresentConfig {
        present_type: present_type.clone(),
        ..Default::default()
    };
    if present_type == "ITEM" {
        present.item_type = text("item_type");
        present.count = number(f, "count")?;
    } else {
        present.entity_id = number(f, "entity_id")?;
        present.level = number(f, "level")?;
    }
    let name = text("name");
    if name.is_empty() {
        return Err("name: a name".into());
    }
    Ok(ProductConfig {
        product_id: number(f, "id")?,
        title: name.clone(),
        name,
        body: String::new(),
        price: number(f, "price")?,
        present,
        limit: number(f, "limit")?,
        opens: moment(f, "opens")?.map(pes_era_keyvalue::moment::Moment),
        closes: moment(f, "closes")?.map(pes_era_keyvalue::moment::Moment),
    })
}

fn card_tuning(
    base: &pes_era_keyvalue::pes2021_myclub_config::CardAgent,
    f: &HashMap<String, String>,
) -> Result<pes_era_keyvalue::pes2017_myclub_tuning::CardAgentTuning, String> {
    let (gp, draws) = (number(f, "gp")?, number(f, "draws")?);
    Ok(pes_era_keyvalue::pes2017_myclub_tuning::CardAgentTuning {
        gp: (gp != base.gp).then_some(gp),
        draws: (draws != base.draws).then_some(draws),
        window: window(f, (None, None))?,
        off: f.get("off").is_some_and(|v| v == "1"),
    })
}

/// Put back the card agent tunings a previous process kept. A title that has
/// no card source now, or a set its agents no longer fit, is skipped with a
/// warning and keeps the configured values.
pub fn restore_card_agents(cards: &crate::myclub::CardCatalogues, stored: &str) {
    let sets = match pes_era_keyvalue::pes2017_myclub_tuning::from_json(stored) {
        Ok(sets) => sets,
        Err(e) => {
            tracing::warn!(error = %e, "the stored card agent tuning does not parse; using the configured values");
            return;
        }
    };
    for (title, set) in sets {
        let source = pes_proto::Title::from_str(&title).and_then(|t| cards.get(&t));
        match source {
            Some(source) => {
                if let Err(e) = source.tuning().replace(set) {
                    tracing::warn!(%title, error = %e, "the stored card agent tuning does not fit; using the configured values");
                }
            }
            None => {
                tracing::warn!(%title, "the stored card agent tuning is for a title with no card source; ignored")
            }
        }
    }
}

fn num_input(name: &str, label: &str, value: i64) -> String {
    format!(
        "<label>{label} <input type=\"number\" name=\"{name}\" value=\"{value}\" \
         style=\"width:7em\"></label> "
    )
}

fn text_input(name: &str, label: &str) -> String {
    format!("<label>{label} <input name=\"{name}\" value=\"\" size=\"14\"></label> ")
}

fn when_input(name: &str, label: &str, value: Option<i64>) -> String {
    format!(
        "<label>{label} <input type=\"text\" name=\"{name}\" value=\"{}\" \
         placeholder=\"2026-10-01 18:00\" style=\"width:11em\"></label> ",
        esc(&when(value))
    )
}

impl WebApp {
    /// The economy the panel tunes, when `[myclub]` builds one.
    fn tunable(&self) -> Option<&pes_era_keyvalue::pes2021_myclub_book::SharedEconomy> {
        self.clubs.as_ref()?.names.economy()
    }

    /// `GET /admin/myclub`.
    pub(crate) fn admin_myclub_page(&self, session: &Session, query: &str) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let econ = self.tunable();
        let card_html = self.card_agents_html(session);
        if econ.is_none() && card_html.is_empty() {
            return HttpResponse::html(
                200,
                page(
                    "myClub",
                    session,
                    None,
                    &format!(
                        "{}<div class=\"card\"><p class=\"muted\">No myClub economy is enabled (\
                         <code>[myclub] enabled</code>, or a <code>pesNNNN_game_dir</code> or <code>pesNNNN_pesdb_dir</code> for \
                         PES 2015 to PES 2020).</p></div>",
                        crate::web::ui::games_line(GAMES)
                    ),
                ),
            );
        }
        let notice = match form_fields(query).get("done").map(String::as_str) {
            Some("save") => "<p class=\"flash\">Saved.</p>",
            Some("clear") => "<p class=\"flash\">Back to the configured values.</p>",
            _ => "",
        };
        let economy_html = econ
            .map(|econ| self.economy_html(session, econ))
            .unwrap_or_default();
        HttpResponse::html(
            200,
            page(
                "myClub",
                session,
                None,
                &format!(
                    "{}{notice}{economy_html}{card_html}",
                    crate::web::ui::games_line(GAMES)
                ),
            ),
        )
    }

    /// The PES 2021 agents and store products.
    fn economy_html(
        &self,
        session: &Session,
        econ: &pes_era_keyvalue::pes2021_myclub_book::SharedEconomy,
    ) -> String {
        let csrf = csrf_field(session);
        let set = econ.tuning();
        let cat = &econ.catalogue;
        let mut agents = String::new();
        for base in &cat.agents {
            let configured = cat.config.agents.iter().find(|a| a.id == base.id);
            let tuned = set.agents.get(&base.id);
            let t = tuned.cloned().unwrap_or_default();
            let rates = t.rates.or(configured.map(|a| a.rates)).unwrap_or_default();
            let win = t
                .window
                .map_or((base.opens, base.closes), |w| (w.opens, w.closes));
            let state = match (&tuned, t.off) {
                (Some(_), true) => "Off",
                (Some(_), false) => "Tuned",
                _ => "Configured",
            };
            agents += &format!(
                "<tr><td>{id}</td><td>{name}</td><td>{kind}</td><td>{state}</td><td>\
                 <form method=\"post\" action=\"/admin/myclub/agent\" class=\"tuning\">{csrf}\
                 <input type=\"hidden\" name=\"id\" value=\"{id}\">{gp}{coins}{draws}{limit}\
                 {white}{bronze}{silver}{gold}{black}{opens}{closes}\
                 <label><input type=\"checkbox\" name=\"off\" value=\"1\"{off}> Off</label> \
                 <button type=\"submit\" name=\"action\" value=\"save\">Save</button> \
                 <button type=\"submit\" name=\"action\" value=\"clear\">Clear</button></form></td></tr>",
                id = base.id,
                name = esc(&base.name),
                kind = esc(&base.kind),
                gp = num_input("gp", "GP", t.gp.unwrap_or(configured.map_or(base.gp, |a| a.gp))),
                coins = num_input("coins", "Coins", t.coins.unwrap_or(configured.map_or(base.coins, |a| a.coins))),
                draws = num_input("draws", "Draws", t.draws.unwrap_or(configured.map_or(base.draws, |a| a.draws))),
                limit = num_input("limit", "Limit", t.limit.unwrap_or(configured.map_or(base.limit, |a| a.limit.max(0)))),
                white = num_input("rate_white", "White", rates.white),
                bronze = num_input("rate_bronze", "Bronze", rates.bronze),
                silver = num_input("rate_silver", "Silver", rates.silver),
                gold = num_input("rate_gold", "Gold", rates.gold),
                black = num_input("rate_black", "Black", rates.black),
                opens = when_input("opens", "Opens (UTC)", win.0),
                closes = when_input("closes", "Closes (UTC)", win.1),
                off = if t.off { " checked" } else { "" },
            );
        }
        if agents.is_empty() {
            agents = "<tr><td colspan=\"5\">No agents configured.</td></tr>".into();
        }
        let mut products = String::new();
        for base in &cat.config.store {
            let tuned = set.products.get(&base.product_id);
            let t = tuned.cloned().unwrap_or_default();
            let win = t
                .window
                .map_or((base.opens.map(|m| m.0), base.closes.map(|m| m.0)), |w| {
                    (w.opens, w.closes)
                });
            let state = match (&tuned, t.off) {
                (Some(_), true) => "Off",
                (Some(_), false) => "Tuned",
                _ => "Configured",
            };
            products += &format!(
                "<tr><td>{id}</td><td>{name}</td><td>{state}</td><td>\
                 <form method=\"post\" action=\"/admin/myclub/product\" class=\"tuning\">{csrf}\
                 <input type=\"hidden\" name=\"id\" value=\"{id}\">{price}{limit}{opens}{closes}\
                 <label><input type=\"checkbox\" name=\"off\" value=\"1\"{off}> Off</label> \
                 <button type=\"submit\" name=\"action\" value=\"save\">Save</button> \
                 <button type=\"submit\" name=\"action\" value=\"clear\">Clear</button></form></td></tr>",
                id = base.product_id,
                name = esc(&base.name),
                price = num_input("price", "eFootball points", t.price.unwrap_or(base.price)),
                limit = num_input("limit", "Limit", t.limit.unwrap_or(base.limit.max(0))),
                opens = when_input("opens", "Opens (UTC)", win.0),
                closes = when_input("closes", "Closes (UTC)", win.1),
                off = if t.off { " checked" } else { "" },
            );
        }
        for base in set.defined.values() {
            let tuned = set.products.get(&base.product_id);
            let t = tuned.cloned().unwrap_or_default();
            let win = t
                .window
                .map_or((base.opens.map(|m| m.0), base.closes.map(|m| m.0)), |w| {
                    (w.opens, w.closes)
                });
            let state = if t.off { "Defined, off" } else { "Defined" };
            products += &format!(
                "<tr><td>{id}</td><td>{name}</td><td>{state}</td><td>\
                 <form method=\"post\" action=\"/admin/myclub/product\" class=\"tuning\">{csrf}\
                 <input type=\"hidden\" name=\"id\" value=\"{id}\">{price}{limit}{opens}{closes}\
                 <label><input type=\"checkbox\" name=\"off\" value=\"1\"{off}> Off</label> \
                 <button type=\"submit\" name=\"action\" value=\"save\">Save</button></form>\
                 <form method=\"post\" action=\"/admin/myclub/new-product\" class=\"tuning\">{csrf}\
                 <input type=\"hidden\" name=\"id\" value=\"{id}\">\
                 <button type=\"submit\" name=\"action\" value=\"remove\">Remove</button></form></td></tr>",
                id = base.product_id,
                name = esc(&base.name),
                price = num_input("price", "eFootball points", t.price.unwrap_or(base.price)),
                limit = num_input("limit", "Limit", t.limit.unwrap_or(base.limit.max(0))),
                opens = when_input("opens", "Opens (UTC)", win.0),
                closes = when_input("closes", "Closes (UTC)", win.1),
                off = if t.off { " checked" } else { "" },
            );
        }
        if products.is_empty() {
            products = "<tr><td colspan=\"4\">No store products.</td></tr>".into();
        }
        format!(
            "<div class=\"card\"><h2>PES 2021 agents</h2>\
             <p class=\"muted\">Draw weights are relative. A limit of 0 is unlimited. Dates are \
             UTC; a blank end is open. Changes apply to the next request of every client and \
             are kept over a restart. Clear returns the configured values.</p>\
             <table class=\"stack plain\"><tr><th>Id</th><th>Name</th><th>Type</th><th>State</th><th></th></tr>\
             {agents}</table></div>\
             <div class=\"card\"><h2>PES 2021 store products</h2>\
             <table class=\"stack plain\"><tr><th>Id</th><th>Name</th><th>State</th><th></th></tr>{products}</table>\
             <h3>Define a product</h3>\
             <p class=\"muted\">A product is a player, a rental player or an item bought with \
             eFootball points. The first product opens the eFootball point category in the \
             client. The player id is a <code>gameplayer_id</code>; an item takes an item type \
             (for example <code>RECOVERY_ALL</code>) and its count.</p>\
             <form method=\"post\" action=\"/admin/myclub/new-product\">{csrf}\
             <input type=\"hidden\" name=\"action\" value=\"add\">\
             {nid}{nname}{nprice}{nlimit}\
             <label>Type <select name=\"present_type\"><option>PLAYER</option>\
             <option>RENTAL_PLAYER</option><option>ITEM</option></select></label> \
             {nentity}{ncount}{nlevel}{nitem}{nopens}{ncloses}\
             <button type=\"submit\">Add</button></form></div>",
            nid = num_input("id", "Id", 0),
            nname = text_input("name", "Name"),
            nprice = num_input("price", "eFootball points", 0),
            nlimit = num_input("limit", "Limit", 0),
            nentity = num_input("entity_id", "Player id", 0),
            ncount = num_input("count", "Count", 1),
            nlevel = num_input("level", "Level", 1),
            nitem = text_input("item_type", "Item type"),
            nopens = when_input("opens", "Opens (UTC)", None),
            ncloses = when_input("closes", "Closes (UTC)", None),
        )
    }

    /// The PES 2015 to PES 2020 card agents, one table per title with a card
    /// source. Empty when there is none.
    fn card_agents_html(&self, session: &Session) -> String {
        let Some(clubs) = &self.clubs else {
            return String::new();
        };
        let csrf = csrf_field(session);
        let mut out = String::new();
        for (title, tuning) in clubs.names.card_tunings() {
            let set = tuning.set();
            let mut rows = String::new();
            for base in tuning.configured() {
                let tuned = set.get(&base.id);
                let t = tuned.cloned().unwrap_or_default();
                let win = t.window.unwrap_or_default();
                let state = match (tuned, t.off) {
                    (Some(_), true) => "Off",
                    (Some(_), false) => "Tuned",
                    _ => "Configured",
                };
                rows += &format!(
                    "<tr><td>{id}</td><td>{name}</td><td>{state}</td><td>\
                     <form method=\"post\" action=\"/admin/myclub/card-agent\" class=\"tuning\">{csrf}\
                     <input type=\"hidden\" name=\"title\" value=\"{title}\">\
                     <input type=\"hidden\" name=\"id\" value=\"{id}\">{gp}{draws}{opens}{closes}\
                     <label><input type=\"checkbox\" name=\"off\" value=\"1\"{off}> Off</label> \
                     <button type=\"submit\" name=\"action\" value=\"save\">Save</button> \
                     <button type=\"submit\" name=\"action\" value=\"clear\">Clear</button></form></td></tr>",
                    id = base.id,
                    name = esc(&base.name),
                    title = title.as_str(),
                    gp = num_input("gp", "GP", t.gp.unwrap_or(base.gp)),
                    draws = num_input("draws", "Draws", t.draws.unwrap_or(base.draws)),
                    opens = when_input("opens", "Opens (UTC)", win.opens),
                    closes = when_input("closes", "Closes (UTC)", win.closes),
                    off = if t.off { " checked" } else { "" },
                );
            }
            if rows.is_empty() {
                rows = "<tr><td colspan=\"4\">No agents configured.</td></tr>".into();
            }
            out += &format!(
                "<div class=\"card\"><h2>{name} card agents</h2>\
                 <p class=\"muted\">Price in GP, bought (PES 2015 to PES 2018) or paid per use \
                 (PES 2019, PES 2020). Draws apply to PES 2019 and PES 2020; the others draw \
                 one. Off or outside the window takes the agent off the market; a held agent \
                 stays usable. Draw weights are fixed: these titles draw evenly.</p>\
                 <table class=\"stack plain\"><tr><th>Id</th><th>Name</th><th>State</th><th></th></tr>{rows}</table></div>",
                name = esc(crate::web::ui::short_title(title)),
            );
        }
        out
    }

    /// `POST /admin/myclub/card-agent`.
    fn admin_card_agent_post(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let (Some(clubs), Some(events)) = (&self.clubs, &self.events) else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let cards = clubs.names.card_tunings();
        let Some((title, tuning)) = fields
            .get("title")
            .and_then(|t| cards.iter().find(|(c, _)| c.as_str() == t.trim()))
        else {
            return HttpResponse::text(404, "No such title\n");
        };
        let Some(id) = fields.get("id").and_then(|i| i.trim().parse::<i64>().ok()) else {
            return HttpResponse::text(404, "Not found\n");
        };
        let Some(base) = tuning.configured().into_iter().find(|a| a.id == id) else {
            return HttpResponse::text(404, "No such agent\n");
        };
        let clear = fields.get("action").map(String::as_str) == Some("clear");
        let change = if clear {
            None
        } else {
            match card_tuning(&base, fields) {
                Ok(t) => Some(t),
                Err(e) => return HttpResponse::text(400, format!("{e}\n")),
            }
        };
        let mut set = tuning.set();
        let detail = match &change {
            Some(t) => serde_json::to_string(t).unwrap_or_default(),
            None => "cleared".to_string(),
        };
        match change {
            Some(t) => set.insert(id, t),
            None => set.remove(&id),
        };
        if let Err(e) = tuning.replace(set) {
            return HttpResponse::text(400, format!("{e}\n"));
        }
        let stored = pes_era_keyvalue::pes2017_myclub_tuning::to_json(
            &cards
                .iter()
                .map(|(t, c)| (t.as_str().to_string(), c.set()))
                .filter(|(_, s)| !s.is_empty())
                .collect(),
        );
        let _ = events.try_send(vec![Event::SettingSaved {
            key: pes_era_keyvalue::pes2017_myclub_tuning::SETTING_KEY.into(),
            value: stored,
        }]);
        self.audit(
            session,
            "myclub-card-agent",
            &format!("{} agent {id}", title.as_str()),
            &detail,
        );
        HttpResponse::redirect(&format!(
            "/admin/myclub?done={}",
            if clear { "clear" } else { "save" }
        ))
    }

    /// `POST /admin/myclub/new-product`: define a store product, or remove one
    /// that was defined here. A configured product is not touched.
    fn admin_define_product(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        let (Some(econ), Some(events)) = (self.tunable(), &self.events) else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let mut set = econ.tuning();
        let remove = fields.get("action").map(String::as_str) == Some("remove");
        let (id, detail) = if remove {
            let Some(id) = fields.get("id").and_then(|i| i.trim().parse::<i64>().ok()) else {
                return HttpResponse::text(404, "Not found\n");
            };
            if set.defined.remove(&id).is_none() {
                return HttpResponse::text(404, "No such defined product\n");
            }
            (id, "removed".to_string())
        } else {
            let product = match defined_product(fields) {
                Ok(p) => p,
                Err(e) => return HttpResponse::text(400, format!("{e}\n")),
            };
            let id = product.product_id;
            let detail = serde_json::to_string(&product).unwrap_or_default();
            set.defined.insert(id, product);
            (id, detail)
        };
        let stored = match econ.set_tuning(set) {
            Ok(json) => json,
            Err(e) => return HttpResponse::text(400, format!("{e}\n")),
        };
        let _ = events.try_send(vec![Event::SettingSaved {
            key: SETTING_KEY.into(),
            value: stored,
        }]);
        self.audit(session, "myclub-product", &format!("product {id}"), &detail);
        HttpResponse::redirect(&format!(
            "/admin/myclub?done={}",
            if remove { "clear" } else { "save" }
        ))
    }

    /// `POST /admin/myclub/agent` and `/admin/myclub/product`.
    pub(crate) fn admin_myclub_post(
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
        if path == "/admin/myclub/card-agent" {
            return self.admin_card_agent_post(session, fields);
        }
        if path == "/admin/myclub/new-product" {
            return self.admin_define_product(session, fields);
        }
        let (Some(econ), Some(events)) = (self.tunable(), &self.events) else {
            return HttpResponse::text(400, "No database configured\n");
        };
        let product = match path {
            "/admin/myclub/agent" => false,
            "/admin/myclub/product" => true,
            _ => return HttpResponse::text(404, "Not found\n"),
        };
        let Some(id) = fields.get("id").and_then(|i| i.trim().parse::<i64>().ok()) else {
            return HttpResponse::text(404, "Not found\n");
        };
        let clear = fields.get("action").map(String::as_str) == Some("clear");
        let cat = &econ.catalogue;
        let mut set = econ.tuning();
        let kind = if product { "product" } else { "agent" };
        let known = if product {
            cat.config
                .store
                .iter()
                .chain(set.defined.values())
                .any(|p| p.product_id == id)
        } else {
            cat.agents.iter().any(|a| a.id == id)
        };
        if !known {
            return HttpResponse::text(404, format!("No such {kind}\n"));
        }
        let tuning = if clear {
            None
        } else if product {
            // The untuned definition is the base, so a field left at it is not stored.
            let Some(p) = cat
                .config
                .store
                .iter()
                .chain(set.defined.values())
                .find(|p| p.product_id == id)
            else {
                return HttpResponse::text(404, "No such product\n");
            };
            let base = ProductBase {
                price: p.price,
                limit: p.limit.max(0),
                opens: p.opens.map(|m| m.0),
                closes: p.closes.map(|m| m.0),
            };
            match product_tuning(&base, fields) {
                Ok(t) => Some(t),
                Err(e) => return HttpResponse::text(400, format!("{e}\n")),
            }
        } else {
            let (Some(a), Some(c)) = (
                cat.agents.iter().find(|a| a.id == id),
                cat.config.agents.iter().find(|a| a.id == id),
            ) else {
                return HttpResponse::text(404, "No such agent\n");
            };
            let base = AgentBase {
                gp: c.gp,
                coins: c.coins,
                draws: c.draws,
                limit: a.limit,
                opens: a.opens,
                closes: a.closes,
                rates: c.rates,
            };
            match agent_tuning(&base, fields) {
                Ok(t) => Some(t),
                Err(e) => return HttpResponse::text(400, format!("{e}\n")),
            }
        };
        let map = if product {
            &mut set.products
        } else {
            &mut set.agents
        };
        let detail = match &tuning {
            Some(t) => serde_json::to_string(t).unwrap_or_default(),
            None => "cleared".to_string(),
        };
        match tuning {
            Some(t) => map.insert(id, t),
            None => map.remove(&id),
        };
        let stored = match econ.set_tuning(set) {
            Ok(json) => json,
            Err(e) => return HttpResponse::text(400, format!("{e}\n")),
        };
        let _ = events.try_send(vec![Event::SettingSaved {
            key: SETTING_KEY.into(),
            value: stored,
        }]);
        self.audit(
            session,
            if product {
                "myclub-product"
            } else {
                "myclub-agent"
            },
            &format!("{kind} {id}"),
            &detail,
        );
        HttpResponse::redirect(&format!(
            "/admin/myclub?done={}",
            if clear { "clear" } else { "save" }
        ))
    }
}
