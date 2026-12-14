//! PES 2021's myClub scouts: the scouts a player holds, the list of players a
//! set of up to three scouts can sign, the signing, selling, the tutorial's
//! three scouts and a scout after each match. `docs/pes2021-community-myclub.md`
//! section 1.4 is the design and lists every address cited here.
//!
//! # What was read
//!
//! - A scout on the wire is `{agent_id, skill{skill_category, skill_id},
//!   grade, count, rate{...}, target_level, sell_gp}` (READ, decoder
//!   `0x141c53240`). The client keeps `agent_id`, the category, `skill_id`,
//!   `grade`, `count`, `target_level` and `sell_gp` and drops `rate` (READ,
//!   converter `0x1410153c0`), so `rate` is not sent; `target_level` is not
//!   read and is left out.
//! - The client keys a held scout by `agent_id` and `grade` (READ, lookup
//!   `0x141032910`); `agent_id` -1 is a scout the player does not hold, which
//!   the scout screens show as a simulation ("test scout", READ `0x140d21fd0`)
//!   and look up by category and `skill_id` instead.
//! - `skill_category` is compared against table `0x143801770`, which starts
//!   with `LEAGUE` one slot before the `TEAM` table
//!   `corpus/pes2021/reference/enum-tables.txt` lists (READ, getter
//!   `0x141b9f970` and its initializer at `0x14021c330`). A `TEAM` scout's
//!   `skill_id` is looked up as a club and printed by name (READ, label
//!   builder `0x141018ca0`); that the lookup takes `Team.bin`'s id is
//!   INFERRED.
//! - A set holds at most one scout of each category. The Scout List greys
//!   out a row that is not in the set when three are set or when a set row
//!   has its category (READ, row update `0x140d43d30`: the flag array at the
//!   screen's `+0xb1` is indexed by the row's category, and `0x140d42640`
//!   sets and clears it as a row joins and leaves the set). The tutorial's
//!   text says the same: "By combining different types of Scout, you can
//!   narrow the field" (READ, `dt20_eng_x64.cpk`).
//! - The requests `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT`,
//!   `CMD_USE_MYCLUB_SCOUT` and `CMD_SELL_MYCLUB_SCOUT` send one
//!   `scout_list` element per slot set, each a held scout with `count` 1
//!   (READ, builder `0x1410142b0`). After a use or a sale the client takes one
//!   from each listed scout itself (READ, `0x1410cc4a0`, `0x1410ae3e0`), so
//!   the server does the same.
//! - `CMD_USE_MYCLUB_SCOUT` failing with `ERR_ENABLE_BUY_NUM` gets its own
//!   dialog (READ, `0x1413e9a80`); that it means a full inventory is INFERRED
//!   by name.
//! - The client's own help text (READ, `dt20_eng_x64.cpk`): up to three
//!   scouts are combined and every one's criteria must hold; the set's grade
//!   is the mean of its scouts' stars, and a higher grade makes higher
//!   rarities likelier; a single candidate is certain; a player already held
//!   cannot be signed by a scout and is signed at level 1; a scout comes after
//!   every match but a Friendly; the tutorial gives "3 Scouts", the first a
//!   "Special Scout ... with access to certain designated players", and the
//!   three narrow the list "to just one".
//!
//! # What is CHOSEN
//!
//! The client has no scout table, so the scouts are generated: a `TEAM`
//! scout per club and grade, whose candidates are the club's players, and a
//! `SPECIAL` or `SPECIAL_AGENT` scout for one designated player. `agent_id`
//! encodes the kind ([`TEAM_SCOUT_BASE`], [`SPECIAL_SCOUT_BASE`],
//! [`SPECIAL_AGENT_SCOUT_BASE`]). Other categories need player attributes the
//! database reader does not have (unknown U2) and match no one, which is the
//! seam: a nationality, league or position read from the database would give
//! scouts that combine with a club scout. The rates, prices and awards are
//! `[myclub.scouts]`.

