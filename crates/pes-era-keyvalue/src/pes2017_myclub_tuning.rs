//! Changes an operator makes to the PES 2015 to PES 2020 card agents while
//! the server runs.
//!
//! Those titles sell the agents `[myclub.card_economy] agents` lists (an id, a
//! name, a GP price and the players one use draws) and read them from the
//! catalogue, which is built once. This layer holds the values an operator
//! adjusts without a restart, applied over the configured agent each time the
//! market or a use reads it:
//!
//! - the GP price, and the players one use draws (PES 2019 and PES 2020; the
//!   flat agents of PES 2015 to PES 2018 draw one);
//! - a window, `opens` and `closes` in Unix seconds, either end left open, and
//!   `closes` is the `agent_end_time` the client is told;
//! - Off, which takes the agent off the market and refuses buying it (PES
//!   2015 to PES 2018) or using it (PES 2019 and PES 2020, which pay at use).
//!   An agent already bought stays usable on the flat titles.
//!
//! A tuning replaces only the fields it sets; clearing it returns the
//! configured values. A set is checked as a whole before it applies, so a bad
//! one changes nothing. These values are server policy, **chosen** by the
//! operator; nothing here is read from a client.
//!
//! Not tunable, and why: draw weights. These titles' draw picks uniformly
//! among the players a club does not hold and every card carries the lowest
//! rarity (`pes2017_myclub_market::draw`, CHOSEN), because no rarity or rate
//! has been read for them; the draw rate screen is answered from the same
//! fact. Weights would need a rarity per player first. SEAM.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use serde::{Deserialize, Serialize};

use crate::pes2021_myclub_config::CardAgent;
use crate::pes2021_myclub_tuning::{Window, MAX_PRICE};

/// The `server_settings` key the sets of every title are kept under, as
/// `{"pes2017": {"1": {...}}}`.
pub const SETTING_KEY: &str = "card_agent_tuning";

/// The fields set for one agent. A field left `None` keeps the configured
/// value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CardAgentTuning {
    /// GP to buy (PES 2015 to PES 2018) or to use (PES 2019, PES 2020).
    pub gp: Option<i64>,
    /// Players one use draws, 1 to 10.
    pub draws: Option<i64>,
    /// Replaces the configured availability, both ends.
    pub window: Option<Window>,
    /// Not offered at all, whatever the window.
    pub off: bool,
}

impl CardAgentTuning {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// An agent as it stands at one moment: the configured one with a tuning over
/// it, and when it stops being offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub agent: CardAgent,
    /// The window's end, when it has one. Told to the client as
    /// `agent_end_time`.
    pub closes: Option<i64>,
}

#[derive(Debug, Default)]
struct State {
    /// The agents `[myclub.card_economy]` lists, for validating a set and for
    /// the panel before the catalogue has loaded.
    configured: Vec<CardAgent>,
    set: BTreeMap<i64, CardAgentTuning>,
}

/// One title's tunings. Clones share the set, so the panel and the handlers
/// see the same one. State, not configuration: always equal.
#[derive(Debug, Clone, Default)]
pub struct CardTuning(Arc<RwLock<State>>);

impl PartialEq for CardTuning {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for CardTuning {}

fn within(what: &str, v: i64, lo: i64, hi: i64) -> Result<i64, String> {
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(format!("{what} {v} is not between {lo} and {hi}"))
    }
}

impl CardTuning {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, State> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Say which agents are configured. Tunings of an agent no longer
    /// configured stay in the set and apply to nothing.
    pub fn configure(&self, agents: &[CardAgent]) {
        self.0.write().unwrap_or_else(|e| e.into_inner()).configured = agents.to_vec();
    }

    /// The configured agents.
    pub fn configured(&self) -> Vec<CardAgent> {
        self.read().configured.clone()
    }

    /// The tunings in force, by agent id.
    pub fn set(&self) -> BTreeMap<i64, CardAgentTuning> {
        self.read().set.clone()
    }

    /// Check `set` against the configured agents and make it the one in
    /// force, or change nothing. An empty tuning is dropped.
    pub fn replace(&self, mut set: BTreeMap<i64, CardAgentTuning>) -> Result<(), String> {
        set.retain(|_, t| !t.is_empty());
        let mut state = self.0.write().unwrap_or_else(|e| e.into_inner());
        for (id, t) in &set {
            if !state.configured.iter().any(|a| a.id == *id) {
                return Err(format!("agent {id} is not a configured agent"));
            }
            if let Some(v) = t.gp {
                within("gp", v, 0, MAX_PRICE).map_err(|e| format!("agent {id}: {e}"))?;
            }
            if let Some(v) = t.draws {
                within("draws", v, 1, 10).map_err(|e| format!("agent {id}: {e}"))?;
            }
            if let Some(Window {
                opens: Some(o),
                closes: Some(c),
            }) = t.window
            {
                if o >= c {
                    return Err(format!("agent {id}: it closes before it opens"));
                }
            }
        }
        state.set = set;
        Ok(())
    }

