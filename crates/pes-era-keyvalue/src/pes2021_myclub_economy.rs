//! The myClub economy's replies: cards, managers, the new club's grant, and
//! the vs COM loop. `docs/pes2021-community-myclub.md` sections 1.1, 1.2, 1.5
//! and 1.9 are the design; [`crate::pes2021_myclub`] decides when this runs
//! (only with `[myclub] enabled`) and keeps the records it changes.
//!
//! Reply nesting is READ from the client's decoders
//! (`myclub-decoders.txt`, the decode
//! address beside each function). Fields this server has no value for are
//! left out, which leaves the decoder's default. A card's
//! `level_info.parameters` and `enhanced_parameters` are sent only for a card
//! that differs from its database record (a Position Trainer's rating, see
//! [`card_parameters`]): without them the client builds the card from its
//! own database record (READ, `0x14101d600`), which is the same 108 values
//! this server reads, so leaving them out keeps every list short. Lists
//! are never sent empty; the encoder leaves an empty list out and keeps its
//! count (`pes_proto::kv2021`).

use pes_proto::{KvMessage, KvValue};

use crate::pes2021_myclub_book::{
    Book, Card, Economy, HeldCoach, LastResult, Source, COM_UID_BASE,
};
use crate::pes2021_myclub_catalogue::{Catalogue, Level, Outcome, Rarity, PROGRESS, SQUAD_SIZE};

pub const YES: &str = "YES";
pub const NO: &str = "NO";

/// A player card's `contract_term` on the wire counts 90 per match: every
/// screen shows it divided by 90 (READ: `contractPeriod_value` in the loan
/// list, `0x140d36336`; `matchesLeft_value` on the squad panel,
/// `0x140df55be`; the "contract for %d games" message, `0x1413d9f27`) and the
/// expiry check is `contract_term < 90` (READ, `0x14102f719`,
/// `0x140ddedd4`, `0x1413d3642`). This server counts whole matches and
/// converts only here. Managers' `contract_term` is not scaled: the
/// manager screens print it unconverted (READ, `managerMatchesLeft_value`,
/// `0x140ceb4d8`).
pub const CONTRACT_TERM_PER_MATCH: i64 = 90;

/// A card's matches left as `contract_term` is sent.
pub fn wire_term(matches: i64) -> i64 {
    matches * CONTRACT_TERM_PER_MATCH
}

fn yes(b: bool) -> &'static str {
    if b {
        YES
    } else {
        NO
    }
}

/// The commands the economy answers or extends. Those also in
/// `crate::pes2021_myclub::COMMANDS` keep their team and squad behaviour and
/// gain the economy's.
pub const COMMANDS: &[&str] = &[
    "CMD_GET_MYCLUB_USER_INFO",
    "CMD_SEND_MYCLUB_PROGRESS_STATUS",
    "CMD_GET_MYCLUB_DEFAULT_COACHLIST",
    "CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST",
    "CMD_CREATE_MYCLUB_TEAM",
    "CMD_RESET_MYCLUB_TEAM",
    "CMD_GET_MYCLUB_IS_FIRST_MEMBERLIST",
    "CMD_GET_MYCLUB_IS_FIRST_AGENT_MULTIPLE",
    "CMD_GET_MYCLUB_MAINMENU_INFO",
    "CMD_GET_MYCLUB_GAMEPLAYERLIST",
    "CMD_GET_MYCLUB_COACHLIST",
    "CMD_GET_MYCLUB_MAIN_SQUAD",
    "CMD_SET_MYCLUB_SQUAD_GAMEPLAYER",
    "CMD_GET_MYCLUB_VSCOM_OPPONENT",
    "CMD_SET_MYCLUB_VSCOM_GAMERESULT",
    "CMD_GET_MYCLUB_GAME_BONUS",
    "CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE",
    "CMD_GET_MYCLUB_COM_MATCH_INFO",
    "CMD_SEND_MYCLUB_MATCH_RATING",
    "CMD_EXTEND_MYCLUB_GAMEPLAYER",
    "CMD_SELL_MYCLUB_GAMEPLAYER",
    "CMD_SET_MYCLUB_PROTECTED_ENABLE",
    "CMD_SET_MYCLUB_PROTECTED_DISABLE",
    "CMD_GET_MYCLUB_MARKET_COACHLIST",
    "CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE",
    "CMD_BUY_MYCLUB_MARKET_COACH",
    "CMD_EXTEND_MYCLUB_COACH",
    "CMD_SELL_MYCLUB_COACH",
    "CMD_GET_MYCLUB_MARKET_AGENTLIST",
    "CMD_GET_MYCLUB_AGENT_DRAW_RATE",
    "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST",
    "CMD_GET_MYCLUB_COACH_CONTRACT_NORMA",
    "CMD_USE_MYCLUB_AGENT",
    "CMD_GET_MYCLUB_SCOUTLIST",
    "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_SCOUT",
    "CMD_GET_MYCLUB_PROCURABLE_SCOUTLIST_GAMEPLAYER",
    "CMD_USE_MYCLUB_SCOUT",
    "CMD_SELL_MYCLUB_SCOUT",
    "CMD_GET_MYCLUB_PRESENTLIST",
    "CMD_GET_MYCLUB_LOGIN_BONUS",
    "CMD_GET_MYCLUB_ACHIEVEMENTLIST",
    "CMD_RECV_MYCLUB_ACHIEVEMENT_BONUS",
    "CMD_SET_MYCLUB_ACHIEVEMENT",
    "CMD_SEND_MYCLUB_READ_ACHIEVEMENTLIST",
    "CMD_GET_MYCLUB_EFP_EXCHANGE_STORELIST",
    "CMD_GET_MYCLUB_ITEMLIST",
    "CMD_EXTEND_MYCLUB_ITEM_GAMEPLAYER",
    "CMD_USE_MYCLUB_ITEM_RECOVERY",
    "CMD_USE_MYCLUB_MANAGEMENT_ITEM",
    "CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM",
    "CMD_USE_MYCLUB_ADD_SKILL_ITEM",
    "CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM",
    "CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST_RARITY",
    "CMD_TRADE_MYCLUB_GAMEPLAYER",
    "CMD_ENTRY_MYCLUB_WEEKLY_RANKING",
    "CMD_GET_MYCLUB_WEEKLYPOINT_RESULT",
    "CMD_GET_MYCLUB_WEEKLY_RANKING_BASIC_INFO",
    "CMD_SET_GP_ACHIEVEMENT",
    "CMD_CREATE_MYCLUB_STAFF",
    "CMD_GET_MYCLUB_STAFF_LIST",
    "CMD_USE_MYCLUB_STAFF",
    "CMD_USE_MYCLUB_TACTICAL_TRAINING",
    "CMD_GET_OFFMODE_PLAYER_PARAMETERLIST",
    "CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST",
    "CMD_RENT_MYCLUB_GAMEPLAYER",
];

/// A card's rarity, from its catalogue entry's overall.
pub fn rarity_of(cat: &Catalogue, gid: i64) -> Rarity {
    cat.rarity(overall_of(cat, gid))
}

/// A card whose player has left the loaded database keeps rendering, at the
/// default overall.
fn overall_of(cat: &Catalogue, gid: i64) -> i64 {
    cat.players
        .get(&gid)
        .map_or(cat.config.default_overall, |p| p.overall)
}

pub fn level_of(cat: &Catalogue, card: &Card) -> Level {
    cat.level_of(
        card.exp,
        cat.config.levels.cap.get(rarity_of(cat, card.gid)),
    )
}

/// `level_info` (READ, decoder `0x141cae580` around `0x141cafba5`), with the
/// two parameter arrays left out (module note).
pub fn level_info(level: &Level, add_skill: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("level", level.level)
        .set_num("level_limit", level.cap)
        .set_num("exp_total", level.exp_total)
        .set_num("exp_current_level", level.into_level)
        .set_num("exp_to_next_level", (level.step - level.into_level).max(0));
    // Kept as the skill's index plus one, so 0 is none
    // (`crate::pes2021_myclub_items::use_skill`).
    if add_skill != 0 {
        m.set_num("add_skill_id", add_skill - 1);
    }
    m
}

/// A card's 108 values (`level_info.parameters`, an item reply's
/// `result_parameters`): the client's own conversion of the player's
/// database record (`pes_gamedata::pesdb::parameters`, READ), with the
/// position ratings a Position Trainer raised at the maximum. `None` for a
/// player the loaded database does not hold.
///
/// Abilities do not grow with level here (CHOSEN): the client holds no
/// growth data (READ: `0x14101d600` builds a card from its database record
/// and the server's arrays alone, with no level-dependent step, and the
/// training result screen `0x140d697e0` only adds the server's
/// `traning_result` deltas), and every card list leaves `parameters` out so
/// the client shows its database abilities at any level. Growth would have
/// to be sent on every card of every list; it is a SEAM, and with none the
/// arrays before and after training are the same.
pub fn card_parameters(cat: &Catalogue, card: &Card) -> Option<Vec<i64>> {
    let p = cat.players.get(&card.gid)?;
    let mut v: Vec<i64> = p.parameters.iter().map(|x| i64::from(*x)).collect();
    for (i, value) in v.iter_mut().enumerate().take(14).skip(1) {
        if card.positions >> i & 1 == 1 {
            *value = i64::from(pes_gamedata::pesdb::POSITION_RATING_MAX);
        }
    }
    Some(v)
}

/// `player_level_need_exp`: the experience of every level step, level 1 to 2
/// first, up to the cap. READ: the card decoder reads it as an array of
/// numbers (`0x141cafa88`) into the card's table at `+0x388`, and the
/// training preview (`0x140d07a10`, `0x140d07440`) starts from the card's
/// `exp_to_next_level` and, after each level gained from level `L`, takes
/// entry `L` (zero-based) as the next step. A bare number there left the table
/// unusable, and the preview put 500 experience at the level cap.
pub fn need_exp(cat: &Catalogue, cap: i64) -> Vec<i64> {
    (1..cap.max(1)).map(|l| cat.exp_step(l)).collect()
}

/// What renewing a card costs, in GP and in coins. CHOSEN tables, section 3.
pub fn renewal(cat: &Catalogue, card: &Card) -> (i64, i64) {
    let r = rarity_of(cat, card.gid);
    let level = level_of(cat, card).level;
    let c = &cat.config.contracts;
    (
        c.renew_gp.get(r) + c.renew_gp_per_level * (level - 1),
        c.renew_coins.get(r),
    )
}

