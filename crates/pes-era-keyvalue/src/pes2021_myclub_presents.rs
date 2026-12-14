//! PES 2021's myClub present box: what an operator grants, what a myClub
//! match leaves, and the HTTP command that receives them.
//! `docs/pes2021-community-myclub.md` section 1.10 is the design.
//!
//! # What was read
//!
//! - A present on the wire is `{present_id, name, name_jp, title, body,
//!   entity_id, grade, skill{skill_category, skill_id}, type, player_level,
//!   contract_term, team_id, present_type, item{item_type, item_variation,
//!   item_effect_arg, count, pes_point_price}, receipt_deadline, count}`
//!   (READ, decoder `0x141c62cd0`). The client's converter (`0x141014cd0`)
//!   keeps `present_id`, `name`, `title`, `body` and `entity_id`, looks
//!   `present_type` up in table `0x143801010`, `type` in the agent types
//!   `0x143801e48`, `item_type` in `0x1438017f0` and `item_variation` in
//!   `0x143801cc8`; it keeps `grade` and the skill only for a `SCOUT`, and
//!   `player_level` and `contract_term` only for a `RENTAL_PLAYER` or a
//!   `PLAYER`. `name_jp` is dropped.
//! - `CMD_RECV_MYCLUB_PRESENT` goes over HTTP (kind `RECV_MYCLUB_PRESENT`)
//!   with `present_id` and `is_all` (READ, request `0x1410de590`). Its
//!   handler (`0x1410de6a0`) takes the received presents out of the client's
//!   own box itself, the one named or every one, then reads each
//!   `receive_result_list` element (`{item: <present>, result}`) and counts
//!   it by present type and by `result`, looked up in table `0x143802b28`:
//!   `SUCCESS_ADDED SUCCESS_EXTEND FAIL_DUPLICATE FAIL_FULL
//!   FAIL_KONAMIID_MAINTENANCE`. The receive process (`0x1413d8a90`) leaves
//!   by `return` on any top-level result but `NOERR`, refetches
//!   `CmdGetMyclubGameplayerlist` when a `PLAYER` or `RENTAL_PLAYER` was
//!   received (`0x1413d9750`), and picks its closing dialog from those counts
//!   (`0x1413d9570`).
//! - The box screen draws one row per present and its own empty message when
//!   the list holds none (READ, `0x140d0c100`, `0x140d0c3c0`).
//!
//! # What is CHOSEN
//!
//! Where presents come from (`[[myclub.presents]]`, `[[myclub.match_presents]]`,
//! and in later sections the login bonus), titles for the ones an operator
//! did not name, `receipt_deadline` as Unix seconds (INFERRED, like every
//! other time this server sends), a player present's `contract_term` in the
//! card's own unit (90 per match, INFERRED from the card record), and what a
//! duplicate does: a second manager already held extends the first's
//! contract (`SUCCESS_EXTEND`); a player may be held twice. A present that
//! does not fit stays in the box with `FAIL_FULL`.
//!
//! # The HTTP write path
//!
//! The receive arrives at the HTTP service, which cannot send the World a
//! command. [`http_answer`] changes the player's records in
//! [`PlayerSettings`] under the economy's lock, as the TCP path does, and
//! posts them to the economy's outbox ([`Economy::post`]); the player's menu
//! connection hands them to the World with its next command
//! (`crate::pes2021_myclub`). CHOSEN: until then the change lives in memory
//! only, so a crash before the player's next menu command loses it.

use pes_proto::KvMessage;

use crate::pes2021_myclub_book::{Book, Economy, HeldScout, Origin, Present, Source};
use crate::pes2021_myclub_catalogue::{
    index_of, Catalogue, ITEM_TYPES, ITEM_VARIATIONS, PRESENT_TYPES,
};
use crate::pes2021_myclub_config::PresentConfig;
use crate::pes2021_myclub_economy::{rarity_of, wire_term};
use crate::pes2021_myclub_scouts as scouts;
use crate::player_settings::PlayerSettings;

pub const SUCCESS_ADDED: &str = "SUCCESS_ADDED";
pub const SUCCESS_EXTEND: &str = "SUCCESS_EXTEND";
pub const FAIL_FULL: &str = "FAIL_FULL";