    /// `agent` as an operator has left it at `now`, or `None` when it is off
    /// or outside its window.
    pub fn offer(&self, agent: &CardAgent, now: i64) -> Option<Offer> {
        let state = self.read();
        let Some(t) = state.set.get(&agent.id) else {
            return Some(Offer {
                agent: agent.clone(),
                closes: None,
            });
        };
        if t.off {
            return None;
        }
        let mut agent = agent.clone();
        if let Some(v) = t.gp {
            agent.gp = v;
        }
        if let Some(v) = t.draws {
            agent.draws = v;
        }
        let window = t.window.unwrap_or_default();
        if window.opens.is_some_and(|o| now < o) || window.closes.is_some_and(|c| now >= c) {
            return None;
        }
        Some(Offer {
            agent,
            closes: window.closes,
        })
    }
}

/// Every title's sets as the JSON kept under [`SETTING_KEY`].
pub fn to_json(sets: &BTreeMap<String, BTreeMap<i64, CardAgentTuning>>) -> String {
    serde_json::to_string(sets).unwrap_or_default()
}

/// The sets a previous process kept, by title id.
pub fn from_json(stored: &str) -> Result<BTreeMap<String, BTreeMap<i64, CardAgentTuning>>, String> {
    serde_json::from_str(stored).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tuning() -> CardTuning {
        let t = CardTuning::default();
        t.configure(&[CardAgent::default()]);
        t
    }

    #[test]
    fn an_untouched_agent_is_offered_as_configured() {
        let t = tuning();
        let offer = t.offer(&CardAgent::default(), 100).unwrap();
        assert_eq!(offer.agent, CardAgent::default());
        assert_eq!(offer.closes, None);
    }

    #[test]
    fn a_tuning_changes_price_and_draws_and_the_window_and_off_close_it() {
        let t = tuning();
        let base = CardAgent::default();
        t.replace(BTreeMap::from([(
            1,
            CardAgentTuning {
                gp: Some(750),
                draws: Some(3),
                window: Some(Window {
                    opens: Some(100),
                    closes: Some(200),
                }),
                off: false,
            },
        )]))
        .unwrap();
        assert_eq!(t.offer(&base, 99), None);
        let offer = t.offer(&base, 150).unwrap();
        assert_eq!((offer.agent.gp, offer.agent.draws), (750, 3));
        assert_eq!(offer.closes, Some(200));
        assert_eq!(t.offer(&base, 200), None);
        t.replace(BTreeMap::from([(
            1,
            CardAgentTuning {
                off: true,
                ..Default::default()
            },
        )]))
        .unwrap();
        assert_eq!(t.offer(&base, 150), None);
        t.replace(BTreeMap::new()).unwrap();
        assert_eq!(t.offer(&base, 150).unwrap().agent, base);
    }

    #[test]
    fn a_bad_set_changes_nothing() {
        let t = tuning();
        let good = BTreeMap::from([(
            1,
            CardAgentTuning {
                gp: Some(10),
                ..Default::default()
            },
        )]);
        t.replace(good.clone()).unwrap();
        let bad = |tuning: CardAgentTuning, id: i64| {
            assert!(t.replace(BTreeMap::from([(id, tuning)])).is_err());
            assert_eq!(t.set(), good);
        };
        bad(
            CardAgentTuning {
                gp: Some(-1),
                ..Default::default()
            },
            1,
        );
        bad(
            CardAgentTuning {
                draws: Some(11),
                ..Default::default()
            },
            1,
        );
        bad(
            CardAgentTuning {
                window: Some(Window {
                    opens: Some(5),
                    closes: Some(5),
                }),
                ..Default::default()
            },
            1,
        );
        bad(
            CardAgentTuning {
                off: true,
                ..Default::default()
            },
            9,
        );
    }

    #[test]
    fn the_stored_form_round_trips() {
        let sets = BTreeMap::from([(
            "pes2019".to_string(),
            BTreeMap::from([(
                1,
                CardAgentTuning {
                    gp: Some(10),
                    ..Default::default()
                },
            )]),
        )]);
        assert_eq!(from_json(&to_json(&sets)).unwrap(), sets);
        assert!(from_json("not json").is_err());
    }
}
