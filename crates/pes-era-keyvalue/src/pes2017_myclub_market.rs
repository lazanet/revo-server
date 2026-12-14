//! The GP economy of PES 2017's, PES 2018's, PES 2019's and PES 2020's card catalogues
//! (`crate::pes2017_myclub`): the manager market, selling and renewing
//! contracts, and agents that draw a player.
//!
//! # What is READ
//!
//! Each command's request and reply fields are the asking title's own
//! (`corpus/pes2017/reference/command-schema.txt`, and the PES 2019 and PES
//! 2020 files beside it); a reply is cut down to them
//! (`crate::pes2021_events::retain_read`). The shapes differ by generation:
//!
//! - PES 2017 names a card or manager by `gameplayer_id` and `coach_id`; the
//!   unique-id generation by `gameplayer_unique_id` and `coach_unique_id`.
//!   Here both are the same number (a card is its player, a manager is its
//!   id), so a request is read under either name.
//! - PES 2017's and PES 2018's market agents (PES 2018: READ in its schema, which
//!   lists the buy command and a `gameplayer` reply to the use command) are flat records and are bought
//!   (`CMD_BUY_MYCLUB_MARKET_AGENT`, replying `lose_pes_point`, `pes_point`,
//!   `gp`) into a held count (`CMD_GET_MYCLUB_AGENTLIST`'s `count`), then
//!   used (`CMD_USE_MYCLUB_AGENT`, replying one nested `gameplayer`). PES
//!   2019 and PES 2020 have no buy command: an agent is a nested `agent`
//!   record on a tile, used directly with `use_pes_point`, replying
//!   `gameplayer_list`.
//! - The result names are in both executables' images (READ):
//!   `ERR_INSUFFICIENT_GP`, `ERR_INSUFFICIENT_PES_POINT`,
//!   `ERR_TEAM_COACH_DUPLICATE`, `ERR_TEAM_COACH_FULL`, `ERR_TOOMANYRECORDS`,
//!   `ERR_PLAYERNOTEXIST`, `ERR_NOTFOUND`, `ERR_REFUSED`. Which command raises
//!   which is INFERRED by name, from PES 2021's handlers where those were
//!   read (`crate::pes2021_myclub_economy`).
//!
//! # What is CHOSEN
//!
//! Every price, reward and the starting balance (`[myclub.card_economy]`,
//! `crate::pes2021_myclub_config::CardEconomy`); which managers are on the
//! market (the lowest ids); the single default agent; the draw (below); that
//! a manager or card a squad fields is not sold; that the club's only manager
//! is not sold. Coins are not hosted: paying with them is refused as
//! unaffordable, and every reply reports `pes_point` 0.
//!
//! # Seams
//!
//! Not read, so left out of the replies: the market managers' tactics, an agent's `skill`, `grade`, `rate` and
//! `rate_table` (a scout's), `next_norma` on `CMD_UPDATE_MYCLUB_COACH_CONTRACT` and the
//! norma condition that would gate it (the renewal is free and unconditional,
//! the same matches as a paid one). Draw rates (`CMD_GET_MYCLUB_AGENT_DRAW_RATE`)
//! are answered for PES 2019 and PES 2020 only; the auction house stays with
//! the schema acknowledgement.

use pes_proto::{KvMessage, KvValue};

use crate::envelope;
use crate::pes2017_myclub::{
    card_record_of, coach_record_of, Card, Catalogue, Club17, COACH_ADAPTABILITY,
    COACH_ADAPTABILITY_RATE, COACH_MANAGEMENT, COACH_OVERALL, INVENTORY_MAX, TERM_PER_MATCH,
};
use crate::player_settings;

const YES: &str = "YES";
const NO: &str = "NO";
const DAY: i64 = 86_400;

type Refusal = &'static str;