pub const GP: i64 = 1;
pub const PES_POINT: i64 = 0;
pub const COACH: i64 = 2;
pub const SCOUT: i64 = 4;
pub const RENTAL_PLAYER: i64 = 5;
pub const ITEM: i64 = 6;
pub const PLAYER: i64 = 8;
pub const E_FOOTBALL_POINT: i64 = 9;

/// The present a config entry describes, not yet in any box.
pub fn from_config(
    cat: &Catalogue,
    p: &PresentConfig,
    origin: Origin,
    origin_ref: i64,
    deadline: i64,
) -> Present {
    let kind = index_of(&PRESENT_TYPES, &p.present_type).unwrap_or(GP);
    let term = if p.contract > 0 {
        p.contract
    } else {
        cat.config.contracts.length
    };
    Present {
        id: 0,
        kind,
        entity: p.entity_id,
        count: p.count,
        level: p.level.max(1),
        term,
        grade: p.grade,
        category: scouts::category_index(&p.skill_category).unwrap_or(scouts::TEAM),
        skill_id: p.skill_id,
        item_type: index_of(&ITEM_TYPES, &p.item_type).unwrap_or(0),
        item_variation: index_of(&ITEM_VARIATIONS, &p.item_variation).unwrap_or(0),
        deadline,
        origin: origin as i64,
        origin_ref,
    }
}

/// Put a present in the box with a new id. False when the box is full.
pub fn give(cat: &Catalogue, book: &mut Book, mut present: Present) -> bool {
    if book.presents.len() >= cat.config.presents_max {
        tracing::info!(
            pid = book.pid,
            kind = present.kind,
            "myclub present box full; present not delivered"
        );
        return false;
    }
    present.id = book.wallet.next_present.max(1);
    book.wallet.next_present = present.id + 1;
    book.presents.push(present);
    true
}

/// An item's `item_effect_arg`: the matches a contract ticket adds
/// (`[myclub.contracts] length`), the experience a special trainer gives
/// (`[myclub.trainers] item_exp`; that the client reads it as that is
/// INFERRED by name), 0 for every other item. The values are CHOSEN.
pub fn item_effect(cat: &Catalogue, item_type: i64, variation: i64) -> i64 {
    match ITEM_TYPES.get(item_type as usize) {
        Some(&"EXTEND_PLAYER") => cat.config.contracts.length,
        Some(&"SPECIAL_TRAINING_COACH") => crate::pes2021_myclub_trainers::item_exp(cat, variation),
        Some(&"IMPROVE_MANAGEMENT") => cat.config.manager_items.management,
        Some(&"IMPROVE_TEAM_ADAPTABILITY_RATE") => cat.config.manager_items.familiarity,
        _ => 0,
    }
}

/// `item{...}` as presents and the item list read it.
pub fn item_record(cat: &Catalogue, item_type: i64, variation: i64, count: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_text(
        "item_type",
        ITEM_TYPES
            .get(item_type as usize)
            .copied()
            .unwrap_or("RECOVERY_ONE"),
    )
    .set_text(
        "item_variation",
        ITEM_VARIATIONS
            .get(variation as usize)
            .copied()
            .unwrap_or("NONE"),
    )
    .set_num("item_effect_arg", item_effect(cat, item_type, variation))
    .set_num("count", count)
    .set_num("pes_point_price", 0);
    m
}

/// A present's title and body. An operator grant's own, else CHOSEN by
/// where it came from.
fn words(cat: &Catalogue, p: &Present) -> (String, String) {
    let c = &cat.config;
    match p.origin {
        o if o == Origin::Grant as i64 => c
            .presents
            .iter()
            .find(|g| g.id == p.origin_ref)
            .map(|g| {
                (
                    if g.title.is_empty() {
                        "Present".to_string()
                    } else {
                        g.title.clone()
                    },
                    g.body.clone(),
                )
            })
            .unwrap_or_else(|| ("Present".into(), String::new())),
        o if o == Origin::LoginBonus as i64 => {
            (format!("Login Bonus: Day {}", p.origin_ref), String::new())
        }
        // The client's own name for these rewards (READ, text `0x230032c`).
        o if o == Origin::Weekly as i64 => {
            ("Weekly eFootball League Rewards".into(), String::new())
        }
        o if o == Origin::Auction as i64 => ("Auction".into(), String::new()),
        _ => {
            let title = c
                .match_presents
                .get(p.origin_ref as usize)
                .map(|m| m.title.clone())
                .unwrap_or_default();
            (
                if title.is_empty() {
                    "Match Reward".into()
                } else {
                    title
                },
                String::new(),
            )
        }
    }
}