use std::collections::BTreeMap;

use pes_proto::{KvMessage, KvValue};

use crate::pes2021_myclub_book::{Book, Economy, HeldScout, Source};
use crate::pes2021_myclub_catalogue::{Catalogue, Outcome, Rarity, PROGRESS};
use crate::pes2021_myclub_economy::{card_record, rate_record, NO, PROCURABLE_MAX};

/// `skill_category`, table `0x143801770`, in index order (READ).
pub const SKILL_CATEGORIES: [&str; 16] = [
    "LEAGUE",
    "TEAM",
    "NATION",
    "COUNTRY",
    "POSITION",
    "AGE",
    "ABILITY",
    "FOOT",
    "TACTICS",
    "HEIGHT",
    "SPECIAL",
    "TOP_AGENT",
    "SPECIAL_AGENT",
    "ABILITY_SKILL",
    "ABILITY_PLAYSTYLE",
    "ABILITY_PLAYSELECTION",
];
pub const TEAM: i64 = 1;
pub const SPECIAL: i64 = 10;
pub const SPECIAL_AGENT: i64 = 12;

/// A `TEAM` scout's `agent_id` is this plus its club's id. CHOSEN.
pub const TEAM_SCOUT_BASE: i64 = 800_000_000;
/// A `SPECIAL` scout's `agent_id` is this plus its one player's id. CHOSEN.
pub const SPECIAL_SCOUT_BASE: i64 = 810_000_000;
/// A `SPECIAL_AGENT` scout's `agent_id` is this plus its one player's id.
/// CHOSEN.
pub const SPECIAL_AGENT_SCOUT_BASE: i64 = 820_000_000;
/// The Scouts menu prints the number held over 150, a constant in the client
/// (READ, `0x140d0ce70`), so no more are awarded past it.
pub const SCOUTS_MAX: i64 = 150;
/// Scouts in one set (READ, the set screen's three slots and the help text).
pub const SET_MAX: usize = 3;
/// A `SPECIAL` or `SPECIAL_AGENT` scout's `skill_id`: the label table has
/// one entry for each, `skill_id` 0, both printing the same specialist field
/// (READ, `0x141018ca0`, table indices 162 and 163). The Scout List names the
/// two categories with different texts (READ, `0x141017850`) and heads both
/// rows with the same text (READ, `0x140d41b40`, cases 10 and 12).
const SPECIAL_SKILL_ID: i64 = 0;
/// The tutorial's grades: Special Scout, club scout, Special Agent scout.
/// CHOSEN, descending so the rows sort in the order the tutorial's cursor
/// steps through them (READ, `0x140d42170`: with nothing set it starts on the
/// first `SPECIAL` row, then on the row numbered by how many are set).
const TUTORIAL_GRADES: [i64; 3] = [3, 2, 1];

pub fn category_index(text: &str) -> Option<i64> {
    SKILL_CATEGORIES
        .iter()
        .position(|c| *c == text)
        .map(|i| i as i64)
}

pub fn team_scout(team: i64, grade: i64) -> HeldScout {
    HeldScout {
        agent_id: TEAM_SCOUT_BASE + team,
        category: TEAM,
        skill_id: team,
        grade,
        count: 1,
    }
}

pub fn special_scout(gid: i64, grade: i64) -> HeldScout {
    HeldScout {
        agent_id: SPECIAL_SCOUT_BASE + gid,
        category: SPECIAL,
        skill_id: SPECIAL_SKILL_ID,
        grade,
        count: 1,
    }
}

pub fn special_agent_scout(gid: i64, grade: i64) -> HeldScout {
    HeldScout {
        agent_id: SPECIAL_AGENT_SCOUT_BASE + gid,
        category: SPECIAL_AGENT,
        skill_id: SPECIAL_SKILL_ID,
        grade,
        count: 1,
    }
}

