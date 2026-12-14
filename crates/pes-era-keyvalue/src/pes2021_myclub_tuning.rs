//! Changes an operator makes to the myClub catalogue while the server runs.
//!
//! The catalogue is built once at start-up from `[myclub]` and the game
//! database and is read-only after that. This layer holds the few values an
//! operator adjusts without a restart, each applied over the catalogue's own
//! when it is read:
//!
//! - an agent's price in GP and coins, cards per use, uses per player, draw
//!   rates by rarity, and when it is open (or off altogether);
//! - an eFootball point store product's price, exchanges per player, and when
//!   it is open (or off).
//!
//! A tuning names its agent or product by id and replaces only the fields it
//! sets; clearing it returns the configured values. Every tuning is checked
//! against what start-up checks (a draw count of 1 to 10, a window that
//! closes after it opens, a rate that leaves a rarity with players to draw)
//! before any of it applies, so a bad set changes nothing. Nothing here is
//! read from a client: these are server policy, **chosen** by the operator.
//!
//! The set is kept as JSON under [`SETTING_KEY`] in the server's settings and
//! put back at the next start ([`Economy::restore_tuning`]).

use std::collections::{BTreeMap, HashMap};
use std::ops::Deref;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::pes2021_myclub_book::Economy;
use crate::pes2021_myclub_catalogue::{Agent, Rarity};
use crate::pes2021_myclub_config::{ProductConfig, Rates};

/// The `server_settings` key the set is kept under.
pub const SETTING_KEY: &str = "myclub_tuning";
/// The most a price may be set to. **Chosen**, well inside `i64` and above any
/// price the economy charges.
pub const MAX_PRICE: i64 = 2_000_000_000;
/// The most uses or exchanges per player. **Chosen**.
pub const MAX_LIMIT: i64 = 100_000;
/// The largest single draw weight. **Chosen**.
pub const MAX_RATE: i64 = 100_000;

/// When something is open: Unix seconds, either end left open with `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Window {
    pub opens: Option<i64>,
    pub closes: Option<i64>,
}

/// The fields set for one agent or product. A field left `None` keeps the
/// configured value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Tuning {
    /// An agent's price in GP.
    pub gp: Option<i64>,
    /// An agent's price in myClub Coins.
    pub coins: Option<i64>,
    /// A product's price in eFootball points.
    pub price: Option<i64>,
    /// Cards one use of an agent draws, 1 to 10.
    pub draws: Option<i64>,
    /// Uses (agent) or exchanges (product) per player; 0 is unlimited.
    pub limit: Option<i64>,
    /// An agent's draw weights by rarity.
    pub rates: Option<Rates>,
    /// Replaces the configured opening and closing time, both ends.
    pub window: Option<Window>,
    /// Not offered at all, whatever the window.
    pub off: bool,
}

impl Tuning {
    pub fn is_empty(&self) -> bool {
        *self == Tuning::default()
    }
}

/// Every tuning, by agent id and by product id.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TuningSet {
    pub agents: BTreeMap<i64, Tuning>,
    pub products: BTreeMap<i64, Tuning>,
    /// Products an operator defines while the server runs, by id. They sit
    /// beside the configured ones and take the same tuning (`products`).
    pub defined: BTreeMap<i64, ProductConfig>,
}

/// The set and what it makes of the catalogue, built together so a reader
/// never sees one without the other.
#[derive(Debug, Default)]
pub struct Live {
    set: TuningSet,
    agents: HashMap<i64, Arc<Agent>>,
    /// The configured and the defined products as they stand, in that order.
    all_products: Vec<ProductConfig>,
}

/// An agent as it stands now: the configured one, or the configured one with
/// a tuning over it.
#[derive(Debug, Clone)]
pub enum AgentRef<'a> {
    Configured(&'a Agent),
    Tuned(Arc<Agent>),
}