/// One card as every `gameplayer_list` element is read (READ, `0x141cae580`).
pub fn card_record(cat: &Catalogue, card: &Card) -> KvMessage {
    let overall = overall_of(cat, card.gid);
    let rarity = cat.rarity(overall);
    let level = level_of(cat, card);
    let (renew_gp, renew_coins) = renewal(cat, card);
    let mut m = KvMessage::new();
    m.set_num("gameplayer_unique_id", card.uid)
        .set_num("gameplayer_id", card.gid)
        .set_num("games", card.games)
        .set_num("goal", card.goals)
        .set_num("assist", card.assists)
        .set_num("tiredness", 0)
        .set_num("contract_term", wire_term(card.term))
        .set_num("gameplayer_cost", cat.cost(overall))
        // The mean of what `CMD_SEND_MYCLUB_MATCH_RATING` reported, on the
        // scale it was reported in (unread).
        .set_num(
            "rating",
            if card.rating_n > 0 {
                card.rating_sum / card.rating_n
            } else {
                0
            },
        )
        .set_text("is_rental", yes(card.rental))
        .set_text("is_subscription", NO)
        .set_num(
            "sell_gp",
            if card.rental {
                0
            } else {
                cat.config.contracts.sell_gp.get(rarity)
            },
        )
        .set_num("contract_gp", renew_gp)
        .set_num("contract_pes_point", renew_coins);
    if let Some(n) = cat.players.get(&card.gid).and_then(|p| p.number) {
        m.set_num("uniform_number", n);
    }
    m.set_num_array("player_level_need_exp", &need_exp(cat, level.cap));
    let mut info = level_info(&level, card.add_skill);
    if card.positions != 0 {
        if let Some(p) = card_parameters(cat, card) {
            // Both: the Position Trainer's handler sets the rating in the
            // card's record and in its second record (`0x1410dbbf0`, the
            // converter's mode 1 on `+0x1e4`), and the card converter
            // `0x14101d600` fills the second from `enhanced_parameters`.
            info.set_num_array("parameters", &p)
                .set_num_array("enhanced_parameters", &p);
        }
    }
    m.set_record("level_info", info);
    if let Some(concept) = crate::pes2021_myclub_items::concept_record(card) {
        m.set_record("concept", concept);
    }
    m.set_text("is_protected", yes(card.protected))
        .set_num("default_overall", overall)
        .set_text("default_rarity", rarity.wire());
    if let Some(team) = cat.players.get(&card.gid).and_then(|p| p.team_id) {
        m.set_num("team_id", team);
    }
    m
}

/// One squad member as the squad lists read it (READ, `0x141ccaf20`).
///
/// The squad converter (`0x14101ddf0`) takes a member the client holds as a
/// card from that card (`0x141030640`), so its abilities come from the card
/// list; only a member it does not hold is built from this element
/// (`0x141030390`: the database record, then `parameters` over both records
/// when sent, `0x14102ccb0` only at exactly 108 values). READ. So
/// `parameters` never zeroes a member, and is sent on the same rule as a
/// card's (`card_record`): only for a card that differs from its database
/// record.
pub fn member_record(cat: &Catalogue, card: &Card) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("gameplayer_unique_id", card.uid)
        .set_num("gameplayer_id", card.gid);
    if let Some(n) = cat.players.get(&card.gid).and_then(|p| p.number) {
        m.set_num("uniform_number", n);
    }
    m.set_num("player_level", level_of(cat, card).level);
    if card.positions != 0 {
        if let Some(p) = card_parameters(cat, card) {
            m.set_num_array("parameters", &p);
        }
    }
    m.set_text("default_rarity", rarity_of(cat, card.gid).wire());
    m
}

/// One manager held (READ, `coach_list[]` in `0x141c6e6e0` and
/// `0x141c1f8e0`). The tactics (`offensive_main_concept`,
/// `defensive_main_concept`, `formation_data`) are left out on purpose: the
/// client's converters (`0x14101cb80` for a held manager, `0x14101d1a0` for
/// an offered one) take both formations from their own database entry for
/// `coach_id` when `formation_data` is empty, and apply the two concepts
/// only together with a `formation_data` they decode (READ). So an absent
/// `formation_data` gives the manager's real formations, provided `coach_id`
/// is one the client holds; an unknown id falls back to the table's empty
/// entry (`0x1414c09b0` returns `+0xd0ba90`), not to a crash.
pub fn coach_record(cat: &Catalogue, held: &HeldCoach) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("coach_unique_id", held.uid)
        .set_num("coach_id", held.cid)
        .set_num("contract_term", held.term);
    if let Some(k) = cat.coaches.get(&held.cid) {
        // CHOSEN: a manager sells for half its price and renews for a tenth.
        m.set_num("overall", k.overall)
            .set_num(
                "management",
                crate::pes2021_myclub_items::management(k, held),
            )
            .set_num(
                "adaptability_rate",
                crate::pes2021_myclub_items::familiarity(k, held),
            )
            .set_num("sell_gp", k.gp / 2)
            .set_num("contract_gp", k.gp / 10)
            .set_num("contract_pes_point", k.coins / 10);
    }
    let [division, sim, vscom] = held.points;
    m.set_num("current_point_division", division)
        .set_num("current_point_sim", sim)
        .set_num("current_point_vscom", vscom);
    m
}

/// Whether a manager has met the Contract Extension Option: any category
/// whose target is set and reached. READ: the manager screen's text for a
/// met option is "once the Contract Extension Option conditions have been
/// met in any match category" (`0x2260121`, drawn at `0x140d55df1`).
pub fn norma_met(cat: &Catalogue, held: &HeldCoach) -> bool {
    held.points
        .iter()
        .zip(cat.config.coach_norma.targets())
        .any(|(p, t)| t > 0 && *p >= t)
}

/// `CMD_GET_MYCLUB_COACH_CONTRACT_NORMA` (READ, decoder `0x141c747b0`,
/// handler `0x1410c2f40`; the request's `coach_unique_id` is the selected
/// manager, `0x1410c2ec0`). The handler copies `current_point_division`,
/// `_sim`, `_vscom` into that held manager's `+0x184`/`+0x188`/`+0x18c`,
/// the `norma_point_*` into the myClub state's `+0x3d0`/`+0x3d4`/`+0x3d8`,
/// and `is_contract_end == "YES"` into `+0x3dc`. The manager screen
/// (`0x140d55df1`) draws one bar per category, current over norma capped at
/// full, and on `+0x3dc` labels the option "Extension Agreed" (`0x2300187`)
/// with "The Contract Extension Option conditions have been met"
/// (`0x2260122`); otherwise "Locked" (`0x230012a`), and a manager whose
/// `contract_term` is 0 gets "the contract has come to an end" (`0x2260123`).
/// So `is_contract_end` is `YES` when the option is met, despite its name.
/// The targets and points are CHOSEN (`[myclub.coach_norma]`); a manager
/// this player does not hold is answered with no points.
pub fn coach_norma(econ: &Economy, book: &Book, request: &KvMessage, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let held = request
        .num("coach_unique_id")
        .and_then(|uid| book.coaches.iter().find(|k| k.uid == uid));
    let [division, sim, vscom] = held.map_or([0; 3], |k| k.points);
    let [nd, ns, nv] = cat.config.coach_norma.targets();
    reply
        .set_num("current_point_division", division)
        .set_num("current_point_sim", sim)
        .set_num("current_point_vscom", vscom)
        .set_num("norma_point_division", nd)
        .set_num("norma_point_sim", ns)
        .set_num("norma_point_vscom", nv)
        .set_text(
            "is_contract_end",
            yes(held.is_some_and(|k| norma_met(cat, k))),
        );
}

/// The category index of [`HeldCoach::points`] a vs COM match counts in.
pub const NORMA_VSCOM: usize = 2;
/// The category index a Ranked Match counts in.
pub const NORMA_DIVISION: usize = 0;

/// A finished match's Contract Extension Option points for the manager that
/// ran the main squad (CHOSEN, `[myclub.coach_norma] points`).
fn credit_coach(
    cat: &Catalogue,
    book: &mut Book,
    coach: Option<i64>,
    category: usize,
    outcome: Outcome,
) {
    let points = cat.config.coach_norma.points.get(outcome);
    if let Some(held) = coach.and_then(|uid| book.coaches.iter_mut().find(|k| k.uid == uid)) {
        held.points[category] += points;
    }
}

/// A manager offered at creation (READ, `0x141d99ce0`), free. The screen
/// shows `overall`, `management` and `adaptability_rate` from this record and
/// the name and formations from the client's own entry for `coach_id`
/// (READ, `0x14101d1a0`), which is why the id must be the client's (see
/// `pes_gamedata::pesdb::MYCLUB_COACH_ID_BIT`).
fn default_coach(cat: &Catalogue, id: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("coach_id", id)
        .set_num("gp", 0)
        .set_num("pes_point", 0);
    if let Some(k) = cat.coaches.get(&id) {
        m.set_num("overall", k.overall);
        m.set_text("is_locked", NO);
        m.set_num("management", k.management)
            .set_num("adaptability_rate", k.adaptability_rate);
    }
    m
}

/// How long a loan offer stays open. CHOSEN; that `open_date` and
/// `close_date` are Unix seconds, like every other time this server sends,
/// is INFERRED.
const RENTAL_OFFER_SECONDS: i64 = 30 * 86_400;

/// `CMD_GET_MYCLUB_DEFAULT_RENTAL_GAMEPLAYERLIST` (READ, `0x141da7cf0`):
/// `rental_gameplayer_list[{gameplayer{card}, gp, pes_point, open_date,
/// close_date}]` and `rental_gameplayer_list_num`. Each offer is a card as
/// every `gameplayer_list` renders one, on loan and free. It holds no
/// instance yet, so its `gameplayer_unique_id` is its `gameplayer_id`
/// (CHOSEN): the client sends the choice back as `rental_gameplayer_id`, a
/// value its create step looks up in the player table (READ, `0x1413d9d80`
/// state 1 through `0x1414c0e40`), so either reading of the choice lands on
/// the same player.
pub fn default_rental_list(cat: &Catalogue, now: i64, reply: &mut KvMessage) {
    let term = cat.config.starter.rental_contract;
    let list: Vec<KvMessage> = cat
        .starter_rentals
        .iter()
        .map(|gid| {
            let offer = offer_card(*gid, term, now);
            let mut m = KvMessage::new();
            m.set_record("gameplayer", card_record(cat, &offer));
            m.set_num("gp", 0)
                .set_num("pes_point", 0)
                .set_num("open_date", now)
                .set_num("close_date", now + RENTAL_OFFER_SECONDS);
            m
        })
        .collect();
    reply.set_num("rental_gameplayer_list_num", list.len() as i64);
    reply.set_list("rental_gameplayer_list", list);
}

