//! PES 2021's eFootball point exchange: myClub's Store in its in-game
//! currency. `docs/pes2021-community-myclub.md`, "The eFootball point store".
//!
//! # What was read
//!
//! - The store category screen (`MenuOnlineMyClubStoreTypeSelect`,
//!   `0x140d2e850`) disables the eFootball point category when either flag of
//!   `CMD_GET_KONAMIID_FUNCTIONAL_BLOCKADE` is set, when its commands fail, or
//!   when the client's region setting is `US` (the string compared at
//!   `0x14275c144`). The category leads straight to
//!   `eFootballPoint/MenuStoreList` (flow `MenuStoreCategoryList`), with no
//!   Konami ID cooperation check on the way.
//! - The list is `CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST`, requested by the
//!   category screen's constructor (`0x140d5a7e0`), decoder `0x141bd4d60`:
//!   `store_list[{product_id, name, name_jp, title, body, price, entity_id,
//!   player_level, player_level_limit, contract_term, team_id, present_type,
//!   item{...}, receipt_deadline, count, limit_count, use_count}]`.
//! - The exchange process (`OnlineMyClubExchangeEFootballPoint`,
//!   `0x1413f5870`) asks `CmdGetEFootballPoint`, shows a confirmation worded
//!   by the product's present type (`RENTAL_PLAYER` and `PLAYER` by the
//!   player's name, `ITEM` by its item type, `UNIFORM`), sends
//!   `CmdExchangeEFootballPoint`, and on success refetches what the product
//!   changed: `CmdGetMyclubGameplayerlist` for a player, then leaves by
//!   `exchange_player` and shows the newest card whose `gameplayer_id` is the
//!   product's `entity_id`; `CmdGetMyclubItemlist` for an item;
//!   `CmdGetMyclubUserInfo` for a uniform. So an exchange is given at once,
//!   not through the present box, and a player product names its player.
//!
//! # What is CHOSEN
//!
//! The products (`[[myclub.store]]`, `PLAYER`, `RENTAL_PLAYER` or `ITEM`), the
//! refusals by the client's own names, INFERRED to fit by name:
//! `ERR_INSUFFICIENT_EFP_POINT` (myClub's error table, `0x1438027f8`) when
//! the balance is short, `ERR_ENABLE_BUY_NUM` past `limit`, `ERR_REFUSED` for
//! a product not open, `ERR_TOOMANYRECORDS` for a card that does not fit; and
//! `receipt_deadline` the product's `closes`, Unix seconds.

use pes_proto::KvMessage;

use crate::pes2021_myclub_book::{Book, Economy, Origin};
use crate::pes2021_myclub_config::ProductConfig;
use crate::pes2021_myclub_economy::wire_term;
use crate::pes2021_myclub_presents::{
    apply, from_config, item_record, FAIL_FULL, ITEM, PLAYER, RENTAL_PLAYER,
};

fn open(p: &ProductConfig, now: i64) -> bool {
    p.opens.is_none_or(|o| now >= o.0) && p.closes.is_none_or(|c| now < c.0)
}

/// `CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST`: the products open now.
pub fn store_list(econ: &Economy, book: &Book, now: i64, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let list: Vec<KvMessage> = econ
        .products()
        .iter()
        .filter(|p| open(p, now))
        .map(|p| {
            let present = from_config(cat, &p.present, Origin::Grant, 0, 0);
            let mut m = KvMessage::new();
            m.set_num("product_id", p.product_id)
                .set_text("name", &p.name)
                .set_text(
                    "title",
                    if p.title.is_empty() {
                        &p.name
                    } else {
                        &p.title
                    },
                )
                .set_text("body", &p.body)
                .set_num("price", p.price)
                .set_num("entity_id", present.entity);
            if present.kind == PLAYER || present.kind == RENTAL_PLAYER {
                let cap = cat
                    .config
                    .levels
                    .cap
                    .get(crate::pes2021_myclub_economy::rarity_of(
                        cat,
                        present.entity,
                    ));
                m.set_num("player_level", present.level)
                    .set_num("player_level_limit", cap)
                    .set_num("contract_term", wire_term(present.term));
                if let Some(team) = cat.players.get(&present.entity).and_then(|e| e.team_id) {
                    m.set_num("team_id", team);
                }
            }
            m.set_text("present_type", &p.present.present_type);
            if present.kind == ITEM {
                m.set_record(
                    "item",
                    item_record(
                        cat,
                        present.item_type,
                        present.item_variation,
                        present.count,
                    ),
                );
            }
            if let Some(c) = p.closes {
                m.set_num("receipt_deadline", c.0);
            }
            m.set_num("count", present.count)
                .set_num("limit_count", p.limit.max(0))
                .set_num(
                    "use_count",
                    book.store_uses.get(&p.product_id).copied().unwrap_or(0),
                );
            m
        })
        .collect();
    reply.set_num("store_list_num", list.len() as i64);
    reply.set_list("store_list", list);
}

/// `CMD_EXCHANGE_E_FOOTBALL_POINT` (HTTP, kind `KONAMIID_API`): charge, give
/// the product, answer the balance left (`e_football_point_num`).
pub fn exchange(
    econ: &Economy,
    book: &mut Book,
    product_id: i64,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let products = econ.products();
    let p = products
        .iter()
        .find(|p| p.product_id == product_id && open(p, now))
        .ok_or("ERR_REFUSED")?;
    let used = book.store_uses.get(&p.product_id).copied().unwrap_or(0);
    if p.limit > 0 && used >= p.limit {
        return Err("ERR_ENABLE_BUY_NUM");
    }
    if book.wallet.efp < p.price {
        return Err("ERR_INSUFFICIENT_EFP_POINT");
    }
    let present = from_config(cat, &p.present, Origin::Grant, 0, 0);
    if apply(econ, book, &present, now) == FAIL_FULL {
        return Err("ERR_TOOMANYRECORDS");
    }
    book.wallet.efp -= p.price;
    book.store_uses.insert(p.product_id, used + 1);
    book.ledger(
        cat.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("E_FOOTBALL_POINT", p.product_id, p.price),
    );
    reply.set_num("e_football_point_num", book.wallet.efp);
    Ok(())
}