/// One present as every present list reads it (READ, `0x141c62cd0`).
pub fn present_record(cat: &Catalogue, p: &Present) -> KvMessage {
    let (title, body) = words(cat, p);
    let mut m = KvMessage::new();
    m.set_num("present_id", p.id)
        .set_text("name", &title)
        .set_text("title", &title)
        .set_text("body", &body)
        .set_num("entity_id", p.entity);
    match p.kind {
        SCOUT => {
            let mut skill = KvMessage::new();
            skill
                .set_text(
                    "skill_category",
                    scouts::SKILL_CATEGORIES
                        .get(p.category as usize)
                        .copied()
                        .unwrap_or("TEAM"),
                )
                .set_num("skill_id", p.skill_id);
            m.set_num("grade", p.grade).set_record("skill", skill);
        }
        PLAYER | RENTAL_PLAYER => {
            m.set_num("player_level", p.level)
                .set_num("contract_term", wire_term(p.term));
            if let Some(team) = cat.players.get(&p.entity).and_then(|e| e.team_id) {
                m.set_num("team_id", team);
            }
        }
        COACH => {
            m.set_num("contract_term", p.term);
        }
        _ => {}
    }
    m.set_text(
        "present_type",
        PRESENT_TYPES.get(p.kind as usize).copied().unwrap_or("GP"),
    );
    if p.kind == ITEM {
        m.set_record(
            "item",
            item_record(cat, p.item_type, p.item_variation, p.count),
        );
    }
    m.set_num("receipt_deadline", p.deadline)
        .set_num("count", p.count);
    m
}

/// Experience a card needs to stand at `level`, under its cap.
fn exp_for_level(cat: &Catalogue, gid: i64, level: i64) -> i64 {
    let cap = cat.config.levels.cap.get(rarity_of(cat, gid));
    (1..level.min(cap)).map(|l| cat.exp_step(l)).sum()
}

/// Give a player what a present holds. The present itself is not touched.
pub fn apply(econ: &Economy, book: &mut Book, p: &Present, now: i64) -> &'static str {
    let cat = &econ.catalogue;
    let keep = cat.config.history_keep;
    let kind = PRESENT_TYPES.get(p.kind as usize).copied().unwrap_or("GP");
    match p.kind {
        GP => book.wallet.gp += p.count,
        PES_POINT => book.wallet.coins += p.count,
        E_FOOTBALL_POINT => book.wallet.efp += p.count,
        PLAYER | RENTAL_PLAYER => {
            if book.cards.len() + p.count as usize > cat.config.inventory_max {
                return FAIL_FULL;
            }
            let source = if p.kind == RENTAL_PLAYER {
                Source::Rental
            } else {
                Source::Present
            };
            for _ in 0..p.count {
                let uid = book.add_card(p.entity, p.term, source, now);
                let exp = exp_for_level(cat, p.entity, p.level);
                if let Some(card) = book.card_mut(uid) {
                    card.exp = exp;
                }
            }
            book.ledger(keep, now, "REWARD", (kind, p.entity, p.count), ("", 0, 0));
            return SUCCESS_ADDED;
        }
        COACH => {
            if let Some(held) = book.coaches.iter_mut().find(|h| h.cid == p.entity) {
                held.term += p.term;
                book.ledger(keep, now, "REWARD", ("COACH", p.entity, 1), ("", 0, 0));
                return SUCCESS_EXTEND;
            }
            if book.coaches.len() >= cat.config.coaches_max {
                return FAIL_FULL;
            }
            book.add_coach(p.entity, p.term, now);
        }
        SCOUT => {
            if scouts::held_total(book) + p.count > scouts::SCOUTS_MAX {
                return FAIL_FULL;
            }
            let one = match p.category {
                scouts::SPECIAL => scouts::special_scout(p.entity, p.grade),
                scouts::SPECIAL_AGENT => scouts::special_agent_scout(p.entity, p.grade),
                _ => scouts::team_scout(p.skill_id, p.grade),
            };
            scouts::add(
                book,
                HeldScout {
                    count: p.count,
                    ..one
                },
            );
        }
        ITEM => {
            *book
                .items
                .entry((p.item_type, p.item_variation))
                .or_insert(0) += p.count
        }
        _ => return FAIL_FULL,
    }
    book.ledger(keep, now, "REWARD", (kind, p.entity, p.count), ("", 0, 0));
    SUCCESS_ADDED
}