/// The one player a designated-player scout is for, by its `agent_id`.
pub fn designated_player(agent_id: i64) -> Option<i64> {
    if agent_id >= SPECIAL_AGENT_SCOUT_BASE {
        Some(agent_id - SPECIAL_AGENT_SCOUT_BASE)
    } else if agent_id >= SPECIAL_SCOUT_BASE {
        Some(agent_id - SPECIAL_SCOUT_BASE)
    } else {
        None
    }
}

fn sell_price(econ: &Economy, grade: i64) -> i64 {
    econ.catalogue.config.scouts.sell_gp[(grade.clamp(1, 5) - 1) as usize]
}

/// One scout as `scout_list` elements are read (READ, `0x141c53240`).
pub fn scout_record(econ: &Economy, s: &HeldScout) -> KvMessage {
    let mut skill = KvMessage::new();
    skill
        .set_text(
            "skill_category",
            SKILL_CATEGORIES
                .get(s.category as usize)
                .copied()
                .unwrap_or("TEAM"),
        )
        .set_num("skill_id", s.skill_id);
    let mut m = KvMessage::new();
    m.set_num("agent_id", s.agent_id)
        .set_record("skill", skill)
        .set_num("grade", s.grade)
        .set_num("count", s.count)
        .set_num("sell_gp", sell_price(econ, s.grade));
    m
}

/// Scouts held, every stack's count added up: `scount_num`.
pub fn held_total(book: &Book) -> i64 {
    book.scouts.iter().map(|s| s.count).sum()
}

/// Add one scout to its stack, or start one.
pub fn add(book: &mut Book, scout: HeldScout) {
    match book
        .scouts
        .iter_mut()
        .find(|s| s.agent_id == scout.agent_id && s.grade == scout.grade)
    {
        Some(stack) => stack.count += scout.count,
        None => book.scouts.push(scout),
    }
}

/// `CMD_GET_MYCLUB_SCOUTLIST`.
pub fn scout_list(econ: &Economy, book: &Book, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = book
        .scouts
        .iter()
        .filter(|s| s.count > 0)
        .map(|s| scout_record(econ, s))
        .collect();
    reply.set_num("scout_list_num", list.len() as i64);
    reply.set_list("scout_list", list);
}

/// The players a designated-player scout the player holds is for. An agent
/// never draws them, so the tutorial's three always leave one candidate.
pub fn designated(book: &Book) -> Vec<i64> {
    book.scouts
        .iter()
        .filter(|s| s.count > 0)
        .filter_map(|s| designated_player(s.agent_id))
        .collect()
}

/// A scout as a request names it. Request nesting is not read: `skill` is
/// taken as a record or its two fields flat on the element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    agent_id: i64,
    category: i64,
    skill_id: i64,
    grade: i64,
}

fn asked(request: &KvMessage) -> Vec<Asked> {
    let elements = match request.get("scout_list") {
        Some(KvValue::List(l)) => l.clone(),
        Some(KvValue::Record(r)) => vec![r.clone()],
        _ => Vec::new(),
    };
    elements
        .iter()
        .map(|e| {
            let skill = e.record("skill").unwrap_or(e);
            Asked {
                agent_id: e.num("agent_id").unwrap_or(-1),
                category: skill
                    .text("skill_category")
                    .and_then(category_index)
                    .unwrap_or(-1),
                skill_id: skill.num("skill_id").unwrap_or(0),
                grade: e.num("grade").unwrap_or(1),
            }
        })
        .collect()
}