/// A loan offer as a card: on loan, no instance yet, so its
/// `gameplayer_unique_id` is its `gameplayer_id` (see
/// [`default_rental_list`]).
fn offer_card(gid: i64, term: i64, now: i64) -> Card {
    Card {
        uid: gid,
        gid,
        exp: 0,
        term,
        games: 0,
        goals: 0,
        assists: 0,
        rating_sum: 0,
        rating_n: 0,
        protected: false,
        rental: true,
        add_skill: 0,
        source: Source::Rental as i64,
        at: now,
        positions: 0,
        concept: Vec::new(),
    }
}

/// `CMD_GET_MYCLUB_RENTAL_GAMEPLAYERLIST`, the Loan Contract market: the
/// same list as the default loans (READ, decoder `0x141daac00`:
/// `rental_gameplayer_list[{gameplayer{card}, gp, pes_point, open_date,
/// close_date}]`, `rental_gameplayer_list_num`). The handler (`0x14110c8c0`)
/// converts every offer and answers `ERR_NOTFOUND` when none was converted
/// (READ), which the screen shows as `C_NDZS_0112` (OBSERVED 2026-10-06, for
/// a bare `NOERR` and for an empty list alike), so the market always offers
/// someone (`Catalogue::loan_offers`). Prices and the offers are
/// `[myclub.loans]` (CHOSEN).
pub fn rental_market(cat: &Catalogue, now: i64, reply: &mut KvMessage) {
    let l = &cat.config.loans;
    let list: Vec<KvMessage> = cat
        .loan_offers
        .iter()
        .map(|gid| {
            let mut m = KvMessage::new();
            m.set_record(
                "gameplayer",
                card_record(cat, &offer_card(*gid, l.contract, now)),
            );
            m.set_num("gp", l.gp)
                .set_num("pes_point", l.coins)
                .set_num("open_date", now)
                .set_num("close_date", now + RENTAL_OFFER_SECONDS);
            m
        })
        .collect();
    reply.set_num("rental_gameplayer_list_num", list.len() as i64);
    reply.set_list("rental_gameplayer_list", list);
}

/// `CMD_RENT_MYCLUB_GAMEPLAYER` (`gameplayer_id`, `use_pes_point`). READ,
/// handler `0x14110e640`: the reply's `gp` and `pes_point` become the
/// header's, and `gameplayer{card}` is converted and added to the held cards.
/// A player not offered, or one a currency does not sell, is `ERR_REFUSED`;
/// a full club `ERR_TOOMANYRECORDS`, as for agents (CHOSEN).
pub fn rent(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let l = &cat.config.loans;
    let gid = request.num("gameplayer_id").unwrap_or(0);
    if !cat.loan_offers.contains(&gid) {
        return Err("ERR_REFUSED");
    }
    if book.cards.len() >= cat.config.inventory_max {
        return Err("ERR_TOOMANYRECORDS");
    }
    let coins = pays_in_coins(request);
    let price = if coins { l.coins } else { l.gp };
    if price <= 0 {
        return Err("ERR_REFUSED");
    }
    charge(book, coins, price)?;
    let uid = book.add_card(gid, l.contract, Source::Rental, now);
    book.ledger(
        cat.config.history_keep,
        now,
        "SIGN",
        ("PLAYER", gid, 1),
        (currency(coins), 0, price),
    );
    balances(book, reply);
    let card = book.card(uid).expect("just added").clone();
    reply.set_record("gameplayer", card_record(cat, &card));
    Ok(())
}

/// The starter squad: 18 catalogue ids in lineup order. From the configured
/// pool when there is one, else one club's first 18 by the database's squad
/// order (see `crate::pes2021_myclub_config::Starter`).
///
/// A member list's order is the lineup: the first 11 start, in the
/// formation's slots, and the rest are the bench; slot 0 is the goalkeeper's
/// (OBSERVED: a starter squad saved by the client with a CMF at index 0 was
/// shown with him in the goalkeeper slot, rated "GK 40", and index 11 on the
/// bench). A club's own order puts a keeper first (READ from the database:
/// in all 692 clubs of `dt80_700E` with 18 or more players, order 0 is a
/// goalkeeper, and 420 of them hold another past their 18). A pool draw is
/// arranged the same way: a goalkeeper first when the pool holds one, and any
/// other keeper drawn moved to the end of the bench (CHOSEN).
pub fn starter_ids(econ: &Economy) -> Vec<i64> {
    let cat = &econ.catalogue;
    if let Some(pool) = cat.pools.get(&cat.config.starter.pool) {
        let keeper = |id: &i64| {
            cat.players
                .get(id)
                .is_some_and(crate::pes2021_myclub_catalogue::is_goalkeeper)
        };
        let mut left = pool.clone();
        let mut out = Vec::with_capacity(SQUAD_SIZE);
        let keepers: Vec<usize> = (0..left.len()).filter(|i| keeper(&left[*i])).collect();
        if !keepers.is_empty() {
            out.push(left.swap_remove(keepers[econ.below(keepers.len())]));
        }
        while out.len() < SQUAD_SIZE && !left.is_empty() {
            out.push(left.swap_remove(econ.below(left.len())));
        }
        let (first, rest) = out.split_at(out.len().min(1));
        let (outfield, others): (Vec<i64>, Vec<i64>) = rest.iter().partition(|id| !keeper(id));
        return first
            .iter()
            .copied()
            .chain(outfield)
            .chain(others)
            .collect();
    }
    let club = cat.starter_clubs[econ.below(cat.starter_clubs.len())];
    cat.clubs[&club]
        .members
        .iter()
        .take(SQUAD_SIZE)
        .map(|(gid, _)| *gid)
        .collect()
}

/// A new club's grant: the balances, the chosen manager, the starter squad,
/// and one loan outside the squad. Returns the squad cards' and the
/// manager's unique ids.
pub fn grant_new_club(
    econ: &Economy,
    book: &mut Book,
    coach_id: Option<i64>,
    rental_id: Option<i64>,
    now: i64,
) -> (Vec<i64>, Option<(i64, i64)>) {
    let cat = &econ.catalogue;
    let c = &cat.config;
    let keep = c.history_keep;
    book.wallet.gp = c.start.gp;
    book.wallet.coins = c.start.coins;
    book.wallet.efp = c.start.efp;
    book.wallet.progress = PROGRESS[1].to_string();
    book.wallet.com_level = c.rewards.com_start.clone();
    if c.start.gp != 0 {
        book.ledger(keep, now, "REWARD", ("GP", 0, c.start.gp), ("", 0, 0));
    }
    if c.start.coins != 0 {
        book.ledger(
            keep,
            now,
            "REWARD",
            ("PES_POINT", 0, c.start.coins),
            ("", 0, 0),
        );
    }
    let squad = starter_ids(econ);
    let uids = squad
        .iter()
        .map(|gid| {
            book.ledger(keep, now, "SIGN", ("PLAYER", *gid, 1), ("", 0, 0));
            book.add_card(*gid, c.starter.contract, Source::Starter, now)
        })
        .collect();
    // The loan goes to the reserves, so the club always has one: the
    // client's first-squad tutorial asks for a swap from them (OBSERVED), with
    // the squad's goalkeeper (READ, `0x140e18790`), which is why the loans
    // offered are goalkeepers (`Catalogue::starter_rentals`).
    // No choice, a choice not offered, or one already in the squad (a
    // player can sit in a club and a national side) falls back to the first
    // offer the squad does not hold. CHOSEN.
    let free = |gid: &i64| !squad.contains(gid);
    let loan = rental_id
        .filter(|id| cat.starter_rentals.contains(id) && free(id))
        .or_else(|| cat.starter_rentals.iter().copied().find(free));
    if let Some(gid) = loan {
        book.ledger(keep, now, "SIGN", ("PLAYER", gid, 1), ("", 0, 0));
        book.add_card(gid, c.starter.rental_contract, Source::Rental, now);
    }
    // An id the client sends that is not one offered falls back to the first
    // offered, so a club never starts without a manager.
    let cid = coach_id
        .filter(|id| cat.starter_coaches.contains(id))
        .unwrap_or(cat.starter_coaches[0]);
    let term = cat
        .coaches
        .get(&cid)
        .map_or(c.contracts.length, |k| k.contract);
    let coach_uid = book.add_coach(cid, term, now);
    book.ledger(keep, now, "SIGN", ("COACH", cid, 1), ("", 0, 0));
    (uids, Some((cid, coach_uid)))
}

/// `next_status` for a reported `status`: the next value of table
/// `0x143801090`, `PROGRESS_CONTINUE_MYCLUB` at the end. CHOSEN sequence
/// (unknown U5).
pub fn next_progress(status: &str) -> &'static str {
    let at = PROGRESS
        .iter()
        .position(|p| *p == status)
        .unwrap_or(PROGRESS.len() - 1);
    PROGRESS[(at + 1).min(PROGRESS.len() - 1)]
}

/// `gameplayer_unique_id` of a list element, where it sits flat or inside
/// `gameplayer_id_info`. Request nesting is not read.
pub(crate) fn uid_in(m: &KvMessage) -> Option<i64> {
    m.num("gameplayer_unique_id").or_else(|| {
        m.record("gameplayer_id_info")
            .and_then(|r| r.num("gameplayer_unique_id"))
    })
}

pub(crate) fn elements(request: &KvMessage, key: &str) -> Vec<KvMessage> {
    match request.get(key) {
        Some(KvValue::List(l)) => l.clone(),
        Some(KvValue::Record(r)) => vec![r.clone()],
        _ => Vec::new(),
    }
}

/// `HOME`/`AWAY` from `winner_side`, which is INFERRED to read table
/// `0x143800720` (`WINNER_NONE WINNER_HOME WINNER_AWAY`); the bare side
/// spellings are accepted too.
pub fn winner(text: Option<&str>) -> Option<&'static str> {
    match text? {
        "WINNER_HOME" | "HOME" => Some("HOME"),
        "WINNER_AWAY" | "AWAY" => Some("AWAY"),
        _ => None,
    }
}

/// The other side's name.
fn opposite(side: &str) -> &'static str {
    if side == "HOME" {
        "AWAY"
    } else {
        "HOME"
    }
}

/// The player's side in a vs COM result, from its `team` list: home club
/// first, away second (OBSERVED: `[245, 174]` and `[1212, 174]` with the
/// opponent at home both times). Decided only when the opponent's club is in
/// exactly one place, so an opponent drawn from the player's own base club
/// falls back to the side this server issued.
pub fn own_side(request: &KvMessage, opponent: i64) -> Option<&'static str> {
    let teams: Vec<i64> = request
        .array("team")?
        .iter()
        .filter_map(KvValue::as_i64)
        .collect();
    match teams.as_slice() {
        [home, away] if *home == opponent && *away != opponent => Some("AWAY"),
        [home, away] if *away == opponent && *home != opponent => Some("HOME"),
        _ => None,
    }
}