/// Drop presents past their deadline and deliver the operator grants open
/// now that this player has not had.
pub fn deliver(econ: &Economy, book: &mut Book, now: i64) {
    let cat = &econ.catalogue;
    book.presents.retain(|p| p.deadline > now);
    if !book.exists() {
        return;
    }
    for g in &cat.config.presents {
        let open = g.opens.is_none_or(|o| now >= o.0) && g.deadline.is_none_or(|d| now < d.0);
        if !open
            || book.granted.contains(&g.id)
            || !(g.pids.is_empty() || g.pids.contains(&book.pid))
        {
            continue;
        }
        let deadline = g
            .deadline
            .map_or(now + cat.config.present_days * 86_400, |d| d.0);
        if give(
            cat,
            book,
            from_config(cat, &g.present, Origin::Grant, g.id, deadline),
        ) {
            book.granted.insert(g.id);
        }
    }
}

/// The presents a finished myClub match leaves: every `[[myclub.match_presents]]`
/// whose `every` divides the player's myClub match count.
pub fn after_match(econ: &Economy, book: &mut Book, now: i64) {
    let cat = &econ.catalogue;
    let played = book.wallet.com_matches + book.wallet.online_matches;
    for (i, m) in cat.config.match_presents.iter().enumerate() {
        if played > 0 && played % m.every == 0 {
            let deadline = now + cat.config.present_days * 86_400;
            give(
                cat,
                book,
                from_config(cat, &m.present, Origin::Match, i as i64, deadline),
            );
        }
    }
}

/// `CMD_GET_MYCLUB_PRESENTLIST` (READ, `0x141c62cd0`).
pub fn present_list(econ: &Economy, book: &mut Book, now: i64, reply: &mut KvMessage) {
    deliver(econ, book, now);
    let list: Vec<KvMessage> = book
        .presents
        .iter()
        .map(|p| present_record(&econ.catalogue, p))
        .collect();
    reply.set_num("present_list_num", list.len() as i64);
    reply.set_list("present_list", list);
}

/// Receive the present named, or every one. Each received present leaves the
/// box; one that does not fit stays. Returns how many were received.
pub fn receive(
    econ: &Economy,
    book: &mut Book,
    present_id: Option<i64>,
    all: bool,
    now: i64,
    reply: &mut KvMessage,
) -> Result<usize, &'static str> {
    deliver(econ, book, now);
    let chosen: Vec<Present> = if all {
        book.presents.clone()
    } else {
        let id = present_id.unwrap_or(0);
        vec![book
            .presents
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or("ERR_NOTFOUND")?]
    };
    let mut list = Vec::new();
    let mut received = 0;
    for p in &chosen {
        let result = apply(econ, book, p, now);
        if result != FAIL_FULL {
            book.presents.retain(|q| q.id != p.id);
            received += 1;
        }
        let mut element = KvMessage::new();
        element
            .set_record("item", present_record(&econ.catalogue, p))
            .set_text("result", result);
        list.push(element);
    }
    reply.set_num("receive_result_list_num", list.len() as i64);
    reply.set_list("receive_result_list", list);
    Ok(received)
}