/// Who one scout can sign. A held scout is known by its `agent_id`; a
/// simulated one (`agent_id` -1) by its category and `skill_id`.
fn reach(cat: &Catalogue, a: &Asked) -> Vec<i64> {
    if let Some(gid) = designated_player(a.agent_id) {
        return if cat.players.contains_key(&gid) {
            vec![gid]
        } else {
            Vec::new()
        };
    }
    let team = if (TEAM_SCOUT_BASE..SPECIAL_SCOUT_BASE).contains(&a.agent_id) {
        Some(a.agent_id - TEAM_SCOUT_BASE)
    } else if a.agent_id == -1 && a.category == TEAM {
        Some(a.skill_id)
    } else {
        None
    };
    team.and_then(|t| cat.clubs.get(&t))
        .map(|club| club.members.iter().map(|(gid, _)| *gid).collect())
        .unwrap_or_default()
}

/// Every player all the scouts can sign, less the ones the player holds,
/// sorted.
fn candidates(cat: &Catalogue, book: &Book, set: &[Asked]) -> Vec<i64> {
    let Some((first, rest)) = set.split_first() else {
        return Vec::new();
    };
    let held: std::collections::HashSet<i64> = book.cards.iter().map(|c| c.gid).collect();
    let others: Vec<std::collections::HashSet<i64>> = rest
        .iter()
        .map(|a| reach(cat, a).into_iter().collect())
        .collect();
    let mut out: Vec<i64> = reach(cat, first)
        .into_iter()
        .filter(|g| !held.contains(g) && others.iter().all(|o| o.contains(g)))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The candidates by rarity with the set's weight for each: the weights of
/// the set's grade, only for rarities a candidate holds. One candidate is
/// certain; a set whose grade weighs none of its candidates' rarities draws
/// them evenly (CHOSEN, so a list the client shows can always be signed).
fn by_rarity(econ: &Economy, set: &[Asked], ids: &[i64]) -> Vec<(Rarity, i64, Vec<i64>)> {
    let cat = &econ.catalogue;
    let mut groups: BTreeMap<Rarity, Vec<i64>> = BTreeMap::new();
    for gid in ids {
        groups
            .entry(crate::pes2021_myclub_economy::rarity_of(cat, *gid))
            .or_default()
            .push(*gid);
    }
    let sum: i64 = set.iter().map(|a| a.grade.clamp(1, 5)).sum();
    let grade = ((sum as f64 / set.len().max(1) as f64).round() as i64).clamp(1, 5);
    let rates = &cat.config.scouts.rates[(grade - 1) as usize];
    let weight = |r: Rarity| {
        match r {
            Rarity::White => rates.white,
            Rarity::Bronze => rates.bronze,
            Rarity::Silver => rates.silver,
            Rarity::Gold => rates.gold,
            Rarity::Black => rates.black,
        }
        .max(0)
    };
    let weighted: Vec<(Rarity, i64, Vec<i64>)> = groups
        .iter()
        .filter(|(r, _)| weight(**r) > 0)
        .map(|(r, g)| (*r, weight(*r), g.clone()))
        .collect();
    if weighted.is_empty() || ids.len() == 1 {
        groups.into_iter().map(|(r, g)| (r, 1, g)).collect()
    } else {
        weighted
    }
}

/// `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT` (READ, decoder
/// `0x141da0380`, handler `0x14110a630`): the candidates, at most
/// [`PROCURABLE_MAX`], and the set's rates as the agent draw rate sends
/// them. Simulated scouts are answered like held ones; a held scout the
/// player no longer has reaches no one.
pub fn procurable(econ: &Economy, book: &Book, request: &KvMessage, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let set: Vec<Asked> = asked(request)
        .into_iter()
        .filter(|a| a.agent_id == -1 || held(book, a).is_some())
        .take(SET_MAX)
        .collect();
    let ids = candidates(cat, book, &set);
    let list: Vec<KvMessage> = ids
        .iter()
        .take(PROCURABLE_MAX)
        .map(|gid| {
            let mut m = KvMessage::new();
            m.set_num("gameplayer_id", *gid).set_num(
                "level_limit",
                cat.config
                    .levels
                    .cap
                    .get(crate::pes2021_myclub_economy::rarity_of(cat, *gid)),
            );
            if let Some(team) = cat.players.get(gid).and_then(|p| p.team_id) {
                m.set_num("team_id", team);
            }
            m.set_text("is_draw", NO);
            m
        })
        .collect();
    reply.set_num("gameplayer_list_num", list.len() as i64);
    reply.set_list("gameplayer_list", list);
    if !ids.is_empty() {
        let groups = by_rarity(econ, &set, &ids);
        let rated: Vec<(Rarity, i64, usize)> =
            groups.iter().map(|(r, w, g)| (*r, *w, g.len())).collect();
        reply.set_record("rate", rate_record(&rated));
    }
}

fn held<'a>(book: &'a Book, a: &Asked) -> Option<&'a HeldScout> {
    book.scouts
        .iter()
        .find(|s| s.agent_id == a.agent_id && s.grade == a.grade && s.count > 0)
}

