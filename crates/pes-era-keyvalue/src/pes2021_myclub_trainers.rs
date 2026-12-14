//! PES 2021's myClub trainers: a card converted into a trainer, and trainers
//! and special trainer items spent as experience on another card.
//! `docs/pes2021-community-myclub.md`, "Trainers".
//!
//! # What was read
//!
//! - `base_player_info`, the record every staff command carries, is twelve
//!   keys (READ, request builder `0x141cb54d0` writing one 0xa8-byte client
//!   record, made by `0x1410d1020`): `gameplayer_unique_id`,
//!   `gameplayer_base_id`, `gameplayer_id`, `gameplayer_level`,
//!   `registared_position` (text), `position` (array of text),
//!   `stronger_foot` (text), `overall`, `ability` (array of numbers),
//!   `play_style` (text), `nation_id`, `club_team_id`. The replies decode the
//!   same record (`0x141cb6570`, `0x141cbc390`, twelve keys).
//! - `CMD_CREATE_MYCLUB_STAFF` sends `player_info_list` (one such record per
//!   card) and `is_use_cloud_match`, and reads
//!   `staff_info_list[{id, base_player_info, base_exp}]` (`0x141cb6570`; `id`
//!   and `base_exp` 32-bit). Its handler (`0x1410d1ac0`) adds each trainer
//!   and removes from its own member list the card whose
//!   `base_player_info.gameplayer_unique_id` the reply names, so the reply
//!   must echo the converted cards' ids.
//! - `CMD_GET_MYCLUB_STAFF_LIST` sends a `player_info` (the card being
//!   trained) and reads `staff_list_num`, `staff_list[...]` as above; its
//!   handler (`0x1410d3030`) replaces the client's trainer list.
//! - `CMD_USE_MYCLUB_STAFF` sends `player_info`, `staff_info_list` and
//!   `use_item_list[{item_variation (text), count}]` (`0x141cbdf20`). Its
//!   handler (`0x1410d39c0`) finds the card by the reply's
//!   `gameplayer_unique_id` and writes `exp_info_post`'s level values,
//!   parameters, `sell_gp`, `contract_gp` and `contract_pes_point` into it,
//!   keeps `traning_result` for the result screen, and takes the counts it
//!   sent off its own `SPECIAL_TRAINING_COACH` items of variations 1 to 3.
//! - The client's error table names `ERR_PLAYER_PROTECTED`,
//!   `ERR_TEAM_MEMBER_LACK` and `ERR_TEAM_STAFF_FULL` for creating, and
//!   `ERR_INSUFFICIENT_ITEM` and `ERR_PLAYER_LEVEL_MAX` for using (READ,
//!   `0x1428ac1e0`, `0x1428b0020`); which case each covers is INFERRED by
//!   name.
//!
//! # What is CHOSEN
//!
//! A trainer's experience (`[myclub.trainers]`, by the converted card's
//! rarity and level), the trainer limit, the special items' experience, that
//! `base_exp` does not depend on the card being trained, that a card in a
//! squad is refused with `ERR_TEAM_MEMBER_LACK` and a loan with
//! `ERR_REFUSED`, and that each use counts once for the `TRAINING_PLAYER`
//! achievement.
//!
//! `exp_info_pre` and `exp_info_post` carry the card's 108 `parameters`
//! and the same 108 as `enhanced_parameters`
//! (`crate::pes2021_myclub_economy::card_parameters`): the handler zeroes
//! both staged records, applies each array (`0x14102ccb0`, only at exactly
//! 108 values) and copies the post record into the card whether or not one
//! came (READ, `0x1410d39c0`), so without them the result screen and the
//! card showed zero abilities. It stages `enhanced_parameters` the same way
//! (`+0x3420`, applied only when sent) and copies that into the card's
//! second record (`+0x1e4`) unconditionally, so a reply without it left the
//! second record zero while the first was right (READ). OBSERVED 2026-10-05:
//! the members list and the result screen showed a trained card at 82 and
//! Squad Management at 40, which is what reading the second record would
//! show (INFERRED that Squad Management reads it). Abilities do not grow with level here
//! (CHOSEN, see `card_parameters`), so the two arrays are the same and
//! `traning_result` (one entry of 25 deltas per level gained, added onto the
//! pre record by `0x140d697e0`) is left out: it would be all zeros.

use pes_proto::{KvMessage, KvValue};

use crate::pes2021_myclub_book::{plain_word, Book, Economy, Trainer};
use crate::pes2021_myclub_catalogue::{index_of, Catalogue, ITEM_TYPES, ITEM_VARIATIONS};
use crate::pes2021_myclub_economy::{card_parameters, level_info, level_of, rarity_of, renewal};