/// Answer a market command, `None` for any other. Changes are made on a copy
/// and kept only when the command succeeds; a refusal is the `result` of an
/// otherwise empty reply.
pub fn answer(
    cat: &Catalogue,
    pid: i64,
    club: &mut Club17,
    command: &str,
    request: &KvMessage,
    mut reply: KvMessage,
    now: i64,
) -> Option<KvMessage> {
    let mut work = club.clone();
    let outcome = match command {
        "CMD_GET_MYCLUB_MARKET_COACHLIST" => {
            market_coach_list(cat, &work, now, &mut reply);
            Ok(())
        }
        "CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE" => {
            let id = one_of(request, &COACH_KEYS).unwrap_or(0);
            let free = on_market(cat, &work).contains(&id);
            reply.set_text("is_get", if free { YES } else { NO });
            Ok(())
        }
        "CMD_BUY_MYCLUB_MARKET_COACH" => buy_coach(cat, &mut work, request, &mut reply),
        "CMD_SELL_MYCLUB_GAMEPLAYER" => sell_gameplayers(cat, &mut work, request, &mut reply),
        "CMD_SELL_MYCLUB_COACH" => sell_coach(cat, &mut work, request, &mut reply),
        "CMD_EXTEND_MYCLUB_GAMEPLAYER" => extend_gameplayers(cat, &mut work, request, &mut reply),
        "CMD_EXTEND_MYCLUB_COACH" => extend_coach(cat, &mut work, request, &mut reply),
        "CMD_UPDATE_MYCLUB_COACH_CONTRACT" => update_coach(cat, &mut work, request, &mut reply),
        "CMD_GET_MYCLUB_MARKET_AGENTLIST" => {
            market_agent_list(cat, &work, now, &mut reply);
            Ok(())
        }
        "CMD_GET_MYCLUB_AGENTLIST" => {
            held_agent_list(cat, &work, &mut reply);
            Ok(())
        }
        "CMD_BUY_MYCLUB_MARKET_AGENT" => buy_agent(cat, &mut work, request, now, &mut reply),
        "CMD_USE_MYCLUB_AGENT" => use_agent(cat, pid, &mut work, request, now, &mut reply),
        "CMD_GET_MYCLUB_AGENT_DRAW_RATE" => draw_rate(cat, &work, request, now, &mut reply),
        _ => return None,
    };
    match outcome {
        Ok(()) => *club = work,
        Err(result) => {
            reply.set_text(envelope::RESULT, result);
        }
    }
    Some(reply)
}

fn balances(cat: &Catalogue, club: &Club17, reply: &mut KvMessage) {
    reply
        .set_num("gp", club.balance(cat))
        .set_num("pes_point", 0);
}

/// Take `price` GP. Coins are not hosted, so paying with them is always
/// short.
fn charge(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    price: i64,
) -> Result<(), Refusal> {
    if request.text("use_pes_point") == Some(YES) {
        return Err("ERR_INSUFFICIENT_PES_POINT");
    }
    let balance = club.balance(cat);
    if balance < price {
        return Err("ERR_INSUFFICIENT_GP");
    }
    club.gp = Some(balance - price);
    Ok(())
}

/// The first of `keys` the request carries as a number.
fn one_of(request: &KvMessage, keys: &[&str]) -> Option<i64> {
    keys.iter().find_map(|k| request.num(k))
}

/// The ids a request lists under `list_keys`: as numbers, or as records
/// holding one of `elem_keys`, or a single one under `elem_keys` itself.
/// Request nesting is not read, so every spelling is accepted.
fn ids_named(request: &KvMessage, list_keys: &[&str], elem_keys: &[&str]) -> Vec<i64> {
    let mut ids = Vec::new();
    for key in list_keys {
        ids = player_settings::numbers_of(request, key);
        if ids.is_empty() {
            let elements: Vec<KvMessage> = match request.get(key) {
                Some(KvValue::List(l)) => l.clone(),
                Some(KvValue::Record(r)) => vec![r.clone()],
                _ => Vec::new(),
            };
            ids = elements
                .iter()
                .filter_map(|m| one_of(m, elem_keys))
                .collect();
        }
        if !ids.is_empty() {
            break;
        }
    }
    if ids.is_empty() {
        ids.extend(one_of(request, elem_keys));
    }
    ids.sort_unstable();
    ids.dedup();
    ids
}

const COACH_KEYS: [&str; 2] = ["coach_unique_id", "coach_id"];
const CARD_KEYS: [&str; 2] = ["gameplayer_unique_id", "gameplayer_id"];