/// Whether every named scout is held as often as it is named; a simulated
/// one never is.
fn holds(book: &Book, set: &[Asked]) -> bool {
    !set.is_empty()
        && set.iter().all(|a| {
            let named = set
                .iter()
                .filter(|b| b.agent_id == a.agent_id && b.grade == a.grade)
                .count() as i64;
            a.agent_id != -1 && held(book, a).is_some_and(|s| s.count >= named)
        })
}

/// Take one of each named scout, refusing with `ERR_NOTFOUND` (CHOSEN) if
/// any is not held as often as it is named.
fn take(book: &mut Book, set: &[Asked]) -> Result<(), &'static str> {
    if !holds(book, set) {
        return Err("ERR_NOTFOUND");
    }
    for a in set {
        let stack = book
            .scouts
            .iter_mut()
            .find(|s| s.agent_id == a.agent_id && s.grade == a.grade)
            .expect("checked");
        stack.count -= 1;
    }
    book.scouts.retain(|s| s.count > 0);
    Ok(())
}

/// `CMD_USE_MYCLUB_SCOUT` (READ, decoder `0x141c98df0`): take the scouts,
/// draw one candidate (a rarity by the set's weights, then a player of it
/// evenly), and add him at level 1 on a new contract. A player at the
/// tutorial's scout step moves on to `PROGRESS_INFO_MYCLUB`, which the client
/// sets itself at this point (READ, `0x1413e9e0a`) without telling the
/// server, so a relaunch resumes where the client is.
pub fn use_scouts(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let set = asked(request);
    if set.len() > SET_MAX {
        return Err("ERR_REFUSED");
    }
    if !holds(book, &set) {
        return Err("ERR_NOTFOUND");
    }
    if book.cards.len() >= cat.config.inventory_max {
        return Err("ERR_ENABLE_BUY_NUM");
    }
    let ids = candidates(cat, book, &set);
    if ids.is_empty() {
        return Err("ERR_REFUSED");
    }
    take(book, &set)?;
    let groups = by_rarity(econ, &set, &ids);
    let total: i64 = groups.iter().map(|(_, w, _)| *w).sum();
    let mut pick = econ.below(total as usize) as i64;
    let (_, _, pool) = groups
        .iter()
        .find(|(_, w, _)| {
            pick -= w;
            pick < 0
        })
        .expect("weights sum to the total");
    let gid = pool[econ.below(pool.len())];
    let uid = book.add_card(gid, cat.config.contracts.length, Source::Scout, now);
    let keep = cat.config.history_keep;
    for a in &set {
        book.ledger(
            keep,
            now,
            "CONSUMPTION",
            ("", 0, 0),
            ("SCOUT", a.agent_id, 1),
        );
    }
    book.ledger(keep, now, "SIGN", ("PLAYER", gid, 1), ("", 0, 0));
    if book.wallet.progress == PROGRESS[3] {
        book.wallet.progress = PROGRESS[4].to_string();
    }
    let card = book.card(uid).expect("just added");
    reply.set_record("gameplayer", card_record(cat, card));
    crate::pes2021_myclub_achievements::progress(econ, book, "GET_PLAYER_BY_SCOUT", 1);
    Ok(())
}