/// The vs COM opponent (READ, `0x141db0290`): a real club with its first 18
/// players in the database's squad order. The game plan, concepts, the COM
/// manager and `pes_pname` are left out, so the client keeps its own.
///
/// `side` is the COM's side, and the player takes the other. READ: the
/// handler (`0x14110d9e0`) turns `side` into 0 `HOME` / 1 `AWAY` (table
/// `0x143801660`) and stores it at the head of one record with the
/// opponent's `cpu_level`, name and members (`0x141010870`), the shape of
/// co-op's `com_team`, whose `side` is READ as the COM's. OBSERVED
/// 2026-10-06, two matches: `side` `HOME` both times, and the player was
/// the away team (the side screen, the scoreboard, and the result's `team`
/// list with the opponent's club first).
pub fn vscom_opponent(econ: &Economy, book: &mut Book, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let club = &cat.clubs[&cat.com_clubs[econ.below(cat.com_clubs.len())]];
    let com_side = if econ.below(2) == 0 { "HOME" } else { "AWAY" };
    let level = if book.wallet.com_level.is_empty() {
        cat.config.rewards.com_start.clone()
    } else {
        book.wallet.com_level.clone()
    };
    let members: Vec<KvMessage> = club
        .members
        .iter()
        .take(SQUAD_SIZE)
        .enumerate()
        .map(|(i, (gid, number))| {
            let mut m = KvMessage::new();
            // CHOSEN: level 1, the level a new player's own cards start at.
            m.set_num("gameplayer_unique_id", COM_UID_BASE + i as i64)
                .set_num("gameplayer_id", *gid)
                .set_num("uniform_number", *number)
                .set_num("player_level", 1)
                .set_text("default_rarity", rarity_of(cat, *gid).wire());
            m
        })
        .collect();
    let mut team = KvMessage::new();
    team.set_num("squad_id", 1)
        .set_text("name", &club.name)
        .set_num("member_num", members.len() as i64);
    team.set_list("member_list", members);
    reply
        .set_text("side", com_side)
        .set_text("cpu_level", &level)
        .set_text("team_name", &club.name)
        .set_text("team_name_short", &club.short_name)
        .set_num("base_team_id", club.id)
        .set_record("team_data", team);
    book.matches.opponent_team = club.id;
    book.matches.side = opposite(com_side).to_string();
    book.matches.cpu_level = level;
}

/// The cards a result says played, owned by this player. Falls back to the
/// first eleven of `main_squad` when the report names none.
fn played(book: &Book, request: &KvMessage, main_squad: &[i64]) -> Vec<i64> {
    let mut uids: Vec<i64> = elements(request, "gameplayer_played_info_list")
        .iter()
        .filter(|m| m.num("play_time").is_none_or(|t| t > 0))
        .filter_map(uid_in)
        .filter(|u| book.card(*u).is_some())
        .collect();
    if uids.is_empty() {
        uids = main_squad
            .iter()
            .copied()
            .filter(|u| book.card(*u).is_some())
            .take(11)
            .collect();
    }
    uids.sort_unstable();
    uids.dedup();
    uids
}

/// What any finished myClub match does: experience, a game and one contract
/// match for each card that played, a rental whose contract ran out sent
/// back, and the rewards for `outcome` times `factor` into the wallet.
/// Returns the GP paid and each card's `(uid, gained, before)`.
fn settle(
    econ: &Economy,
    book: &mut Book,
    outcome: Outcome,
    played: &[i64],
    factor: f64,
    now: i64,
) -> (i64, Vec<(i64, i64, i64)>) {
    let cat = &econ.catalogue;
    let c = &cat.config;
    let gain = c.levels.exp_per_match.get(outcome);
    let mut exp = Vec::new();
    for uid in played {
        let cap = {
            let card = book.card(*uid).expect("owned");
            cat.exp_at_cap(c.levels.cap.get(rarity_of(cat, card.gid)))
        };
        let card = book.card_mut(*uid).expect("owned");
        let before = card.exp;
        card.exp = (card.exp + gain).min(cap);
        card.games += 1;
        card.term = (card.term - 1).max(0);
        exp.push((*uid, card.exp - before, before));
    }
    // A rental whose contract ran out goes back; an owned card stays and the
    // client's own squad check refuses to field it (INFERRED, the `CONTRACT`
    // verdict).
    book.cards.retain(|card| !(card.rental && card.term == 0));
    let scaled = |n: i64| (n as f64 * factor).round() as i64;
    let gp = scaled(c.rewards.gp.get(outcome));
    let coins = scaled(c.rewards.coins.get(outcome));
    let efp = scaled(c.rewards.efp.get(outcome));
    book.wallet.gp += gp;
    book.wallet.coins += coins;
    book.wallet.efp += efp;
    for (kind, n) in [("GP", gp), ("PES_POINT", coins), ("E_FOOTBALL_POINT", efp)] {
        if n != 0 {
            book.ledger(c.history_keep, now, "REWARD", (kind, 0, n), ("", 0, 0));
        }
    }
    (gp, exp)
}

/// A finished vs COM match (`CMD_SET_MYCLUB_VSCOM_GAMERESULT`, reply READ
/// at `0x141bb4db0`): the outcome from `winner_side` against the player's
/// `side` ([`own_side`], else the other side from the COM's), [`settle`],
/// goals and assists from the report's lists, the COM ladder, and the bonus
/// held for `CMD_GET_MYCLUB_GAME_BONUS`.
pub fn vscom_result(
    econ: &Economy,
    book: &mut Book,
    side: &str,
    request: &KvMessage,
    main_squad: &[i64],
    main_coach: Option<i64>,
    now: i64,
) -> Outcome {
    let cat = &econ.catalogue;
    let c = &cat.config;
    let mine = side;
    let outcome = match winner(request.text("winner_side")) {
        None => Outcome::Draw,
        Some(w) if w == mine => Outcome::Win,
        Some(_) => Outcome::Loss,
    };
    let played = played(book, request, main_squad);
    let (gp, exp) = settle(econ, book, outcome, &played, 1.0, now);
    credit_coach(cat, book, main_coach, NORMA_VSCOM, outcome);
    let scout = crate::pes2021_myclub_scouts::award(econ, book, outcome, now);
    for (key, apply) in [("goal_player_list", 0), ("assist_player_list", 1)] {
        for uid in elements(request, key).iter().filter_map(uid_in) {
            if let Some(card) = book.card_mut(uid) {
                if apply == 0 {
                    card.goals += 1;
                } else {
                    card.assists += 1;
                }
            }
        }
    }

    let home = mine == "HOME";
    let level_played = request
        .text("cpu_level")
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .or_else(|| (!book.matches.cpu_level.is_empty()).then(|| book.matches.cpu_level.clone()))
        .unwrap_or_else(|| {
            if book.wallet.com_level.is_empty() {
                c.rewards.com_start.clone()
            } else {
                book.wallet.com_level.clone()
            }
        });
    let teams = match request
        .array("team")
        .map(|t| t.iter().filter_map(KvValue::as_i64).collect::<Vec<_>>())
    {
        Some(t) if t.len() == 2 => [t[0], t[1]],
        _ if home => [0, book.matches.opponent_team],
        _ => [book.matches.opponent_team, 0],
    };
    let (goals, pk) = reported_score(request).unwrap_or_else(|| {
        let mine_first = match outcome {
            Outcome::Win => [1, 0],
            Outcome::Draw => [0, 0],
            Outcome::Loss => [0, 1],
        };
        (
            if home {
                mine_first
            } else {
                [mine_first[1], mine_first[0]]
            },
            [0, 0],
        )
    });
    let end = request
        .text("gameend_reason")
        .filter(|r| !r.is_empty())
        .unwrap_or("NORMAL_END")
        .to_string();
    book.wallet.record_result(LastResult {
        at: now,
        outcome,
        home,
        teams,
        goals,
        pk,
        com_level: level_played,
        opponent: 0,
        end,
    });
    let w = &mut book.wallet;
    w.com_matches += 1;
    let old_cpu = if w.com_level.is_empty() {
        c.rewards.com_start.clone()
    } else {
        w.com_level.clone()
    };
    match outcome {
        Outcome::Win => {
            w.com_wins += 1;
            w.com_cont_win += 1;
            w.com_cont_win_max = w.com_cont_win_max.max(w.com_cont_win);
            w.com_streak = w.com_streak.max(0) + 1;
        }
        Outcome::Draw => {
            w.com_draws += 1;
            w.com_cont_win = 0;
            w.com_streak = 0;
        }
        Outcome::Loss => {
            w.com_losses += 1;
            w.com_cont_win = 0;
            w.com_streak = w.com_streak.min(0) - 1;
        }
    }
    let mut new_cpu = old_cpu.clone();
    if c.rewards.com_promote_after > 0 && w.com_streak >= c.rewards.com_promote_after {
        new_cpu = cat.com_level(&old_cpu, 1);
        w.com_streak = 0;
    } else if c.rewards.com_demote_after > 0 && -w.com_streak >= c.rewards.com_demote_after {
        new_cpu = cat.com_level(&old_cpu, -1);
        w.com_streak = 0;
    }
    w.com_level = new_cpu.clone();
    let match_num = w.com_matches;
    hold_bonus(book, outcome, gp, exp, scout, old_cpu, new_cpu, match_num);
    crate::pes2021_myclub_presents::after_match(econ, book, now);
    crate::pes2021_myclub_achievements::progress(econ, book, "PLAY_VSCOM_MATCH", 1);
    weekly(econ, book, outcome, now);
    outcome
}

/// A myClub match against another player, reported by `CMD_SEND_GAME_RESULT`
/// inside the myClub window (`crate::pes2021_myclub`): [`settle`] at
/// `online_factor`, for the main squad's first eleven (the report names no
/// cards), and the bonus held for `CMD_GET_MYCLUB_GAME_BONUS`. The COM ladder
/// does not move. `report` is the match as the Records tab lists it
/// ([`online_report`]).
pub fn online_result(
    econ: &Economy,
    book: &mut Book,
    report: LastResult,
    main_squad: &[i64],
    main_coach: Option<i64>,
    now: i64,
) {
    let outcome = report.outcome;
    let played: Vec<i64> = main_squad
        .iter()
        .copied()
        .filter(|u| book.card(*u).is_some())
        .take(11)
        .collect();
    let (gp, exp) = settle(
        econ,
        book,
        outcome,
        &played,
        econ.catalogue.config.rewards.online_factor,
        now,
    );
    credit_coach(&econ.catalogue, book, main_coach, NORMA_DIVISION, outcome);
    let scout = crate::pes2021_myclub_scouts::award(econ, book, outcome, now);
    book.wallet.online_matches += 1;
    book.wallet.record_result(report);
    let level = if book.wallet.com_level.is_empty() {
        econ.catalogue.config.rewards.com_start.clone()
    } else {
        book.wallet.com_level.clone()
    };
    let match_num = book.wallet.online_matches;
    hold_bonus(
        book,
        outcome,
        gp,
        exp,
        scout,
        level.clone(),
        level,
        match_num,
    );
    crate::pes2021_myclub_presents::after_match(econ, book, now);
    crate::pes2021_myclub_achievements::progress(econ, book, "PLAY_RANK_MATCH", 1);
    weekly(econ, book, outcome, now);
}