// Managers.

/// The managers `club` is offered: the catalogue in order, without the ones
/// it holds, up to `market_coaches`. CHOSEN: nothing in the client says what
/// Konami's market did with a manager once taken; it asks whether a manager
/// can still be taken (`CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE`), which
/// says a taken one goes, and the next catalogue manager takes its place so
/// the list keeps its length. A club that sells a manager is offered it again.
fn on_market(cat: &Catalogue, club: &Club17) -> Vec<i64> {
    let held = club.coach_ids();
    cat.coaches
        .iter()
        .copied()
        .filter(|id| !held.contains(id))
        .take(cat.terms.market_coaches)
        .collect()
}

/// `CMD_GET_MYCLUB_MARKET_COACHLIST`: `market_coach_list` of `coach_id`,
/// `gp`, `pes_point`, `is_locked`, and PES 2019's and PES 2020's `overall`,
/// `management`, `adaptability_rate` and `is_use_variable_formation`, then
/// the count and `now_time` and `end_time` (READ, every title's schema).
///
/// READ in PES 2019's decoder (`0x150278cb0`): the record is a map walked
/// key by key, every field optional and a missing one left at the element's
/// constructor default; `overall`, `management` and `adaptability_rate` are
/// integers, `is_locked`, `formation_data` and `is_use_variable_formation`
/// text. The values are the ones the club's own manager records carry
/// ([`COACH_OVERALL`] and the others, CHOSEN), so a manager looks the same
/// on the market and after it is bought. The two concept records and
/// `formation_data` stay out: the same fields are absent from the default
/// manager list, which PES 2019 drew on retail (OBSERVED), and PES 2021 takes
/// the formations from its own database when they are absent (READ there).
/// `end_time` is CHOSEN: `market_days` from now.
fn market_coach_list(cat: &Catalogue, club: &Club17, now: i64, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = on_market(cat, club)
        .into_iter()
        .map(|id| {
            let mut m = KvMessage::new();
            m.set_num("coach_id", id)
                .set_num("gp", cat.terms.coach_gp)
                .set_num("pes_point", 0)
                .set_text("is_locked", NO);
            if !cat.gen.flat_agents() || cat.gen.early() {
                m.set_num("adaptability", COACH_ADAPTABILITY)
                    .set_num("overall", COACH_OVERALL)
                    .set_num("management", COACH_MANAGEMENT)
                    .set_num("adaptability_rate", COACH_ADAPTABILITY_RATE)
                    .set_text("is_use_variable_formation", NO);
            }
            m
        })
        .collect();
    reply.set_num("market_coach_list_num", list.len() as i64);
    reply.set_list("market_coach_list", list);
    reply
        .set_num("now_time", now)
        .set_num("end_time", now + cat.terms.market_days * DAY);
}

/// `CMD_BUY_MYCLUB_MARKET_COACH`: charges `coach_gp`, adds the manager and
/// replies with its record under `coach`. One not on the market is
/// `ERR_REFUSED`, one held `ERR_TEAM_COACH_DUPLICATE`, one past `coaches_max`
/// `ERR_TEAM_COACH_FULL`.
fn buy_coach(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    let id = one_of(request, &COACH_KEYS).unwrap_or(0);
    if club.coach_ids().contains(&id) {
        return Err("ERR_TEAM_COACH_DUPLICATE");
    }
    if !on_market(cat, club).contains(&id) {
        return Err("ERR_REFUSED");
    }
    if club.coach_ids().len() >= cat.terms.coaches_max {
        return Err("ERR_TEAM_COACH_FULL");
    }
    charge(cat, club, request, cat.terms.coach_gp)?;
    if club.coach.is_none() {
        club.coach = Some(id);
    } else {
        club.bought.push(id);
    }
    balances(cat, club, reply);
    let mut coach = coach_record_of(club, id);
    coach.set_text("is_first", NO);
    reply.set_record("coach", coach);
    Ok(())
}