/// `CMD_SELL_MYCLUB_SCOUT` (READ, decoder `0x141c11990`): one of each named
/// scout for its `sell_gp`.
pub fn sell(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let set = asked(request);
    take(book, &set)?;
    let gain: i64 = set.iter().map(|a| sell_price(econ, a.grade)).sum();
    book.wallet.gp += gain;
    let keep = econ.catalogue.config.history_keep;
    for a in &set {
        book.ledger(
            keep,
            now,
            "DISMISS",
            ("GP", 0, sell_price(econ, a.grade)),
            ("SCOUT", a.agent_id, 1),
        );
    }
    reply.set_num("gain_gp", gain).set_num("gp", book.wallet.gp);
    Ok(())
}

/// `CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER` (READ, decoder
/// `0x141db9630`): the scouts that can sign one player, for the Scout
/// Database. The held ones first, then a club scout of each of his clubs the
/// player does not hold, as a type with `count` 0 (CHOSEN), which the set
/// screen treats as a simulation.
pub fn for_player(econ: &Economy, book: &Book, request: &KvMessage, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let gid = request
        .num("gameplayer_id")
        .or_else(|| request.num("gameplayer"))
        .or_else(|| {
            request
                .record("gameplayer")
                .and_then(|g| g.num("gameplayer_id"))
        })
        .unwrap_or(0);
    let mut list: Vec<HeldScout> = book
        .scouts
        .iter()
        .filter(|s| s.count > 0)
        .filter(|s| {
            let a = Asked {
                agent_id: s.agent_id,
                category: s.category,
                skill_id: s.skill_id,
                grade: s.grade,
            };
            reach(cat, &a).contains(&gid)
        })
        .copied()
        .collect();
    for (team, club) in &cat.clubs {
        if club.members.iter().any(|(g, _)| *g == gid)
            && !list.iter().any(|s| s.agent_id == TEAM_SCOUT_BASE + team)
        {
            list.push(HeldScout {
                count: 0,
                ..team_scout(*team, 1)
            });
        }
    }
    let list: Vec<KvMessage> = list.iter().map(|s| scout_record(econ, s)).collect();
    reply.set_num("scout_list_num", list.len() as i64);
    reply.set_list("scout_list", list);
}

/// The tutorial's three scouts, once, for a club still before or at the
/// scout step: a Special Scout for one player the club does not hold, a club
/// scout of his club and a Special Agent scout for him, three categories so
/// the Scout List lets all three into one set, which narrows the list to
/// him. The client asks for the scout list when it enters myClub, before the
/// step, and not again on the way to it (OBSERVED), so this runs when the
/// club is created and on any scout list.
pub fn grant_tutorial(econ: &Economy, book: &mut Book, now: i64) {
    let cat = &econ.catalogue;
    let at = PROGRESS.iter().position(|p| *p == book.wallet.progress);
    if !cat.config.scouts.tutorial || !book.exists() || at.is_none_or(|i| i > 3) {
        return;
    }
    if book.wallet.tutorial_scouts {
        repair_tutorial(econ, book, now);
        return;
    }
    let held: std::collections::HashSet<i64> = book.cards.iter().map(|c| c.gid).collect();
    // The last players of the first club that has one free: the end of a
    // squad is the least likely to be in a starter squad or on loan.
    let Some((team, gid)) = cat.clubs.values().find_map(|club| {
        club.members
            .iter()
            .rev()
            .find(|(g, _)| !held.contains(g))
            .map(|(g, _)| (club.id, *g))
    }) else {
        return;
    };
    let [special, club, agent] = TUTORIAL_GRADES;
    for scout in [
        special_scout(gid, special),
        team_scout(team, club),
        special_agent_scout(gid, agent),
    ] {
        add(book, scout);
        book.ledger(
            cat.config.history_keep,
            now,
            "REWARD",
            ("SCOUT", scout.agent_id, 1),
            ("", 0, 0),
        );
    }
    book.wallet.tutorial_scouts = true;
}