/// `CMD_GET_MYCLUB_LOGIN_BONUS` (READ, decoder `0x141c0c6b0`):
/// `login_bonus_list[present]`, `login_bonus_list_num`,
/// `today_bonus_number`, `is_bonus`. The client keeps the list only when
/// `is_bonus` is `YES` and the list holds something, numbers its days from 1
/// whatever `present_id` says, and takes `today_bonus_number - 1` as today's
/// tile (READ, handler `0x1410ace40`); the check process shows the screen
/// only then (`proceed`) and leaves by `skip` otherwise (READ, `0x1413ed6f0`).
/// The screen draws nine tiles, days before today's as received (READ,
/// `0x140d46e90`, `0x140d47060`).
///
/// The first request of a day (CHOSEN: a UTC day turning at
/// `[myclub.login_bonus] reset_hour`) moves the player one day along the
/// cycle, back to day 1 after the last and after a day missed or not, and
/// puts that day's present in the present box (CHOSEN).
pub fn login_bonus(econ: &Economy, book: &mut Book, now: i64, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let lb = &cat.config.login_bonus;
    if !lb.enabled || !book.exists() {
        reply.set_text("is_bonus", "NO");
        return;
    }
    let day = (now - lb.reset_hour * 3_600).div_euclid(86_400);
    let len = lb.days.len() as i64;
    let mut is_bonus = false;
    if book.wallet.login_day != day {
        let index = if book.wallet.login_day == 0 {
            0
        } else {
            (book.wallet.login_index + 1) % len
        };
        let deadline = now + cat.config.present_days * 86_400;
        if give(
            cat,
            book,
            from_config(
                cat,
                &lb.days[index as usize],
                Origin::LoginBonus,
                index + 1,
                deadline,
            ),
        ) {
            book.wallet.login_day = day;
            book.wallet.login_index = index;
            is_bonus = true;
        }
    }
    let list: Vec<KvMessage> = lb
        .days
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut p = from_config(cat, d, Origin::LoginBonus, i as i64 + 1, 0);
            p.id = i as i64 + 1;
            present_record(cat, &p)
        })
        .collect();
    reply.set_num("login_bonus_list_num", list.len() as i64);
    reply.set_list("login_bonus_list", list);
    reply
        .set_num("today_bonus_number", book.wallet.login_index + 1)
        .set_text("is_bonus", if is_bonus { "YES" } else { "NO" });
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// The economy's HTTP commands: the fields of the reply beyond `msgid` and
/// `rqid`, `result` among them, or `None` for a command it does not answer.
/// The records the command changed go to the outbox (module note).
pub fn http_answer(
    econ: &Economy,
    store: &PlayerSettings,
    msgid: &str,
    fields: &[(String, String)],
) -> Option<KvMessage> {
    if !["CMD_RECV_MYCLUB_PRESENT", "CMD_EXCHANGE_E_FOOTBALL_POINT"].contains(&msgid) {
        return None;
    }
    let refused = |result: &str| {
        let mut m = KvMessage::new();
        m.set_text("result", result);
        Some(m)
    };
    let Some(pid) = field(fields, "pid").and_then(|v| v.parse::<i64>().ok()) else {
        return refused("ERR_NOPLAYER");
    };
    let _held = econ.lock();
    let mut book = Book::load(store, pid);
    if !book.exists() {
        return refused("ERR_DATABASE");
    }
    let now = crate::competitions::now();
    let mut reply = KvMessage::new();
    reply.set_text("result", "NOERR");
    let done = if msgid == "CMD_RECV_MYCLUB_PRESENT" {
        let all = field(fields, "is_all") == Some("YES");
        let present_id = field(fields, "present_id").and_then(|v| v.parse().ok());
        receive(econ, &mut book, present_id, all, now, &mut reply).map(|n| {
            crate::pes2021_myclub_achievements::progress(econ, &mut book, "RECV_PRESENT", n as i64)
        })
    } else {
        let product = field(fields, "product_id")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        crate::pes2021_myclub_store::exchange(econ, &mut book, product, now, &mut reply)
    };
    if let Err(result) = done {
        return refused(result);
    }
    let saves = book.changes();
    if !saves.is_empty() {
        if !store.save_all(pid, &saves) {
            return refused("ERR_TOOMANYRECORDS");
        }
        econ.post(pid, saves);
    }
    Some(reply)
}

// Items: `docs/pes2021-community-myclub.md`, "Items".