/// `CMD_SELL_MYCLUB_COACH`: pays `coach_sell_percent` of `coach_gp`. A
/// manager a squad names, or the only one the club has, is `ERR_REFUSED`
/// (CHOSEN); one not held is `ERR_NOTFOUND`.
fn sell_coach(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    let id = one_of(request, &COACH_KEYS).unwrap_or(0);
    if !club.coach_ids().contains(&id) {
        return Err("ERR_NOTFOUND");
    }
    if club.fielded_coaches.contains(&id) || club.coach_ids().len() < 2 {
        return Err("ERR_REFUSED");
    }
    let gain = cat.terms.coach_gp * cat.terms.coach_sell_percent / 100;
    club.bought.retain(|c| *c != id);
    if club.coach == Some(id) {
        club.coach = if club.bought.is_empty() {
            None
        } else {
            Some(club.bought.remove(0))
        };
    }
    club.coach_extra.remove(&id);
    club.gp = Some(club.balance(cat) + gain);
    reply
        .set_num("gain_gp", gain)
        .set_num("gp", club.balance(cat));
    Ok(())
}

/// `CMD_EXTEND_MYCLUB_COACH`: `coach_extend_gp` for `coach_extend_matches`
/// more matches; `contract_term` is the manager's new term in matches.
fn extend_coach(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    let id = one_of(request, &COACH_KEYS).unwrap_or(0);
    if !club.coach_ids().contains(&id) {
        return Err("ERR_NOTFOUND");
    }
    charge(cat, club, request, cat.terms.coach_extend_gp)?;
    *club.coach_extra.entry(id).or_insert(0) += cat.terms.coach_extend_matches;
    reply.set_num("contract_term", club.coach_matches(id));
    balances(cat, club, reply);
    Ok(())
}

/// `CMD_UPDATE_MYCLUB_COACH_CONTRACT`: the renewal a manager earns by
/// meeting its norma, here free and unconditional (see the module note).
fn update_coach(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    let id = one_of(request, &COACH_KEYS).unwrap_or(0);
    if !club.coach_ids().contains(&id) {
        return Err("ERR_NOTFOUND");
    }
    *club.coach_extra.entry(id).or_insert(0) += cat.terms.coach_extend_matches;
    reply.set_num("contract_term", club.coach_matches(id));
    Ok(())
}

// Cards.

/// The cards a request names, all held, none fielded when `unfielded`.
fn named_cards(club: &Club17, request: &KvMessage, unfielded: bool) -> Result<Vec<i64>, Refusal> {
    let ids = ids_named(
        request,
        &["gameplayer_unique_id_list", "gameplayer_id_list"],
        &CARD_KEYS,
    );
    if ids.is_empty() || ids.iter().any(|g| club.card(*g).is_none()) {
        return Err("ERR_PLAYERNOTEXIST");
    }
    if unfielded && ids.iter().any(|g| club.fielded_cards.contains(g)) {
        return Err("ERR_REFUSED");
    }
    Ok(ids)
}

/// `CMD_SELL_MYCLUB_GAMEPLAYER`: `player_sell_gp` each; a card a squad names
/// is `ERR_REFUSED` (CHOSEN).
fn sell_gameplayers(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    let ids = named_cards(club, request, true)?;
    let gain = cat.terms.player_sell_gp * ids.len() as i64;
    club.cards.retain(|c| !ids.contains(&c.gid));
    for g in &ids {
        club.card_extra.remove(g);
    }
    club.gp = Some(club.balance(cat) + gain);
    reply
        .set_num("gain_gp", gain)
        .set_num("gp", club.balance(cat));
    Ok(())
}

/// `CMD_EXTEND_MYCLUB_GAMEPLAYER`: `player_extend_gp` and `extend_matches`
/// each; `contract_term_list` carries the new term of every card in wire
/// units (`TERM_PER_MATCH` per match, INFERRED from PES 2021).
fn extend_gameplayers(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    let ids = named_cards(club, request, false)?;
    charge(
        cat,
        club,
        request,
        cat.terms.player_extend_gp * ids.len() as i64,
    )?;
    let list: Vec<KvMessage> = ids
        .iter()
        .map(|g| {
            *club.card_extra.entry(*g).or_insert(0) += cat.terms.extend_matches;
            let mut m = KvMessage::new();
            if club.gen.unique_ids() {
                m.set_num("gameplayer_unique_id", *g);
            }
            m.set_num("gameplayer_id", *g)
                .set_num("contract_term", club.card_matches(*g) * TERM_PER_MATCH);
            m
        })
        .collect();
    reply.set_list("contract_term_list", list);
    balances(cat, club, reply);
    Ok(())
}