/// The Monday 00:00 UTC that starts the week holding `now`. CHOSEN, the same
/// week the HTTP weekly board counts (`pes_service_gate::rankings::week_start`).
pub fn week_start(now: i64) -> i64 {
    let day = now.div_euclid(86_400);
    (day - (day + 3).rem_euclid(7)) * 86_400
}

/// The week's points after a finished myClub match, vs COM and online alike
/// (CHOSEN, `[myclub] weekly_points`). A new week starts from 0.
fn weekly(econ: &Economy, book: &mut Book, outcome: Outcome, now: i64) {
    let w = &mut book.wallet;
    let week = week_start(now);
    if w.week != week {
        crate::pes2021_myclub_weekly::begin_week(&econ.catalogue.config.weekly_season, w, week);
        w.weekly_point = 0;
    }
    w.weekly_old = w.weekly_point;
    w.weekly_best_old = w.weekly_best;
    w.weekly_point += econ.catalogue.config.weekly_points.get(outcome);
    w.weekly_best = w.weekly_best.max(w.weekly_point);
}

/// This week's points, 0 once the week has turned.
pub fn this_week(book: &Book, now: i64) -> i64 {
    if book.wallet.week == week_start(now) {
        book.wallet.weekly_point
    } else {
        0
    }
}

/// `CMD_ENTRY_MYCLUB_WEEKLY_RANKING` (`is_entry`; the reply is `result`
/// alone, READ `0x141c85980`): `NO` takes the player off the weekly board,
/// `YES` puts it back. CHOSEN: every player is on it until it says `NO`.
pub fn weekly_entry(book: &mut Book, request: &KvMessage) {
    match request.text("is_entry") {
        Some("NO") => book.wallet.weekly_out = true,
        Some("YES") => book.wallet.weekly_out = false,
        _ => {}
    }
}

/// `CMD_GET_MYCLUB_WEEKLYPOINT_RESULT` (READ, decoder `0x141cc7f50`):
/// `weekly_point_info[{weekly_point, old_weekly_point, ...,
/// is_entry_weekly_myclub}]`, `hi_score`, `old_hi_score`, `is_hi_score`, the
/// points the last match moved. What the client shows of them is not read;
/// the meanings are INFERRED by name. The skill-rank parts and the hi score's
/// ranks are left out: this server keeps no skill rank, and ranks are the
/// board's.
pub fn weekly_point_result(book: &Book, now: i64, reply: &mut KvMessage) {
    let w = &book.wallet;
    let point = this_week(book, now);
    let old = if w.week == week_start(now) {
        w.weekly_old
    } else {
        0
    };
    let mut info = KvMessage::new();
    info.set_num("weekly_point", point)
        .set_num("old_weekly_point", old)
        .set_num("gain_point_by_weekly_point", point - old)
        .set_text("is_entry_weekly_myclub", yes(!w.weekly_out));
    reply
        .set_list("weekly_point_info", vec![info])
        .set_num("hi_score", w.weekly_best)
        .set_num("old_hi_score", w.weekly_best_old)
        .set_text("is_hi_score", yes(w.weekly_best > w.weekly_best_old));
}

#[allow(clippy::too_many_arguments)]
fn hold_bonus(
    book: &mut Book,
    outcome: Outcome,
    gp: i64,
    exp: Vec<(i64, i64, i64)>,
    scout: Option<crate::pes2021_myclub_book::HeldScout>,
    old_cpu: String,
    new_cpu: String,
    match_num: i64,
) {
    let first_win = outcome == Outcome::Win && !book.wallet.won_once;
    book.wallet.won_once |= outcome == Outcome::Win;
    book.matches = crate::pes2021_myclub_book::MatchState {
        opponent_team: 0,
        side: String::new(),
        cpu_level: String::new(),
        bonus_pending: true,
        gain_gp: gp,
        base_gp: gp,
        result: outcome.wire().to_string(),
        old_cpu,
        new_cpu,
        first_win,
        match_num,
        exp,
        scout,
    };
}

/// `CMD_GET_MYCLUB_GAME_BONUS` (READ, `0x141c9fb20`): the last result's
/// bonus, once, with the scout it left. `gp_bonus_list` and the present
/// lists are left out (no bonus multipliers, no item rewards yet). The client
/// shows the bonus only when `gain_gp` is not 0 (READ, `0x1410cd139`).
pub fn game_bonus(econ: &Economy, book: &mut Book, reply: &mut KvMessage) {
    let m = &book.matches;
    if m.bonus_pending {
        if let Some(scout) = &m.scout {
            reply.set_record(
                "scout",
                crate::pes2021_myclub_scouts::scout_record(econ, scout),
            );
        }
        reply
            .set_num("gain_gp", m.gain_gp)
            .set_num("gp", book.wallet.gp)
            .set_num("gp_bonus_list_num", 0)
            .set_num("base_gp", m.base_gp)
            .set_text("game_res", &m.result)
            .set_num("match_num", m.match_num)
            .set_text("new_cpu_level", &m.new_cpu)
            .set_text("old_cpu_level", &m.old_cpu)
            .set_text("is_first_win", yes(m.first_win));
        book.matches.bonus_pending = false;
    } else {
        reply
            .set_num("gain_gp", 0)
            .set_num("gp", book.wallet.gp)
            .set_num("gp_bonus_list_num", 0);
    }
}

/// `CMD_GET_MYCLUB_GAMEPLAYER_EXPERIENCE` (READ, `0x141ca6fa0`): what the last
/// result added to each card that played, before and after.
pub fn experience(cat: &Catalogue, book: &Book, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = book
        .matches
        .exp
        .iter()
        .filter_map(|(uid, gained, before)| {
            let card = book.card(*uid)?;
            let cap = cat.config.levels.cap.get(rarity_of(cat, card.gid));
            let mut m = KvMessage::new();
            m.set_num("gameplayer_unique_id", *uid)
                .set_num("exp_match", *gained);
            let mut pre = level_info(&cat.level_of(*before, cap), card.add_skill);
            let mut post = level_info(&cat.level_of(before + gained, cap), card.add_skill);
            // As in `card_record`: only a card that differs from its
            // database record carries its 108 values; the handler builds
            // both records from that record and applies the arrays over it
            // (READ, `0x1410ce670`, `0x141032db0`).
            if card.positions != 0 {
                if let Some(p) = card_parameters(cat, card) {
                    for info in [&mut pre, &mut post] {
                        info.set_num_array("parameters", &p)
                            .set_num_array("enhanced_parameters", &p);
                    }
                }
            }
            m.set_record("exp_info_prematch", pre);
            m.set_record("exp_info_postmatch", post);
            Some(m)
        })
        .collect();
    reply.set_num("exp_list_num", list.len() as i64);
    reply.set_list("exp_list", list);
}

/// `CMD_GET_MYCLUB_COM_MATCH_INFO` (READ, `0x141d981a0`). `division`,
/// `rating` and the weekly points are left out; goals are not counted from a
/// result report yet.
pub fn com_match_info(book: &Book, now: i64, reply: &mut KvMessage) {
    let w = &book.wallet;
    let mut stats = KvMessage::new();
    stats
        .set_num("match_num", w.com_matches)
        .set_num("win_num", w.com_wins)
        .set_num("lose_num", w.com_losses)
        .set_num("draw_num", w.com_draws)
        .set_num("contWin_num", w.com_cont_win)
        .set_num("contWinMax_num", w.com_cont_win_max)
        // INFERRED by name: this week's points and the best week's.
        .set_num("current_weekly_point", this_week(book, now))
        .set_num("max_weekly_point", w.weekly_best);
    reply.set_record("match_stats", stats);
}

/// `CMD_GET_MYCLUB_MAINMENU_INFO` (READ, `0x141c14030`): the counters this
/// server keeps. Rankings, panels and the Matchday emblem are left out.
pub fn mainmenu_info(econ: &Economy, book: &Book, reply: &mut KvMessage) {
    let w = &book.wallet;
    let level = if w.com_level.is_empty() {
        econ.catalogue.config.rewards.com_start.as_str()
    } else {
        w.com_level.as_str()
    };
    reply
        .set_num("com_countWin_num", w.com_cont_win)
        .set_num("com_match_num", w.com_matches)
        .set_text("cpu_level", level)
        .set_num("present_num", book.presents.len() as i64)
        // The Scouts menu prints this over 150 (READ, `0x140d0ce70` reads
        // the user record's `+0x400`, which `0x1410aecb0` fills from this
        // reply's second counter; that it is `scount_num` is INFERRED by
        // the decoder's order).
        .set_num("scount_num", crate::pes2021_myclub_scouts::held_total(book))
        .set_num("staff_num", book.trainers.len() as i64)
        .set_text("is_free_enable", YES)
        .set_text("is_coop_enable", YES)
        .set_record(
            "achievement_info",
            crate::pes2021_myclub_achievements::summary(econ, book),
        );
    let results = last_results(book);
    if !results.is_empty() {
        reply.set_list("game_result_wdl", results);
    }
}

/// The Records tab's "Last 20 Results" strip, newest first (the order is
/// CHOSEN).
///
/// READ: the reply decoder (`0x141c14030`) reads `game_result_wdl` as a list
/// of records, each `team_id` (integer) and `game_result` (text, `LOSE` when
/// absent). The myClub main menu handler (`0x1410aecb0`) turns each into a
/// mark: `WIN`, `DRAW` or `LOSE` (table `0x143800eb8`), any other spelling
/// and any record whose `team_id` is 0 into a fourth, empty one; a `team_id`
/// above `0x3ffff` is stored as all ones. The `team_id` is the opponent's,
/// whose crest the strip shows (OBSERVED 2026-10-06: the vs COM club's crest
/// beside an "L"). vs COM and online results are both listed (CHOSEN; the
/// client lists whatever it is sent).
pub fn last_results(book: &Book) -> Vec<KvMessage> {
    results_wdl(&book.wallet)
}