impl Deref for AgentRef<'_> {
    type Target = Agent;
    fn deref(&self) -> &Agent {
        match self {
            AgentRef::Configured(a) => a,
            AgentRef::Tuned(a) => a,
        }
    }
}

fn within(what: &str, v: i64, lo: i64, hi: i64) -> Result<i64, String> {
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{what} {v} is not between {lo} and {hi}"))
    }
}

fn weight(rates: &Rates, r: Rarity) -> i64 {
    match r {
        Rarity::White => rates.white,
        Rarity::Bronze => rates.bronze,
        Rarity::Silver => rates.silver,
        Rarity::Gold => rates.gold,
        Rarity::Black => rates.black,
    }
}

fn check_window(w: &Window) -> Result<(), String> {
    match (w.opens, w.closes) {
        (Some(o), Some(c)) if o >= c => Err("it closes before it opens".into()),
        _ => Ok(()),
    }
}

/// `base` with `t` over it.
fn tuned_agent(
    cat: &crate::pes2021_myclub_catalogue::Catalogue,
    base: &Agent,
    t: &Tuning,
) -> Result<Agent, String> {
    let mut a = base.clone();
    if t.price.is_some() {
        return Err("an agent has gp and coins, not a price".into());
    }
    if let Some(v) = t.gp {
        a.gp = within("gp", v, 0, MAX_PRICE)?;
    }
    if let Some(v) = t.coins {
        a.coins = within("coins", v, 0, MAX_PRICE)?;
    }
    if let Some(v) = t.draws {
        a.draws = within("draws", v, 1, 10)?;
    }
    if let Some(v) = t.limit {
        a.limit = within("limit", v, 0, MAX_LIMIT)?;
    }
    if let Some(rates) = &t.rates {
        for r in Rarity::ALL {
            within("a rate", weight(rates, r), 0, MAX_RATE)?;
        }
        let by_rarity: Vec<(Rarity, i64, Vec<i64>)> = Rarity::ALL
            .into_iter()
            .filter_map(|r| {
                let w = weight(rates, r);
                let ids: Vec<i64> = base
                    .pool
                    .iter()
                    .copied()
                    .filter(|id| {
                        cat.players
                            .get(id)
                            .is_some_and(|p| cat.rarity(p.overall) == r)
                    })
                    .collect();
                (w > 0 && !ids.is_empty()).then_some((r, w, ids))
            })
            .collect();
        if by_rarity.is_empty() {
            return Err("no rarity with a positive rate has a player in its pool".into());
        }
        a.by_rarity = by_rarity;
    }
    if let Some(w) = &t.window {
        check_window(w)?;
        a.opens = w.opens;
        a.closes = w.closes;
    }
    if t.off {
        a.closes = Some(i64::MIN);
    }
    Ok(a)
}

/// `base` with `t` over it.
fn tuned_product(base: &ProductConfig, t: &Tuning) -> Result<ProductConfig, String> {
    if t.gp.is_some() || t.coins.is_some() || t.draws.is_some() || t.rates.is_some() {
        return Err("a product has a price and a limit, not agent fields".into());
    }
    let mut p = base.clone();
    if let Some(v) = t.price {
        p.price = within("price", v, 0, MAX_PRICE)?;
    }
    if let Some(v) = t.limit {
        p.limit = within("limit", v, 0, MAX_LIMIT)?;
    }
    if let Some(w) = &t.window {
        check_window(w)?;
        p.opens = w.opens.map(crate::moment::Moment);
        p.closes = w.closes.map(crate::moment::Moment);
    }
    if t.off {
        p.closes = Some(crate::moment::Moment(i64::MIN));
    }
    Ok(p)
}

impl Economy {
    /// The tuning set in force.
    pub fn tuning(&self) -> TuningSet {
        self.live().set.clone()
    }