// Agents.

/// The configured agent, whatever an operator has done to its availability.
fn agent(cat: &Catalogue, id: i64) -> Option<&crate::pes2021_myclub_config::CardAgent> {
    cat.terms.agents.iter().find(|a| a.id == id)
}

/// The agent as it is offered at `now`: price and draws as tuned, `None` when
/// it is off or outside its window.
fn offer(cat: &Catalogue, id: i64, now: i64) -> Option<crate::pes2017_myclub_tuning::Offer> {
    cat.tuning.offer(agent(cat, id)?, now)
}

/// The agent `type` of a one-player agent. READ: PES 2019's image holds the
/// four type names (`TA_SINGLE`, `SA_SINGLE`, `SA_COMP_BOX`, `SA_RANDOM_BOX`)
/// in a table of string objects built at start-up and reached by a bare
/// index (`0x143182f20`, entry stride 8, no bounds check in the accessor);
/// PES 2021 resolves its agent screens through the same four names. That an
/// absent `type` makes the client index that table with a miss is INFERRED
/// from the accessor and from the exit that followed a reply without it.
const AGENT_TYPE: &str = "SA_SINGLE";

/// `CMD_GET_MYCLUB_MARKET_AGENTLIST`. PES 2017 and PES 2018: flat records of `agent_id`,
/// `name`, `pes_point`, `gp`, `limit_count`, `use_count`. PES 2019 and 2020:
/// an `agent` record (`agent_id`, `name`, `get_player_num`,
/// `is_draw_checked`, `is_buy_gp_pes_point`) beside `pes_point`, `gp`,
/// `agent_end_time`, `limit_count`, `use_count`, plus the decoder's `type`,
/// `name_jp`, `target_level`, `bgm_id`, `uniform`, `token_list_num` and
/// `agent_token_end_time`. `limit_count` 0 is no limit
/// (INFERRED from PES 2021) and `agent_end_time` is CHOSEN, `market_days`
/// from now.
fn market_agent_list(cat: &Catalogue, club: &Club17, now: i64, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = cat
        .terms
        .agents
        .iter()
        .filter_map(|a| cat.tuning.offer(a, now))
        .map(|offer| {
            let a = &offer.agent;
            let uses = club.agent_uses.get(&a.id).copied().unwrap_or(0);
            let mut m = KvMessage::new();
            if cat.gen.flat_agents() {
                m.set_num("agent_id", a.id).set_text("name", &a.name);
                agent_labels(cat.gen, a, &mut m);
                if cat.gen.early() {
                    // READ (PES 2015's decoder, `0x177c9a2` to `0x177d4a0`): `rate` is
                    // a record whose `rate_table` is an array of numbers; sent as a
                    // number it exited the client right after the reply, and
                    // left out the Top Agent screen drew an empty list that took
                    // no input (both OBSERVED). Five entries, one per rarity as in
                    // PES 2019's draw table, white holding the whole rate: INFERRED.
                    let mut rate = KvMessage::new();
                    rate.set_num_array("rate_table", &[100_000, 0, 0, 0, 0]);
                    m.set_record("rate", rate);
                }
            } else {
                let mut tile = KvMessage::new();
                tile.set_num("agent_id", a.id)
                    .set_text("name", &a.name)
                    .set_text("name_jp", &a.name)
                    .set_text("type", AGENT_TYPE)
                    .set_num("target_level", 0)
                    .set_num("bgm_id", 0)
                    .set_num("uniform", 0)
                    .set_num("token_list_num", 0)
                    .set_num("get_player_num", a.draws)
                    .set_text("is_draw_checked", NO)
                    .set_text("is_buy_gp_pes_point", YES);
                m.set_record("agent", tile);
                let ends = offer.closes.unwrap_or(now + cat.terms.market_days * DAY);
                m.set_num("agent_end_time", ends)
                    .set_num("agent_token_end_time", ends);
            }
            m.set_num("pes_point", 0)
                .set_num("gp", a.gp)
                .set_num("limit_count", 0)
                .set_num("use_count", uses);
            m
        })
        .collect();
    reply.set_num("market_agent_list_num", list.len() as i64);
    reply.set_list("market_agent_list", list);
}