/// A player's myClub form as `CMD_WATCH_MATCHING` introduces him to his
/// opponent: each `member[]` record's `game_result_wdl`, the same records as
/// [`last_results`].
///
/// READ: the push's decoder (`0x141d8b1c0`) reads `game_result_wdl` per
/// member with the main menu's record shape, and the push's handler
/// (`0x141105840`) keeps each record in the member's entry as `team_id` and a
/// mark, `WIN` 0, `DRAW` 1, anything else 2. Which screen shows it is not
/// read. The whole kept list is sent, newest first (CHOSEN, as the Records
/// tab's strip). Only the wallet is read, not the cards.
pub fn form_of(store: &crate::player_settings::PlayerSettings, pid: i64) -> Vec<KvMessage> {
    store
        .get(pid, crate::pes2021_myclub_book::WALLET_KEY)
        .map(|f| results_wdl(&crate::pes2021_myclub_book::Wallet::from_fields(&f)))
        .unwrap_or_default()
}

fn results_wdl(wallet: &crate::pes2021_myclub_book::Wallet) -> Vec<KvMessage> {
    wallet
        .last_results
        .iter()
        .map(|r| {
            let mut m = KvMessage::new();
            m.set_num("team_id", r.opponent_team())
                .set_text("game_result", r.outcome.wire());
            m
        })
        .collect()
}

/// What the Records tab's results list calls a myClub match, from the
/// category table `crate::match_records` describes (`0x143800750`): a vs COM
/// match `MYCLUB_VSCOM`, one against another player `MYCLUB_RANK_MATCH`
/// (READ, the table; which label each shows is not yet seen). A spelling the
/// table lacks shows as "Online Divisions" (OBSERVED).
fn myclub_category(r: &LastResult) -> &'static str {
    if r.com_level.is_empty() {
        "MYCLUB_RANK_MATCH"
    } else {
        "MYCLUB_VSCOM"
    }
}

/// `CMD_GET_GAMERESULTS` with `game_res_type` `MYCLUB`, which the "Last 20
/// Results" tile sends (OBSERVED 2026-10-06; a bare `NOERR` showed "No game
/// data.").
///
/// READ, the per-match converter `0x14105c5d0`: each `player` entry's `side`
/// (`HOME` places it), `is_com`, `cpu_level` (table `0x143801ce8`),
/// `is_follow` and `is_guest`; the requester is the entry whose `pid` is its
/// own, and its side decides whether the row is a win; `team` is shifted into
/// a team id; the four periods of each `score` are summed, then `score_pk`
/// compared. The shape is `crate::match_records::game_results_2021`'s.
pub fn game_results(book: &Book, name: &str, reply: &mut KvMessage) {
    let rows: Vec<KvMessage> = book
        .wallet
        .last_results
        .iter()
        .map(|r| {
            let me = (book.pid, name, true, "");
            let other_name = "";
            let them = (r.opponent, other_name, false, r.com_level.as_str());
            let (home, away) = if r.home { (me, them) } else { (them, me) };
            let player = |(pid, name, mine, level): (i64, &str, bool, &str), side: &str| {
                let mut p = KvMessage::new();
                p.set_num("pid", pid);
                p.set_record("pname", crate::pairing::player_name(name));
                p.set_text("side", side);
                let com = !mine && !level.is_empty();
                p.set_text("is_com", if com { YES } else { NO });
                if com {
                    p.set_text("cpu_level", level);
                }
                p.set_text("is_follow", NO);
                p.set_text("is_guest", NO);
                p
            };
            let score = |side: usize| {
                let mut s = KvMessage::new();
                s.set_num("score_1st", r.goals[side])
                    .set_num("score_2nd", 0)
                    .set_num("score_ex1st", 0)
                    .set_num("score_ex2nd", 0)
                    .set_num("score_pk", r.pk[side]);
                s
            };
            let mut e = KvMessage::new();
            e.set_num("date", r.at.max(0));
            e.set_list("player", vec![player(home, "HOME"), player(away, "AWAY")]);
            e.set_num_array("team", &r.teams);
            e.set_list("score", vec![score(0), score(1)]);
            e.set_text("match_category", myclub_category(r));
            e.set_text("gameend_reason", &r.end);
            e
        })
        .collect();
    reply.set_num("rlist_num", rows.len() as i64);
    reply.set_list("rlist", rows);
}

/// The goals of a vs COM report's `score` list, home then away: the four
/// periods summed, and the penalties (READ, the same records
/// `CMD_GET_GAMERESULTS` carries).
pub fn reported_score(request: &KvMessage) -> Option<([i64; 2], [i64; 2])> {
    let sides = request.list("score")?;
    if sides.len() != 2 {
        return None;
    }
    let goals = |s: &KvMessage| {
        ["score_1st", "score_2nd", "score_ex1st", "score_ex2nd"]
            .iter()
            .filter_map(|k| s.num(k))
            .sum()
    };
    let pk = |s: &KvMessage| s.num("score_pk").unwrap_or(0);
    Some((
        [goals(&sides[0]), goals(&sides[1])],
        [pk(&sides[0]), pk(&sides[1])],
    ))
}

/// A myClub match against another player as the Records tab keeps it, from
/// its `CMD_SEND_GAME_RESULT` report: `side`, `home_score` and `away_score`
/// as `crate::pes2021_events::reported_outcome` reads them, and the clubs'
/// `home_team_id` and `away_team_id` (the report's spellings OBSERVED in
/// co-op, `docs/pes2021-coop.md`). `None` for a report with no side or score.
pub fn online_report(request: &KvMessage, now: i64) -> Option<LastResult> {
    let outcome = crate::pes2021_events::reported_outcome(request)?;
    let home = match request.get("side")? {
        KvValue::Text(t) => t.eq_ignore_ascii_case("HOME"),
        KvValue::Number(n) => *n == 0,
        _ => return None,
    };
    let (scored, conceded) = (outcome.scored, outcome.conceded);
    Some(LastResult {
        at: now,
        outcome: match scored.cmp(&conceded) {
            std::cmp::Ordering::Greater => Outcome::Win,
            std::cmp::Ordering::Equal => Outcome::Draw,
            std::cmp::Ordering::Less => Outcome::Loss,
        },
        home,
        teams: [
            request.num("home_team_id").unwrap_or(0),
            request.num("away_team_id").unwrap_or(0),
        ],
        goals: if home {
            [scored, conceded]
        } else {
            [conceded, scored]
        },
        pk: [0, 0],
        com_level: String::new(),
        opponent: 0,
        end: "NORMAL_END".to_string(),
    })
}

/// `CMD_SEND_MYCLUB_MATCH_RATING`: each rating folded into its card's mean.
pub fn fold_ratings(book: &mut Book, request: &KvMessage) {
    for e in elements(request, "rating_list") {
        if let (Some(uid), Some(rating)) = (uid_in(&e), e.num("rating")) {
            if let Some(card) = book.card_mut(uid) {
                card.rating_sum += rating;
                card.rating_n += 1;
            }
        }
    }
}

pub fn gameplayer_list(cat: &Catalogue, book: &Book, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = book.cards.iter().map(|c| card_record(cat, c)).collect();
    reply.set_num("gameplayer_list_num", list.len() as i64);
    reply.set_list("gameplayer_list", list);
    reply.set_num("gameplayer_list_max", cat.config.inventory_max as i64);
}

pub fn coach_list(cat: &Catalogue, book: &Book, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = book.coaches.iter().map(|k| coach_record(cat, k)).collect();
    reply.set_num("coach_list_num", list.len() as i64);
    reply.set_list("coach_list", list);
}

pub fn default_coach_list(cat: &Catalogue, reply: &mut KvMessage) {
    let list: Vec<KvMessage> = cat
        .starter_coaches
        .iter()
        .map(|id| default_coach(cat, *id))
        .collect();
    reply.set_num("default_coach_list_num", list.len() as i64);
    reply.set_list("default_coach_list", list);
}

/// The cards and managers a squad references, for `CMD_GET_MYCLUB_MAIN_SQUAD`
/// (READ, `0x141c1f8e0`).
pub fn squad_cards(
    cat: &Catalogue,
    book: &Book,
    uids: &[i64],
    coach_uids: &[i64],
    reply: &mut KvMessage,
) {
    let cards: Vec<KvMessage> = uids
        .iter()
        .filter_map(|u| book.card(*u))
        .map(|c| card_record(cat, c))
        .collect();
    reply.set_num("gameplayer_list_num", cards.len() as i64);
    reply.set_list("gameplayer_list", cards);
    let coaches: Vec<KvMessage> = coach_uids
        .iter()
        .filter_map(|u| book.coaches.iter().find(|k| k.uid == *u))
        .map(|k| coach_record(cat, k))
        .collect();
    reply.set_num("coach_list_num", coaches.len() as i64);
    reply.set_list("coach_list", coaches);
}

/// The members of a squad save that name a card this player does not hold.
pub fn unowned_members(book: &Book, members: &[KvMessage]) -> Vec<i64> {
    members
        .iter()
        .filter_map(|m| m.num("gameplayer_unique_id"))
        .filter(|u| *u != 0 && book.card(*u).is_none())
        .collect()
}

// Signing, renewing and selling: `docs/pes2021-community-myclub.md` sections
// 1.2, 1.3, 1.5 and 1.6. Prices are CHOSEN (`[myclub]`); refusals use the
// client's own result names, INFERRED to fit by name where noted.

/// The cards a request names: `gameplayer_unique_id_list` as numbers or as
/// records, or one `gameplayer_unique_id`. Request nesting is not read.
fn uid_list(request: &KvMessage) -> Vec<i64> {
    let mut uids = crate::player_settings::numbers_of(request, "gameplayer_unique_id_list");
    if uids.is_empty() {
        uids = elements(request, "gameplayer_unique_id_list")
            .iter()
            .filter_map(uid_in)
            .collect();
    }
    if uids.is_empty() {
        uids.extend(request.num("gameplayer_unique_id"));
    }
    uids.sort_unstable();
    uids.dedup();
    uids
}

fn pays_in_coins(request: &KvMessage) -> bool {
    request.text("use_pes_point") == Some(YES)
}

/// Take a price from the wallet, refusing with the client's own
/// insufficient-funds result (READ names, both clients).
fn charge(book: &mut Book, coins: bool, price: i64) -> Result<(), &'static str> {
    let balance = if coins {
        &mut book.wallet.coins
    } else {
        &mut book.wallet.gp
    };
    if *balance < price {
        return Err(if coins {
            "ERR_INSUFFICIENT_PES_POINT"
        } else {
            "ERR_INSUFFICIENT_GP"
        });
    }
    *balance -= price;
    Ok(())
}