    /// Check `set` against the catalogue and make it the one in force, or
    /// change nothing. Returns the JSON to keep under [`SETTING_KEY`]. An
    /// empty tuning is dropped.
    pub fn set_tuning(&self, mut set: TuningSet) -> Result<String, String> {
        set.agents.retain(|_, t| !t.is_empty());
        set.products.retain(|_, t| !t.is_empty());
        // A tuning of a product that is no longer defined goes with it.
        set.products.retain(|id, _| {
            self.catalogue
                .config
                .store
                .iter()
                .any(|p| p.product_id == *id)
                || set.defined.contains_key(id)
        });
        let cat = &self.catalogue;
        let mut agents = HashMap::new();
        for (id, t) in &set.agents {
            let base = cat
                .agents
                .iter()
                .find(|a| a.id == *id)
                .ok_or_else(|| format!("agent {id} is not a configured agent"))?;
            let agent = tuned_agent(cat, base, t).map_err(|e| format!("agent {id}: {e}"))?;
            agents.insert(*id, Arc::new(agent));
        }
        for (id, p) in &set.defined {
            if p.product_id != *id {
                return Err(format!("defined product {id} carries id {}", p.product_id));
            }
            if cat.config.store.iter().any(|c| c.product_id == *id) {
                return Err(format!("product {id} is already configured"));
            }
            within("price", p.price, 1, MAX_PRICE).map_err(|e| format!("product {id}: {e}"))?;
            within("limit", p.limit, 0, MAX_LIMIT).map_err(|e| format!("product {id}: {e}"))?;
            crate::pes2021_myclub_catalogue::check_product(
                &format!("defined product {id}"),
                p,
                &cat.players,
                &cat.clubs,
                &cat.coaches,
            )?;
        }
        let mut products = HashMap::new();
        for (id, t) in &set.products {
            let base = cat
                .config
                .store
                .iter()
                .chain(set.defined.values())
                .find(|p| p.product_id == *id)
                .ok_or_else(|| format!("product {id} is not a configured product"))?;
            let product = tuned_product(base, t).map_err(|e| format!("product {id}: {e}"))?;
            products.insert(*id, product);
        }
        let all_products = cat
            .config
            .store
            .iter()
            .chain(set.defined.values())
            .map(|p| products.get(&p.product_id).unwrap_or(p).clone())
            .collect();
        let json = serde_json::to_string(&set).map_err(|e| e.to_string())?;
        *self.live.write().unwrap_or_else(|e| e.into_inner()) = Live {
            set,
            agents,
            all_products,
        };
        Ok(json)
    }

    /// Put back the set a previous process kept. A set the catalogue no longer
    /// fits (an agent removed from `[myclub]`, say) is refused whole and the
    /// configured values stay.
    pub fn restore_tuning(&self, stored: &str) -> Result<(), String> {
        let set: TuningSet = serde_json::from_str(stored).map_err(|e| e.to_string())?;
        self.set_tuning(set).map(|_| ())
    }

    fn live(&self) -> std::sync::RwLockReadGuard<'_, Live> {
        self.live.read().unwrap_or_else(|e| e.into_inner())
    }

    /// An agent as it stands now (the tutorial's included, never tuned).
    pub fn agent(&self, id: i64) -> Option<AgentRef<'_>> {
        if let Some(a) = self.live().agents.get(&id) {
            return Some(AgentRef::Tuned(a.clone()));
        }
        self.catalogue.agent(id).map(AgentRef::Configured)
    }

    /// The configured agents as they stand now, in configuration order.
    pub fn agents(&self) -> Vec<AgentRef<'_>> {
        let live = self.live();
        self.catalogue
            .agents
            .iter()
            .map(|a| match live.agents.get(&a.id) {
                Some(t) => AgentRef::Tuned(t.clone()),
                None => AgentRef::Configured(a),
            })
            .collect()
    }

    /// The store's products as they stand now: the configured ones in
    /// configuration order, then the ones an operator defined, by id.
    pub fn products(&self) -> Vec<ProductConfig> {
        let live = self.live();
        if live.all_products.is_empty() {
            return self.catalogue.config.store.clone();
        }
        live.all_products.clone()
    }
}