/// What PES 2015's and PES 2016's agent tiles read beyond PES 2017's: the
/// Japanese name (`name_jp`, here the same text) and `rarity` (a string in
/// a number in PES 2015 and PES 2016, which also read `type` as the class text).
/// `skill` (a string naming one of 74 skills) is sent too.
fn agent_labels(
    gen: crate::pes2017_myclub::Gen,
    a: &crate::pes2021_myclub_config::CardAgent,
    m: &mut KvMessage,
) {
    if gen.early() {
        m.set_text("name_jp", &a.name);
    }
    if let Some(class) = gen.agent_class() {
        // Both decoders read `rarity` as a number (CHOSEN: 0) and `type` as the
        // class text.
        m.set_text("type", class).set_num("rarity", 0);
        // The Specialist Field line reads `skill` as one of 74 names
        // (`0x1d314f0`, from `NO_LEAGUE` first); a missing one drew "No
        // String" (OBSERVED). CHOSEN: the first, no league.
        m.set_text("skill", "NO_LEAGUE");
    }
}

/// `CMD_GET_MYCLUB_AGENT_DRAW_RATE` (PES 2019, PES 2020; the earlier titles'
/// schemas do not read it): `main` with `rate_table` and `rate_player_num`.
///
/// READ in PES 2019's decoder (`0x14fb1d920`): `main`, `sub1` and `sub2` are
/// each an optional map of two integer arrays, copied as sent; a map that is
/// absent leaves its arrays empty, and the Signing Conditions screen then
/// divides entries that do not exist (OBSERVED: percentages such as 7235.9%
/// and 1834968.4% after a schema-only reply). Five entries, one per rarity in
/// PES 2021's table order, white first, and `rate_table` scaled to 100000
/// with steps of 100, are INFERRED from PES 2021, whose screen was read
/// (`crate::pes2021_myclub_economy::draw_rate`); PES 2019's screen was not.
///
/// CHOSEN to match the draw ([`draw`]): every player is drawn with equal
/// weight and every card carries the lowest rarity, so white holds the whole
/// rate and the player count is the players the club does not yet hold.
/// `sub1` and `sub2` stay out, as this agent draws from one table.
fn draw_rate(
    cat: &Catalogue,
    club: &Club17,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    if cat.gen.flat_agents() {
        return Ok(());
    }
    offer(cat, request.num("agent_id").unwrap_or(0), now).ok_or("ERR_REFUSED")?;
    let pool = cat
        .players
        .keys()
        .filter(|g| club.card(**g).is_none())
        .count() as i64;
    let mut main = KvMessage::new();
    main.set_num_array("rate_table", &[WHOLE_RATE, 0, 0, 0, 0])
        .set_num_array("rate_player_num", &[pool, 0, 0, 0, 0]);
    reply.set_record("main", main);
    Ok(())
}

/// What `rate_table` sums to: 100.0% on the draw rate screen (INFERRED from
/// PES 2021).
pub const WHOLE_RATE: i64 = 100_000;

/// `CMD_GET_MYCLUB_AGENTLIST` (PES 2017 only): the agents held, with their
/// `count`.
fn held_agent_list(cat: &Catalogue, club: &Club17, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = club
        .agents
        .iter()
        .filter(|(_, n)| **n > 0)
        .filter_map(|(id, n)| Some((agent(cat, *id)?, *n)))
        .map(|(a, n)| {
            let mut m = KvMessage::new();
            m.set_num("agent_id", a.id)
                .set_text("name", &a.name)
                .set_num("count", n);
            agent_labels(cat.gen, a, &mut m);
            m
        })
        .collect();
    reply.set_num("agent_list_num", list.len() as i64);
    reply.set_list("agent_list", list);
}