fn elements(request: &KvMessage, key: &str) -> Vec<KvMessage> {
    match request.get(key) {
        Some(KvValue::List(l)) => l.clone(),
        Some(KvValue::Record(r)) => vec![r.clone()],
        _ => Vec::new(),
    }
}

fn texts(m: &KvMessage, key: &str) -> Vec<String> {
    match m.get(key) {
        Some(KvValue::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str())
            .map(plain_word)
            .filter(|w| !w.is_empty())
            .collect(),
        Some(KvValue::Text(t)) => vec![plain_word(t)]
            .into_iter()
            .filter(|w| !w.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn numbers(m: &KvMessage, key: &str) -> Vec<i64> {
    match m.get(key) {
        Some(KvValue::Array(a)) => a.iter().filter_map(|v| v.as_i64()).collect(),
        Some(KvValue::Number(_)) => m.num(key).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// `SPECIAL_TRAINING_COACH`'s index in the item table.
fn special_item() -> i64 {
    index_of(&ITEM_TYPES, "SPECIAL_TRAINING_COACH").expect("in the table")
}

/// The experience of a special trainer item of `variation` (1 to 3).
pub fn item_exp(cat: &Catalogue, variation: i64) -> i64 {
    match variation {
        1..=3 => cat.config.trainers.item_exp[variation as usize - 1],
        _ => 0,
    }
}

/// `base_player_info` as the replies read it (module note).
fn base_player_info(t: &Trainer) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("gameplayer_unique_id", t.uid)
        .set_num("gameplayer_base_id", t.base_id)
        .set_num("gameplayer_id", t.gid)
        .set_num("gameplayer_level", t.level);
    if !t.registered_position.is_empty() {
        m.set_text("registared_position", &t.registered_position);
    }
    if !t.positions.is_empty() {
        let p: Vec<&str> = t.positions.iter().map(String::as_str).collect();
        m.set_text_array("position", &p);
    }
    if !t.foot.is_empty() {
        m.set_text("stronger_foot", &t.foot);
    }
    m.set_num("overall", t.overall);
    if !t.ability.is_empty() {
        m.set_num_array("ability", &t.ability);
    }
    if !t.play_style.is_empty() {
        m.set_text("play_style", &t.play_style);
    }
    m.set_num("nation_id", t.nation)
        .set_num("club_team_id", t.club);
    m
}

fn staff_record(t: &Trainer) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("id", t.id)
        .set_record("base_player_info", base_player_info(t))
        .set_num("base_exp", t.exp);
    m
}

/// `CMD_GET_MYCLUB_STAFF_LIST` (READ, `0x141cbc390`): every trainer held.
pub fn staff_list(book: &Book, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = book.trainers.iter().map(staff_record).collect();
    reply.set_num("staff_list_num", list.len() as i64);
    reply.set_list("staff_list", list);
}

/// `CMD_CREATE_MYCLUB_STAFF` (READ, `0x141cb6570`): each named card becomes a
/// trainer and leaves the inventory.
pub fn create(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    in_squads: &[i64],
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let infos = elements(request, "player_info_list");
    let mut uids: Vec<i64> = infos
        .iter()
        .filter_map(|i| i.num("gameplayer_unique_id"))
        .collect();
    uids.sort_unstable();
    uids.dedup();
    if uids.is_empty() || uids.len() != infos.len() || uids.iter().any(|u| book.card(*u).is_none())
    {
        return Err("ERR_PLAYERNOTEXIST");
    }
    if uids
        .iter()
        .any(|u| book.card(*u).is_some_and(|c| c.protected))
    {
        return Err("ERR_PLAYER_PROTECTED");
    }
    if uids.iter().any(|u| book.card(*u).is_some_and(|c| c.rental)) {
        return Err("ERR_REFUSED");
    }
    if uids.iter().any(|u| in_squads.contains(u)) {
        return Err("ERR_TEAM_MEMBER_LACK");
    }
    if book.trainers.len() + uids.len() > cat.config.trainers.max {
        return Err("ERR_TEAM_STAFF_FULL");
    }
    let t = &cat.config.trainers;
    let mut list = Vec::new();
    for info in &infos {
        let uid = info.num("gameplayer_unique_id").expect("counted above");
        let card = book.card(uid).expect("owned").clone();
        let level = level_of(cat, &card).level;
        let exp = t.exp.get(rarity_of(cat, card.gid)) + t.exp_per_level * (level - 1);
        let trainer = Trainer {
            id: book.next_trainer.max(1),
            uid,
            base_id: info.num("gameplayer_base_id").unwrap_or(0),
            gid: card.gid,
            level,
            overall: cat
                .players
                .get(&card.gid)
                .map_or(cat.config.default_overall, |p| p.overall),
            nation: info.num("nation_id").unwrap_or(0),
            club: info.num("club_team_id").unwrap_or(0),
            exp,
            registered_position: info
                .text("registared_position")
                .map(plain_word)
                .unwrap_or_default(),
            positions: texts(info, "position"),
            foot: info
                .text("stronger_foot")
                .map(plain_word)
                .unwrap_or_default(),
            ability: numbers(info, "ability"),
            play_style: info.text("play_style").map(plain_word).unwrap_or_default(),
        };
        book.next_trainer = trainer.id + 1;
        book.ledger(
            cat.config.history_keep,
            now,
            "CONVERSION",
            ("STAFF", trainer.id, 1),
            ("PLAYER", card.gid, 1),
        );
        list.push(staff_record(&trainer));
        book.trainers.push(trainer);
    }
    book.cards.retain(|c| !uids.contains(&c.uid));
    reply.set_list("staff_info_list", list);
    Ok(())
}

/// `CMD_USE_MYCLUB_STAFF` (READ, `0x141cbfb70`): the named trainers and
/// special trainer items spent as experience on one card.
pub fn use_staff(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let uid = request
        .record("player_info")
        .and_then(|p| p.num("gameplayer_unique_id"))
        .or_else(|| request.num("gameplayer_unique_id"));
    let Some(card) = uid.and_then(|u| book.card(u)).cloned() else {
        return Err("ERR_PLAYERNOTEXIST");
    };
    let mut ids: Vec<i64> = elements(request, "staff_info_list")
        .iter()
        .filter_map(|s| s.num("id"))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids
        .iter()
        .any(|id| !book.trainers.iter().any(|t| t.id == *id))
    {
        return Err("ERR_PLAYERNOTEXIST");
    }
    let special = special_item();
    let mut items = Vec::new();
    for e in elements(request, "use_item_list") {
        let count = e.num("count").unwrap_or(0);
        if count <= 0 {
            continue;
        }
        let variation = e
            .text("item_variation")
            .and_then(|v| index_of(&ITEM_VARIATIONS, v))
            .unwrap_or(0);
        if !(1..=3).contains(&variation) {
            return Err("ERR_INSUFFICIENT_ITEM");
        }
        items.push((variation, count));
    }
    for v in 1..=3 {
        let wanted: i64 = items
            .iter()
            .filter(|(iv, _)| *iv == v)
            .map(|(_, n)| n)
            .sum();
        if wanted > book.items.get(&(special, v)).copied().unwrap_or(0) {
            return Err("ERR_INSUFFICIENT_ITEM");
        }
    }
    if ids.is_empty() && items.is_empty() {
        return Err("ERR_REFUSED");
    }
    let before = level_of(cat, &card);
    if before.level >= before.cap {
        return Err("ERR_PLAYER_LEVEL_MAX");
    }
    let gain: i64 = book
        .trainers
        .iter()
        .filter(|t| ids.contains(&t.id))
        .map(|t| t.exp)
        .sum::<i64>()
        + items
            .iter()
            .map(|(v, n)| item_exp(cat, *v) * n)
            .sum::<i64>();
    let cap = cat.exp_at_cap(before.cap);
    let added = (card.exp + gain).min(cap) - card.exp;
    book.trainers.retain(|t| !ids.contains(&t.id));
    for (v, n) in &items {
        let held = book.items.entry((special, *v)).or_insert(0);
        *held -= n;
        if *held <= 0 {
            book.items.remove(&(special, *v));
        }
        book.ledger(
            cat.config.history_keep,
            now,
            "CONSUMPTION",
            ("", 0, 0),
            ("ITEM", special * 10 + v, *n),
        );
    }
    for id in &ids {
        book.ledger(
            cat.config.history_keep,
            now,
            "CONSUMPTION",
            ("", 0, 0),
            ("STAFF", *id, 1),
        );
    }
    let card = {
        let c = book.card_mut(card.uid).expect("owned");
        c.exp += added;
        c.clone()
    };
    let after = level_of(cat, &card);
    let (renew_gp, renew_coins) = renewal(cat, &card);
    let mut pre = level_info(&before, card.add_skill);
    let mut post = level_info(&after, card.add_skill);
    if let Some(p) = card_parameters(cat, &card) {
        for staged in [&mut pre, &mut post] {
            staged
                .set_num_array("parameters", &p)
                .set_num_array("enhanced_parameters", &p);
        }
    }
    reply
        .set_num("gameplayer_unique_id", card.uid)
        .set_num("exp_added", added)
        .set_record("exp_info_pre", pre)
        .set_record("exp_info_post", post)
        .set_num(
            "sell_gp",
            if card.rental {
                0
            } else {
                cat.config.contracts.sell_gp.get(rarity_of(cat, card.gid))
            },
        )
        .set_num("contract_gp", renew_gp)
        .set_num("contract_pes_point", renew_coins);
    crate::pes2021_myclub_achievements::progress(econ, book, "TRAINING_PLAYER", 1);
    Ok(())
}