fn currency(coins: bool) -> &'static str {
    if coins {
        "PES_POINT"
    } else {
        "GP"
    }
}

fn balances(book: &Book, reply: &mut KvMessage) {
    reply
        .set_num("gp", book.wallet.gp)
        .set_num("pes_point", book.wallet.coins);
}

/// `CMD_EXTEND_MYCLUB_GAMEPLAYER` (READ, `0x141c0fe70`): renew every named
/// card by `[myclub.contracts] length` matches, for the sum of their prices.
pub fn extend_cards(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let uids = uid_list(request);
    if uids.is_empty() || uids.iter().any(|u| book.card(*u).is_none_or(|c| c.rental)) {
        return Err("ERR_PLAYERNOTEXIST");
    }
    let coins = pays_in_coins(request);
    let price: i64 = uids
        .iter()
        .map(|u| {
            let (gp, c) = renewal(cat, book.card(*u).expect("owned"));
            if coins {
                c
            } else {
                gp
            }
        })
        .sum();
    charge(book, coins, price)?;
    let length = cat.config.contracts.length;
    let mut list = Vec::new();
    for u in &uids {
        let card = book.card_mut(*u).expect("owned");
        card.term += length;
        let mut m = KvMessage::new();
        m.set_num("gameplayer_unique_id", card.uid)
            .set_num("gameplayer_id", card.gid)
            .set_num("contract_term", wire_term(card.term));
        list.push(m);
    }
    book.ledger(
        cat.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        (currency(coins), 0, price),
    );
    crate::pes2021_myclub_achievements::progress(
        econ,
        book,
        "EXTEND_PLAYER_CONTRACT",
        uids.len() as i64,
    );
    reply.set_list("contract_term_list", list);
    balances(book, reply);
    Ok(())
}

/// `CMD_SELL_MYCLUB_GAMEPLAYER` (READ, `0x141d22860`). A protected card, a
/// rental, or one in a squad is not sold: `ERR_REFUSED` (CHOSEN; which result
/// the client expects is not read).
pub fn sell_cards(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    in_squads: &[i64],
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let uids = uid_list(request);
    if uids.is_empty() || uids.iter().any(|u| book.card(*u).is_none()) {
        return Err("ERR_PLAYERNOTEXIST");
    }
    if uids
        .iter()
        .any(|u| in_squads.contains(u) || book.card(*u).is_some_and(|c| c.protected || c.rental))
    {
        return Err("ERR_REFUSED");
    }
    let mut gain = 0;
    for u in &uids {
        let gid = book.card(*u).expect("owned").gid;
        let price = cat.config.contracts.sell_gp.get(rarity_of(cat, gid));
        book.ledger(
            cat.config.history_keep,
            now,
            "DISMISS",
            ("GP", 0, price),
            ("PLAYER", gid, 1),
        );
        gain += price;
    }
    book.cards.retain(|c| !uids.contains(&c.uid));
    book.wallet.gp += gain;
    reply.set_num("gain_gp", gain).set_num("gp", book.wallet.gp);
    Ok(())
}

/// `CMD_SET_MYCLUB_PROTECTED_ENABLE` and `_DISABLE`.
pub fn protect(book: &mut Book, request: &KvMessage, on: bool) -> Result<(), &'static str> {
    let uids = uid_list(request);
    if uids.is_empty() || uids.iter().any(|u| book.card(*u).is_none()) {
        return Err("ERR_PLAYERNOTEXIST");
    }
    for u in uids {
        book.card_mut(u).expect("owned").protected = on;
    }
    Ok(())
}

/// `CMD_GET_MYCLUB_MARKET_COACHLIST` (READ, `0x141d9c050`). The tactics are
/// left out (U3). `end_time` is CHOSEN: `coach_market_days` from now.
pub fn market_coach_list(econ: &Economy, now: i64, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let list: Vec<KvMessage> = cat
        .market_coaches
        .iter()
        .filter_map(|id| cat.coaches.get(id))
        .map(|k| {
            let mut m = KvMessage::new();
            m.set_num("coach_id", k.id)
                .set_num("gp", k.gp)
                .set_num("pes_point", k.coins)
                .set_num("overall", k.overall)
                .set_text("is_locked", NO)
                .set_num("management", k.management)
                .set_num("adaptability_rate", k.adaptability_rate);
            m
        })
        .collect();
    reply.set_num("market_coach_list_num", list.len() as i64);
    reply.set_list("market_coach_list", list);
    reply
        .set_num("now_time", now)
        .set_num("end_time", now + cat.config.coach_market_days * 86_400);
}

/// `CMD_GET_MYCLUB_IS_MARKET_COACH_AVAILABLE` (READ, `0x141caa330`).
pub fn coach_available(econ: &Economy, book: &Book, request: &KvMessage, reply: &mut KvMessage) {
    let id = request.num("coach_id").unwrap_or(0);
    let on_sale = econ.catalogue.market_coaches.contains(&id);
    reply.set_text(
        "is_get",
        yes(on_sale && !book.coaches.iter().any(|k| k.cid == id)),
    );
}

/// `CMD_BUY_MYCLUB_MARKET_COACH` (READ, `0x141d94110`). A manager already
/// held is `ERR_TEAM_COACH_DUPLICATE` and one past `coaches_max`
/// `ERR_TEAM_COACH_FULL` (both INFERRED by name, from the client's error
/// table); one not on sale, or not sold in the chosen currency, `ERR_REFUSED`.
pub fn buy_coach(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let id = request.num("coach_id").unwrap_or(0);
    let k = cat
        .coaches
        .get(&id)
        .filter(|_| cat.market_coaches.contains(&id))
        .ok_or("ERR_REFUSED")?;
    if book.coaches.iter().any(|h| h.cid == id) {
        return Err("ERR_TEAM_COACH_DUPLICATE");
    }
    if book.coaches.len() >= cat.config.coaches_max {
        return Err("ERR_TEAM_COACH_FULL");
    }
    let coins = pays_in_coins(request);
    let price = if coins { k.coins } else { k.gp };
    if price <= 0 {
        return Err("ERR_REFUSED");
    }
    charge(book, coins, price)?;
    let uid = book.add_coach(id, k.contract, now);
    book.ledger(
        cat.config.history_keep,
        now,
        "SIGN",
        ("COACH", id, 1),
        (currency(coins), 0, price),
    );
    crate::pes2021_myclub_achievements::progress(econ, book, "GET_COACH", 1);
    balances(book, reply);
    let held = book
        .coaches
        .iter()
        .find(|h| h.uid == uid)
        .expect("just added")
        .clone();
    reply.set_record("coach", coach_record(cat, &held));
    Ok(())
}

/// `CMD_EXTEND_MYCLUB_COACH` (READ, `0x141c02340`), at the price
/// [`coach_record`] shows.
pub fn extend_coach(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let uid = request.num("coach_unique_id").unwrap_or(0);
    let cid = book
        .coaches
        .iter()
        .find(|h| h.uid == uid)
        .map(|h| h.cid)
        .ok_or("ERR_NOTFOUND")?;
    let k = cat.coaches.get(&cid).ok_or("ERR_NOTFOUND")?;
    let coins = pays_in_coins(request);
    if coins && k.coins <= 0 {
        return Err("ERR_REFUSED");
    }
    let price = if coins { k.coins / 10 } else { k.gp / 10 };
    charge(book, coins, price)?;
    let held = book
        .coaches
        .iter_mut()
        .find(|h| h.uid == uid)
        .expect("held");
    held.term += cat.config.contracts.length;
    let term = held.term;
    book.ledger(
        cat.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        (currency(coins), 0, price),
    );
    reply.set_num("contract_term", term);
    balances(book, reply);
    Ok(())
}

/// `CMD_SELL_MYCLUB_COACH` (READ, `0x141d17c60`); a manager a squad uses is
/// not sold (`ERR_REFUSED`, CHOSEN).
pub fn sell_coach(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    in_squads: &[i64],
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let uid = request.num("coach_unique_id").unwrap_or(0);
    let cid = book
        .coaches
        .iter()
        .find(|h| h.uid == uid)
        .map(|h| h.cid)
        .ok_or("ERR_NOTFOUND")?;
    if in_squads.contains(&uid) {
        return Err("ERR_REFUSED");
    }
    let gain = cat.coaches.get(&cid).map_or(0, |k| k.gp / 2);
    book.coaches.retain(|h| h.uid != uid);
    book.wallet.gp += gain;
    book.ledger(
        cat.config.history_keep,
        now,
        "DISMISS",
        ("GP", 0, gain),
        ("COACH", cid, 1),
    );
    reply.set_num("gain_gp", gain).set_num("gp", book.wallet.gp);
    Ok(())
}

/// `CMD_GET_MYCLUB_MARKET_AGENTLIST` (READ, `0x141c38f70`): one element per
/// agent open now. Banners, tokens, the scout filter and the subscription
/// are left out.
///
/// The agent list draws a tile for an agent only when it has tokens or when
/// it has a GP or coin price and `is_buy_gp_pes_point` is `YES` (READ: the
/// converter `0x141013980` keeps `is_buy_gp_pes_point == "YES"` at `+0x75`,
/// `0x140cff310` tests it); an agent with neither has no tile and cannot be
/// selected. `is_draw_checked` (`+0x74`) not
/// `YES` makes Confirm on the tile open a dialog that sends the player to the
/// draw rates first (READ, `0x140cfeec0`); it is `YES` once this player has
/// opened the agent's draw rates (CHOSEN, which is what that dialog asks
/// for), so a rate seen once is not asked for again.
///
/// `agent_end_time` is Unix seconds: the tile prints the time from the
/// client's clock to it in days and hours, hours and minutes, or "0 min(s)"
/// when it has passed, and nothing at 365 days or more (READ, `0x140cff900`).
/// Every agent carries one ([`Catalogue::agent_end_time`], CHOSEN).
///
/// A player at `PROGRESS_CONTRACT_SPECIAL_AGENT` who has not used the
/// tutorial agent is offered it alone (CHOSEN): the tutorial asks for "an
/// Agent from the list", and an agent priced in coins it cannot pay with
/// would be a dead end beside it.
pub fn market_agent_list(econ: &Economy, book: &Book, now: i64, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let render = |a: &crate::pes2021_myclub_catalogue::Agent| {
        let mut agent = KvMessage::new();
        agent
            .set_num("agent_id", a.id)
            .set_text("name", &a.name)
            .set_text("type", &a.kind)
            .set_num("get_player_num", a.draws)
            .set_text("is_draw_checked", yes(book.agents_checked.contains(&a.id)))
            .set_text("is_buy_gp_pes_point", yes(a.gp > 0 || a.coins > 0));
        let mut m = KvMessage::new();
        m.set_record("agent", agent)
            .set_num("pes_point", a.coins)
            .set_num("gp", a.gp)
            .set_num("agent_end_time", cat.agent_end_time(a, now))
            .set_num("limit_count", a.limit)
            .set_num(
                "use_count",
                book.agent_uses.get(&a.id).copied().unwrap_or(0),
            );
        m
    };
    let list: Vec<KvMessage> = match tutorial_agent_offered(cat, book) {
        Some(t) => vec![render(t)],
        None => econ
            .agents()
            .iter()
            .filter(|a| a.open(now))
            .map(|a| render(a))
            .collect(),
    };
    reply.set_num("market_agent_list_num", list.len() as i64);
    reply.set_list("market_agent_list", list);
}