/// `CMD_BUY_MYCLUB_MARKET_AGENT` (PES 2017, PES 2018): charge, hold one more.
fn buy_agent(
    cat: &Catalogue,
    club: &mut Club17,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    let id = request.num("agent_id").unwrap_or(0);
    let price = offer(cat, id, now).ok_or("ERR_REFUSED")?.agent.gp;
    charge(cat, club, request, price)?;
    *club.agents.entry(id).or_insert(0) += 1;
    reply.set_num("lose_pes_point", 0);
    balances(cat, club, reply);
    Ok(())
}

/// A deterministic pick of a player the club does not hold: a fixed mix of
/// the club's draw counter and `seed`, over the catalogue's players in id
/// order (CHOSEN, like `Catalogue::pick`'s mix). `None` when the club holds
/// every player.
fn draw(cat: &Catalogue, club: &mut Club17, seed: i64) -> Option<i64> {
    let mut pool: Vec<i64> = cat
        .players
        .keys()
        .copied()
        .filter(|g| club.card(*g).is_none())
        .collect();
    pool.sort_unstable();
    if pool.is_empty() {
        return None;
    }
    club.draws += 1;
    let n = (seed ^ club.draws.wrapping_mul(0x2545_F491)) as u64;
    let i = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
    let gid = pool[i as usize % pool.len()];
    club.cards.push(Card {
        gid,
        number: 0,
        games: 0,
        goals: 0,
        assists: 0,
    });
    Some(gid)
}

/// `CMD_USE_MYCLUB_AGENT`. PES 2017 and PES 2018 consume a held agent and draws one
/// player, replied as the nested `gameplayer` (the schema has room for one).
/// PES 2019 and 2020 charge the agent's GP and draw `draws` players, replied
/// as `gameplayer_list`.
fn use_agent(
    cat: &Catalogue,
    pid: i64,
    club: &mut Club17,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), Refusal> {
    // PES 2015's request names the agent in `agent_list`, an array of ids with
    // `agent_list_num`, and has no `agent_id` (OBSERVED, and READ in its
    // schema). PES 2016's schema sends `agent_list` as records that hold an
    // `agent_id` (READ, not yet observed). The reply holds one `gameplayer`,
    // so the first agent is used.
    let id = request.num("agent_id").unwrap_or_else(|| {
        let from_ids = request
            .array("agent_list")
            .and_then(|ids| ids.iter().find_map(KvValue::as_i64));
        let from_records = request
            .list("agent_list")
            .and_then(|rows| rows.iter().find_map(|r| r.num("agent_id")));
        from_ids.or(from_records).unwrap_or(0)
    });
    let flat = cat.gen.flat_agents();
    // A flat agent was paid for when it was bought, so taking it off the
    // market does not take it from a club that holds one.
    let a = if flat {
        agent(cat, id).cloned().ok_or("ERR_REFUSED")?
    } else {
        offer(cat, id, now).ok_or("ERR_REFUSED")?.agent
    };
    let draws = if flat { 1 } else { a.draws.max(1) };
    if club.cards.len() + draws as usize > INVENTORY_MAX as usize {
        return Err("ERR_TOOMANYRECORDS");
    }
    if flat {
        match club.agents.get_mut(&id) {
            Some(n) if *n > 0 => *n -= 1,
            _ => return Err("ERR_REFUSED"),
        }
    } else {
        charge(cat, club, request, a.gp)?;
    }
    let mut drawn = Vec::new();
    for k in 0..draws {
        let gid =
            draw(cat, club, pid ^ id.wrapping_mul(7919).wrapping_add(k)).ok_or("ERR_REFUSED")?;
        drawn.push(gid);
    }
    *club.agent_uses.entry(id).or_insert(0) += 1;
    let records: Vec<KvMessage> = drawn
        .iter()
        .filter_map(|g| club.card(*g))
        .map(|c| card_record_of(club, c))
        .collect();
    if flat {
        if let Some(first) = records.into_iter().next() {
            reply.set_record("gameplayer", first);
        }
    } else {
        reply.set_num("gameplayer_list_num", records.len() as i64);
        reply.set_list("gameplayer_list", records);
    }
    balances(cat, club, reply);
    Ok(())
}