/// A club given the earlier tutorial set (a Special Scout and two club
/// scouts of his club, 2 and 1 stars) cannot finish the tutorial, because
/// the Scout List never lets a second club scout into a set that has one.
/// While such a club is at or before the scout step, its lowest club scout
/// that reaches the Special Scout's player becomes a Special Agent scout for
/// him of the same grade, which keeps three stacks. CHOSEN: the replaced
/// scout leaves no history entry, the replacement a `REWARD`.
fn repair_tutorial(econ: &Economy, book: &mut Book, now: i64) {
    let cat = &econ.catalogue;
    if book
        .scouts
        .iter()
        .any(|s| s.category == SPECIAL_AGENT && s.count > 0)
    {
        return;
    }
    let Some(gid) = book
        .scouts
        .iter()
        .find(|s| s.category == SPECIAL && s.count > 0)
        .and_then(|s| designated_player(s.agent_id))
    else {
        return;
    };
    let reaches = |s: &HeldScout| {
        s.category == TEAM
            && s.count > 0
            && reach(
                cat,
                &Asked {
                    agent_id: s.agent_id,
                    category: s.category,
                    skill_id: s.skill_id,
                    grade: s.grade,
                },
            )
            .contains(&gid)
    };
    if book.scouts.iter().filter(|s| reaches(s)).count() < 2 {
        return;
    }
    let Some(at) = book
        .scouts
        .iter()
        .enumerate()
        .filter(|(_, s)| reaches(s))
        .min_by_key(|(_, s)| s.grade)
        .map(|(i, _)| i)
    else {
        return;
    };
    let grade = book.scouts[at].grade;
    book.scouts[at].count -= 1;
    book.scouts.retain(|s| s.count > 0);
    let scout = special_agent_scout(gid, grade);
    add(book, scout);
    book.ledger(
        cat.config.history_keep,
        now,
        "REWARD",
        ("SCOUT", scout.agent_id, 1),
        ("", 0, 0),
    );
}

/// The scout a finished myClub match leaves: by `award_chance` for the
/// outcome, a club scout of a club with a player the club does not hold, so
/// it can sign someone, its grade by `award_grades`. None past
/// [`SCOUTS_MAX`]. A club scout does not combine with another club scout
/// (one category a set), so until other categories are built (the seam in
/// the module's header) these are used alone or with a designated-player
/// scout.
pub fn award(econ: &Economy, book: &mut Book, outcome: Outcome, now: i64) -> Option<HeldScout> {
    let cat = &econ.catalogue;
    let c = &cat.config.scouts;
    if held_total(book) >= SCOUTS_MAX || (econ.below(100) as i64) >= c.award_chance.get(outcome) {
        return None;
    }
    let held: std::collections::HashSet<i64> = book.cards.iter().map(|c| c.gid).collect();
    let clubs: Vec<i64> = cat
        .clubs
        .values()
        .filter(|club| club.members.iter().any(|(g, _)| !held.contains(g)))
        .map(|club| club.id)
        .collect();
    if clubs.is_empty() {
        return None;
    }
    let team = clubs[econ.below(clubs.len())];
    let total: i64 = c.award_grades.iter().map(|w| (*w).max(0)).sum();
    let mut pick = econ.below(total.max(1) as usize) as i64;
    let grade = c.award_grades.iter().position(|w| {
        pick -= (*w).max(0);
        pick < 0
    });
    let scout = team_scout(team, grade.map_or(1, |g| g as i64 + 1));
    add(book, scout);
    book.ledger(
        cat.config.history_keep,
        now,
        "REWARD",
        ("SCOUT", scout.agent_id, 1),
        ("", 0, 0),
    );
    Some(scout)
}