/// The tutorial agent, while this player is at the tutorial's agent step and
/// has not used it.
fn tutorial_agent_offered<'a>(
    cat: &'a Catalogue,
    book: &Book,
) -> Option<&'a crate::pes2021_myclub_catalogue::Agent> {
    cat.tutorial_agent
        .as_ref()
        .filter(|t| at_agent_step(book) && book.agent_uses.get(&t.id).copied().unwrap_or(0) == 0)
}

/// The tutorial's agent step, or the squad step before it: the tutorial's
/// Squad Management step has a Skip, and a club that took it reached the
/// agent step with the server still at `PROGRESS_MEMBER_CHANGE` (OBSERVED
/// 2026-10-07: no `CMD_SEND_MYCLUB_PROGRESS_STATUS` followed the skip, and
/// the client then asked for "an Agent from the list" with only GP and coin
/// agents offered, which it disables during the tutorial).
fn at_agent_step(book: &Book) -> bool {
    book.wallet.progress == PROGRESS[1] || book.wallet.progress == PROGRESS[2]
}

/// What the draw rate screen shows as 100%: it divides each `rate_table`
/// entry by 100 and then by 10.0 and prints one decimal, treats 1 to 99 as
/// 100, and gives the shortfall from 1000 to the first rarity with a rate
/// (READ, `0x140cfc110`).
pub const DRAW_RATE_WHOLE: i64 = 100_000;

/// `CMD_GET_MYCLUB_AGENT_DRAW_RATE` (READ, decoder `0x141cc63e0`):
/// `main{rate_table, rate_player_num}`, each a list of integers (READ). The
/// screen reads five entries, one per rarity (READ, `0x140cfbfc0`,
/// `0x140cfc110`); that the lists run in the order of the rarity table
/// `0x143801da0`, white to black, is INFERRED. `rate_table` is the agent's
/// weights scaled to [`DRAW_RATE_WHOLE`] in steps of 100, so the screen's
/// shares add up to 100.0%; `rate_player_num` counts the pool's players of
/// each rarity the agent can draw. `sub1` and `sub2` are left out: this
/// server draws from one table. Answering marks the agent's rates as
/// checked for [`market_agent_list`].
pub fn draw_rate(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let agent = econ
        .agent(request.num("agent_id").unwrap_or(0))
        .filter(|a| a.open(now))
        .ok_or("ERR_REFUSED")?;
    let rated: Vec<(Rarity, i64, usize)> = agent
        .by_rarity
        .iter()
        .map(|(r, w, ids)| (*r, *w, ids.len()))
        .collect();
    reply.set_record("main", rate_record(&rated));
    book.agents_checked.insert(agent.id);
    Ok(())
}

/// `{rate_table, rate_player_num}` for weights by rarity, as the draw rate
/// screen reads it ([`draw_rate`]); also the scout set's `rate` (READ,
/// handler `0x14110a630` copies both lists, index by index).
pub fn rate_record(by_rarity: &[(Rarity, i64, usize)]) -> KvMessage {
    let total: i64 = by_rarity.iter().map(|(_, w, _)| *w).sum();
    let steps = DRAW_RATE_WHOLE / 100;
    let mut rates: Vec<i64> = Vec::new();
    let mut counts: Vec<i64> = Vec::new();
    for r in Rarity::ALL {
        let held = by_rarity.iter().find(|(rr, _, _)| *rr == r);
        rates.push(held.map_or(0, |(_, w, _)| if total > 0 { w * steps / total } else { 0 }));
        counts.push(held.map_or(0, |(_, _, n)| *n as i64));
    }
    // Integer shares fall short of the whole by at most one step per
    // rarity; the first rarity with a weight takes the rest, as the screen
    // itself would.
    let short = steps - rates.iter().sum::<i64>();
    if let Some(first) = rates.iter_mut().find(|r| **r > 0) {
        *first += short;
    }
    let mut main = KvMessage::new();
    main.set_num_array(
        "rate_table",
        &rates.iter().map(|r| r * 100).collect::<Vec<_>>(),
    )
    .set_num_array("rate_player_num", &counts);
    main
}

/// The most of a pool `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST` lists.
/// CHOSEN: a pool can be the whole database, tens of thousands of players,
/// and a reply that large is untested against the client.
pub const PROCURABLE_MAX: usize = 500;

/// `CMD_GET_MYCLUB_PROCURABLE_GAMEPLAYERLIST` (READ, `0x141d9e740`): who the
/// agent can sign, at most [`PROCURABLE_MAX`].
///
/// `agent_id` 0 is the Contract tab's Full Player List. READ: Y on the
/// main menu's agent tile (`MyClubMainMenuChoiceAgent`, vtable
/// `0x1427b6658`, hint text `0x230017e` set at `0x140e24a30`) leaves the menu
/// by its `gameplayerlist` exit (`0x140e21160`); the request takes `agent_id`
/// from the myClub agent state's `+0x390` (`0x141109b50`), which only the
/// agent list screen sets (`0x140cfeec0`, `0x140cfeff0`, `0x140d19820`), so
/// from the menu it is 0. With 0 the reply handler (`0x141109cf0`) also fills
/// the state's second list (`+0x8b0`), and `OnlineMyClubGetProcurableGameplayerList`
/// (`0x1413e1aa0`) shows "No content available" (`0xce010d`) when the
/// first list (`+0x8d0`, `0x1413e6a10`) is empty. INFERRED: that 0 asks for
/// every open agent's players; this server answers the open agents' pools
/// together, each player once, the top agents' (`TA_SINGLE`) left out since
/// the menu has their own tile.
pub fn procurable(econ: &Economy, request: &KvMessage, now: i64, reply: &mut KvMessage) {
    let cat = &econ.catalogue;
    let ids: Vec<i64> = match request.num("agent_id").unwrap_or(0) {
        0 => {
            let mut seen = std::collections::HashSet::new();
            econ.agents()
                .iter()
                .filter(|a| a.open(now) && a.kind != "TA_SINGLE")
                .flat_map(|a| a.pool.to_vec())
                .filter(|gid| seen.insert(*gid))
                .take(PROCURABLE_MAX)
                .collect()
        }
        id => econ
            .agent(id)
            .map(|a| a.pool.iter().copied().take(PROCURABLE_MAX).collect())
            .unwrap_or_default(),
    };
    let list: Vec<KvMessage> = ids
        .iter()
        .map(|gid| {
            let mut m = KvMessage::new();
            m.set_num("gameplayer_id", *gid).set_num(
                "level_limit",
                cat.config.levels.cap.get(rarity_of(cat, *gid)),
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
}

/// `CMD_USE_MYCLUB_AGENT` (READ, `0x141c90000`): charge, draw
/// `get_player_num` cards, add them. The draw is CHOSEN: a rarity by the
/// agent's weights, then a player of that rarity from its pool, uniformly.
pub fn use_agent(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let agent = econ
        .agent(request.num("agent_id").unwrap_or(0))
        .filter(|a| a.open(now))
        .ok_or("ERR_REFUSED")?;
    let used = book.agent_uses.get(&agent.id).copied().unwrap_or(0);
    if agent.limit > 0 && used >= agent.limit {
        return Err("ERR_REFUSED");
    }
    if book.cards.len() + agent.draws as usize > cat.config.inventory_max {
        return Err("ERR_TOOMANYRECORDS");
    }
    let coins = pays_in_coins(request);
    let price = if coins { agent.coins } else { agent.gp };
    // 0 is "not sold in this currency", except for the tutorial agent's
    // coins, which are its free use.
    let tutorial = cat
        .tutorial_agent
        .as_ref()
        .is_some_and(|t| t.id == agent.id);
    if price < 0 || (price == 0 && !(tutorial && coins)) {
        return Err("ERR_REFUSED");
    }
    charge(book, coins, price)?;
    let total: i64 = agent.by_rarity.iter().map(|(_, w, _)| *w).sum();
    let designated = crate::pes2021_myclub_scouts::designated(book);
    let mut drawn = Vec::new();
    for _ in 0..agent.draws {
        let mut pick = econ.below(total as usize) as i64;
        let (_, _, ids) = agent
            .by_rarity
            .iter()
            .find(|(_, w, _)| {
                pick -= w;
                pick < 0
            })
            .expect("weights sum to the total");
        // A Special Scout's player is kept for it, so the tutorial's scouts
        // still find him. CHOSEN.
        let free: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|g| !designated.contains(g))
            .collect();
        let ids = if free.is_empty() { ids.clone() } else { free };
        let gid = ids[econ.below(ids.len())];
        let uid = book.add_card(gid, cat.config.contracts.length, Source::Agent, now);
        book.ledger(
            cat.config.history_keep,
            now,
            "SIGN",
            ("PLAYER", gid, 1),
            ("", 0, 0),
        );
        drawn.push(uid);
    }
    if price > 0 {
        book.ledger(
            cat.config.history_keep,
            now,
            "CONSUMPTION",
            ("", 0, 0),
            (currency(coins), 0, price),
        );
    }
    book.agent_uses.insert(agent.id, used + 1);
    crate::pes2021_myclub_achievements::progress(
        econ,
        book,
        "GET_PLAYER_BY_AGENT",
        drawn.len() as i64,
    );
    // The client moves itself to the scout step after the tutorial agent and
    // does not tell the server (READ, `0x1413eb3b9` sets the user record's
    // step to 3; no `CMD_SEND_MYCLUB_PROGRESS_STATUS` follows, OBSERVED), so
    // the server follows, and a relaunch resumes at the scout step.
    if tutorial && at_agent_step(book) {
        book.wallet.progress = PROGRESS[3].to_string();
    }
    let cards: Vec<KvMessage> = drawn
        .iter()
        .filter_map(|u| book.card(*u))
        .map(|c| card_record(cat, c))
        .collect();
    reply.set_num("gameplayer_list_num", cards.len() as i64);
    reply.set_list("gameplayer_list", cards);
    balances(book, reply);
    Ok(())
}