/// The tickets of one item type held, every variation added up.
pub(crate) fn held(book: &Book, item_type: i64) -> i64 {
    book.items
        .iter()
        .filter(|((t, _), _)| *t == item_type)
        .map(|(_, n)| *n)
        .sum()
}

/// Take one item of `item_type`, the plainest variation first. False when
/// none is held.
pub(crate) fn take_one(book: &mut Book, item_type: i64) -> bool {
    let Some(key) = book
        .items
        .iter()
        .find(|((t, _), n)| *t == item_type && **n > 0)
        .map(|(k, _)| *k)
    else {
        return false;
    };
    let n = book.items.get_mut(&key).expect("held");
    *n -= 1;
    if *n == 0 {
        book.items.remove(&key);
    }
    true
}

/// `CMD_GET_MYCLUB_ITEMLIST` (READ, decoder `0x141c00ce0`): one element per
/// type and variation held.
pub fn item_list(econ: &Economy, book: &Book, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = book
        .items
        .iter()
        .filter(|(_, n)| **n > 0)
        .map(|((t, v), n)| item_record(&econ.catalogue, *t, *v, *n))
        .collect();
    reply.set_num("item_list_num", list.len() as i64);
    reply.set_list("item_list", list);
}

const EXTEND_PLAYER: i64 = 2;
const RECOVERY_ONE: i64 = 0;
const RECOVERY_ALL: i64 = 1;

/// `CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER` (READ, decoder `0x141c17910`): one
/// contract ticket renews one card by its `item_effect_arg` matches. The
/// handler (`0x1410afdd0`) sets the held `EXTEND_PLAYER` count to
/// `extend_ticket` and the card's `contract_term` to the one answered, so
/// `extend_ticket` is the tickets left and `contract_term` is in the card's
/// unit (READ).
pub fn extend_with_ticket(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let uid = request.num("gameplayer_unique_id").unwrap_or(0);
    if book.card(uid).is_none_or(|c| c.rental) {
        return Err("ERR_PLAYERNOTEXIST");
    }
    if !take_one(book, EXTEND_PLAYER) {
        return Err("ERR_REFUSED");
    }
    let card = book.card_mut(uid).expect("held");
    card.term += item_effect(cat, EXTEND_PLAYER, 0);
    let (gid, term) = (card.gid, card.term);
    book.ledger(
        cat.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("ITEM", EXTEND_PLAYER, 1),
    );
    crate::pes2021_myclub_achievements::progress(econ, book, "EXTEND_PLAYER_CONTRACT", 1);
    let mut contract = KvMessage::new();
    contract
        .set_num("gameplayer_unique_id", uid)
        .set_num("gameplayer_id", gid)
        .set_num("contract_term", wire_term(term));
    reply
        .set_record("contract_term", contract)
        .set_num("extend_ticket", held(book, EXTEND_PLAYER));
    Ok(())
}

/// `CMD_USE_MYCLUB_ITEM_RECOVERY` (READ, decoder `0x141ca4e10`: `pes_point`
/// alone). Condition is not modelled, so using a recovery item only spends
/// it: one `RECOVERY_ALL` for `is_all`, else one `RECOVERY_ONE` per card
/// named. Recovery items are not sold for coins here. CHOSEN, with
/// `ERR_UNUSABLE_ITEM_RECOVERY` (INFERRED by name) when the items are short.
pub fn use_recovery(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    if request.text("use_pes_point") == Some("YES") {
        return Err("ERR_REFUSED");
    }
    let (kind, n) = if request.text("is_all") == Some("YES") {
        (RECOVERY_ALL, 1)
    } else {
        let named = crate::player_settings::numbers_of(request, "gameplayer_unique_id_list")
            .len()
            .max(1) as i64;
        (RECOVERY_ONE, named)
    };
    if held(book, kind) < n {
        return Err("ERR_UNUSABLE_ITEM_RECOVERY");
    }
    for _ in 0..n {
        take_one(book, kind);
    }
    book.ledger(
        econ.catalogue.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("ITEM", kind, n),
    );
    crate::pes2021_myclub_achievements::progress(econ, book, "RECOVERY_ITEM_USE", n);
    reply.set_num("pes_point", book.wallet.coins);
    Ok(())
}
