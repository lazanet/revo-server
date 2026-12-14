//! PES 2021 myClub's Trade: three duplicate cards of one rarity exchanged for
//! a player of that rarity. `docs/pes2021-community-myclub.md`, "Trades", is
//! the design.
//!
//! # What was read
//!
//! - The PC client sends both commands: the trade list process
//!   (`0x1413e6640`) creates `CmdGetMyclubProcurableGameplayerlistRarity`, and
//!   the confirmation process (`0x1413e9400`) creates
//!   `CmdTradeMyClubGameplayer`, by name, as every command is created.
//! - `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY`'s request
//!   (`0x14110fd50`) sends the selected cards' rarity as a spelling of table
//!   `0x143801da0` (`PLAYER_RARITY_WHITE` ... `PLAYER_RARITY_BLACK`); its
//!   reply (decoder `0x141dbb1b0`) is the agent list's
//!   `gameplayer_list[{gameplayer_id, level_limit, team_id, is_draw}]`.
//! - `CMD_TRADE_MYCLUB_GAMEPLAYER`'s request (`0x1410d8980`) sends up to three
//!   of the player's cards as `my_player_trade_list` and the chosen player as
//!   `target_trade_player`; the reply handler (`0x1410d8a80`) removes the
//!   three cards from the client's own list and adds the reply's
//!   `gameplayer{card}`. On `NOERR` the process sets GP achievement bit
//!   `0x111`.
//! - The client's words (English text pack): "You can exchange three
//!   duplicate cards for another card of the same rarity as the duplicates.
//!   Rarities must be identical for the exchange to be possible." and
//!   "*Signings begin at Lv.1." READ.
//!
//! # What is CHOSEN
//!
//! A duplicate is a card whose player the club holds more than once; the
//! three offered must be duplicates of one rarity, held, and neither loaned,
//! locked nor in a squad. The trade pool is `[myclub.trades] pool`, or every
//! player in the database, of the asked rarity, at most
//! `crate::pes2021_myclub_economy::PROCURABLE_MAX`. That the request lists
//! card unique ids (plain or in records) and the target by `gameplayer_id`
//! is INFERRED from the request builder's sources; both shapes are read.

use pes_proto::{KvMessage, KvValue};

use crate::pes2021_myclub_book::{Book, Economy, Source};
use crate::pes2021_myclub_catalogue::{Catalogue, Rarity};
use crate::pes2021_myclub_economy::{card_record, elements, rarity_of, uid_in, NO, PROCURABLE_MAX};

/// Cards a trade takes (READ, the client's text and its three selection
/// slots).
pub const OFFERED: usize = 3;

/// The trade pool of one rarity, in `gameplayer_id` order.
pub fn pool(cat: &Catalogue, rarity: Rarity) -> Vec<i64> {
    let named = cat
        .pools
        .get(&cat.config.trades.pool)
        .filter(|_| !cat.config.trades.pool.is_empty());
    let mut ids: Vec<i64> = match named {
        Some(ids) => ids.clone(),
        None => cat.players.keys().copied().collect(),
    };
    ids.retain(|gid| rarity_of(cat, *gid) == rarity);
    ids.sort_unstable();
    ids.dedup();
    ids.truncate(PROCURABLE_MAX);
    ids
}

/// `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY` (`rarity`).
pub fn procurable(econ: &Economy, request: &KvMessage, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let list: Vec<KvMessage> = request
        .text("rarity")
        .and_then(Rarity::parse)
        .map(|r| pool(cat, r))
        .unwrap_or_default()
        .into_iter()
        .map(|gid| {
            let mut m = KvMessage::new();
            m.set_num("gameplayer_id", gid).set_num(
                "level_limit",
                cat.config.levels.cap.get(rarity_of(cat, gid)),
            );
            if let Some(team) = cat.players.get(&gid).and_then(|p| p.team_id) {
                m.set_num("team_id", team);
            }
            m.set_text("is_draw", NO);
            m
        })
        .collect();
    reply.set_num("gameplayer_list_num", list.len() as i64);
    reply.set_list("gameplayer_list", list);
}

fn offered(request: &KvMessage) -> Vec<i64> {
    let mut uids = crate::player_settings::numbers_of(request, "my_player_trade_list");
    if uids.is_empty() {
        uids = elements(request, "my_player_trade_list")
            .iter()
            .filter_map(uid_in)
            .collect();
    }
    uids.sort_unstable();
    uids.dedup();
    uids
}

fn target(request: &KvMessage) -> Option<i64> {
    match request.get("target_trade_player")? {
        KvValue::Number(n) => Some(*n),
        KvValue::Record(r) => r.num("gameplayer_id"),
        _ => None,
    }
}

/// `CMD_TRADE_MYCLUB_GAMEPLAYER`: take the three duplicates, add the target
/// at level 1 on a fresh contract, answer it as `gameplayer{card}`.
pub fn trade(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    in_squads: &[i64],
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let uids = offered(request);
    if uids.len() != OFFERED || uids.iter().any(|u| book.card(*u).is_none()) {
        return Err("ERR_PLAYERNOTEXIST");
    }
    let cards: Vec<_> = uids.iter().filter_map(|u| book.card(*u)).cloned().collect();
    if cards.iter().any(|c| c.protected) {
        return Err("ERR_PLAYER_PROTECTED");
    }
    if cards.iter().any(|c| c.rental || in_squads.contains(&c.uid)) {
        return Err("ERR_REFUSED");
    }
    let held = |gid: i64| book.cards.iter().filter(|c| c.gid == gid).count();
    if cards.iter().any(|c| held(c.gid) < 2) {
        return Err("ERR_REFUSED");
    }
    let rarity = rarity_of(cat, cards[0].gid);
    if cards.iter().any(|c| rarity_of(cat, c.gid) != rarity) {
        return Err("ERR_REFUSED");
    }
    let gid = target(request).ok_or("ERR_PLAYER_NOTFOUND")?;
    if !pool(cat, rarity).contains(&gid) {
        return Err("ERR_PLAYER_NOTFOUND");
    }
    for c in &cards {
        book.ledger(
            cat.config.history_keep,
            now,
            "TRADE",
            ("", 0, 0),
            ("PLAYER", c.gid, 1),
        );
    }
    book.cards.retain(|c| !uids.contains(&c.uid));
    let uid = book.add_card(gid, cat.config.contracts.length, Source::Trade, now);
    book.ledger(
        cat.config.history_keep,
        now,
        "TRADE",
        ("PLAYER", gid, 1),
        ("", 0, 0),
    );
    let card = book.card(uid).expect("added").clone();
    reply.set_record("gameplayer", card_record(cat, &card));
    Ok(())
}
