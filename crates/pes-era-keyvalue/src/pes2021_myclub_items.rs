//! PES 2021 myClub's Use Item commands for managers and players: the
//! Management Skills Boost, the Familiarity Boost, the Skill Trainer and the
//! Position Trainer. `docs/pes2021-community-myclub.md`, "Manager and skill
//! items", is the design.
//!
//! # What was read
//!
//! - Each reply handler takes the items off the client's own count before it
//!   reads anything else (READ: `CMD_USE_MYCLUB_MANAGEMENT_ITEM` `0x1410aa110`
//!   type 6 `IMPROVE_MANAGEMENT` by the request's `use_count`;
//!   `CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM` `0x1410a7e20` type 5;
//!   `CMD_USE_MYCLUB_ADD_SKILL_ITEM` `0x1410da6e0` type 8 `ADD_SKILL` by one;
//!   `CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM` `0x1410dbbf0` type 9 by
//!   `use_count`). The handlers are slot 9 of each command object's vtable.
//! - The manager handlers convert the reply's `coach` record (`0x14101cb80`,
//!   the held-manager converter) and put it in place of the held manager and
//!   of its copy in each of the three squads. So the reply is the whole
//!   manager record, as `CMD_GET_MYCLUB_COACHLIST` lists it.
//! - The skill handler keeps the card as it was, zeroes a new record,
//!   applies the reply's `result_parameters` to it (`0x14102ccb0`, exactly
//!   108 values) and copies it into the card, applies the same array's
//!   position ratings and skill flags (indices 1 to 13 and 67 to 107, the
//!   converter's mode 1) to the card's second record, and sets the card's
//!   `add_skill_id` from the reply; the result screen compares old and new.
//!   So a reply without `result_parameters` left the card at zero abilities.
//!   The position handler does the same with `result_parameters` alone. The
//!   array is the card's 108 values
//!   (`crate::pes2021_myclub_economy::card_parameters`).
//! - A skill id indexes the client's player skill table of 41 entries
//!   (`0x1427dd2c0`, name and description text ids; `0x140ea8670` returns
//!   nothing for an index of 41 or more): 0 Scissors Feint ... 40 Fighting
//!   Spirit. `add_skill_id` is not that index: it is a second numbering the
//!   client maps onto the table ([`ADD_SKILL_ORDER`], READ), and each skill
//!   is a flag among the 108 values ([`SKILL_PARAMETER`], READ).
//! - The client's words (English text pack): Management Skills "cannot be
//!   used if a manager already has Management Skills that have reached
//!   1,200" (`0x790112`); a Familiarity Boost uses "All items ... even if
//!   Familiarity (％) reaches the maximum 120％" (`0x22601f7`); a Skill
//!   Trainer teaches "one player skill ... chosen at random based on the
//!   player's Position Training" (`0x2260293`), and a second use exchanges
//!   the one learned before (`0x2260294`); a Position Trainer "Maxes out
//!   one random low-compatibility Position" (`0x2260298`). `ERR_MANAGEMENT_MAX` and `ERR_ADAPTABILITY_MAX` are the
//!   client's own result codes.
//!
//! # What is CHOSEN
//!
//! What a boost adds (`[myclub.manager_items]`), that `adaptability_rate` is
//! the Familiarity (％) the boost raises (INFERRED from the item's name,
//! `IMPROVE_TEAM_ADAPTABILITY_RATE`), the skill drawn uniformly from the 41
//! but the one the card holds, and `ERR_REFUSED` when the items are short or
//! `ERR_NOTFOUND`/`ERR_PLAYERNOTEXIST` for a manager or card not held. A
//! Position Trainer raises one position rating (indices 1 to 13 of the
//! parameters, two bits, 2 the highest) to 2, drawn uniformly from the
//! outfield ratings below 2; a goalkeeper is refused with `ERR_REFUSED`, a
//! card with fewer such ratings than items used with the client's own
//! `ERR_ADD_POSITION_FULL` (READ, result table `0x1438027f8`). The skill a Skill
//! Trainer teaches is sent as `add_skill_id` alone, not also as a skill flag
//! in `result_parameters`.

use pes_proto::KvMessage;

use crate::pes2021_myclub_book::{Book, Economy, HeldCoach};
use crate::pes2021_myclub_catalogue::CoachEntry;
use crate::pes2021_myclub_economy::card_parameters;
use crate::pes2021_myclub_presents::{held, take_one};
use pes_gamedata::pesdb;

pub const IMPROVE_TEAM_ADAPTABILITY_RATE: i64 = 5;
pub const IMPROVE_MANAGEMENT: i64 = 6;
pub const ADD_SKILL: i64 = 8;
pub const ADD_POSITION_APTITUDE: i64 = 9;
pub const TACTICS_TRAINING: i64 = 4;

/// Management Skills a boost stops at (READ, text `0x790112`).
pub const MANAGEMENT_MAX: i64 = 1_200;
/// Familiarity (％) a boost stops at: 120％ (READ, text `0x22601f7`), in the
/// wire's unit. `adaptability_rate` is thousandths of a percent: the boost's
/// result screen (`0x140d030f0`) divides the manager's value by 1000.0 (the
/// float at `0x142573e34`) and prints it as a percent (READ), and a manager
/// sent with 60 shows "0.06％" (OBSERVED 2026-10-06).
pub const FAMILIARITY_MAX: i64 = 120_000;
/// A held familiarity below 1％ comes from records written when this server
/// counted whole percent in this field; it is ignored, so the manager's own
/// rate stands.
const FAMILIARITY_FLOOR: i64 = 1_000;
/// Player skills in the client's table (READ, `0x1427dd2c0`).
pub const SKILLS: i64 = 41;

/// A held manager's Management Skills: its own and its boosts.
pub fn management(k: &CoachEntry, held: &HeldCoach) -> i64 {
    (k.management + held.management_add).min(MANAGEMENT_MAX.max(k.management))
}

/// A held manager's Familiarity (％): a boost's, else its own.
pub fn familiarity(k: &CoachEntry, held: &HeldCoach) -> i64 {
    if held.familiarity >= FAMILIARITY_FLOOR {
        held.familiarity
    } else {
        k.adaptability_rate
    }
}

fn use_count(request: &KvMessage) -> i64 {
    request.num("use_count").unwrap_or(1).max(1)
}

/// Take `n` items of `item_type`, or none when fewer are held.
fn spend(book: &mut Book, item_type: i64, n: i64) -> Result<(), &'static str> {
    if held(book, item_type) < n {
        return Err("ERR_REFUSED");
    }
    for _ in 0..n {
        take_one(book, item_type);
    }
    Ok(())
}

fn held_coach(book: &Book, request: &KvMessage) -> Result<usize, &'static str> {
    let uid = request.num("coach_unique_id").unwrap_or(0);
    book.coaches
        .iter()
        .position(|h| h.uid == uid)
        .ok_or("ERR_NOTFOUND")
}

fn answer_coach(econ: &Economy, book: &Book, at: usize, reply: &mut KvMessage) {
    reply.set_record(
        "coach",
        crate::pes2021_myclub_economy::coach_record(&econ.catalogue, &book.coaches[at]),
    );
}

/// `CMD_USE_MYCLUB_MANAGEMENT_ITEM` (`coach_unique_id`, `use_count`; reads
/// `coach{manager}`, READ `0x141bfc0e0`).
pub fn use_management(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let at = held_coach(book, request)?;
    let k = cat
        .coaches
        .get(&book.coaches[at].cid)
        .ok_or("ERR_NOTFOUND")?;
    let before = management(k, &book.coaches[at]);
    if before >= MANAGEMENT_MAX {
        return Err("ERR_MANAGEMENT_MAX");
    }
    let n = use_count(request);
    spend(book, IMPROVE_MANAGEMENT, n)?;
    let after = (before + cat.config.manager_items.management * n).min(MANAGEMENT_MAX);
    book.coaches[at].management_add += after - before;
    book.ledger(
        cat.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("ITEM", IMPROVE_MANAGEMENT, n),
    );
    answer_coach(econ, book, at, reply);
    Ok(())
}

/// `CMD_USE_MYCLUB_ADAPTABILITY_RATE_ITEM` (`coach_unique_id`, `use_count`;
/// reads `coach{manager}`, READ `0x141bf4540`). Every item named is spent,
/// past the cap too, as the client's confirmation says.
pub fn use_familiarity(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let cat = &econ.catalogue;
    let at = held_coach(book, request)?;
    let k = cat
        .coaches
        .get(&book.coaches[at].cid)
        .ok_or("ERR_NOTFOUND")?;
    let before = familiarity(k, &book.coaches[at]);
    if before >= FAMILIARITY_MAX {
        return Err("ERR_ADAPTABILITY_MAX");
    }
    let n = use_count(request);
    spend(book, IMPROVE_TEAM_ADAPTABILITY_RATE, n)?;
    book.coaches[at].familiarity =
        (before + cat.config.manager_items.familiarity * n).min(FAMILIARITY_MAX);
    book.ledger(
        cat.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("ITEM", IMPROVE_TEAM_ADAPTABILITY_RATE, n),
    );
    answer_coach(econ, book, at, reply);
    Ok(())
}

fn owned_card(book: &Book, request: &KvMessage) -> Result<i64, &'static str> {
    let uid = request.num("gameplayer_unique_id").unwrap_or(0);
    match book.card(uid) {
        Some(c) if !c.rental => Ok(uid),
        _ => Err("ERR_PLAYERNOTEXIST"),
    }
}

/// Where each of the 41 skills sits among a card's 108 values: skill `s`
/// is the flag at index `SKILL_PARAMETER[s]`. READ: `0x1414c5d50` maps a
/// skill index below 41 through the table at `0x142983b20` (and anything
/// else to 67); the Skill Trainer screen reads each skill's flag through
/// it. Checked live: T. Pietermaat's seven flags (71, 79, 80, 91, 94, 99,
/// 103) are the seven skills his card lists (OBSERVED 2026-10-06).
pub const SKILL_PARAMETER: [usize; 41] = [
    67, 104, 68, 69, 70, 105, 71, 72, 99, 73, 74, 98, 106, 75, 100, 101, 76, 77, 78, 79, 107, 80,
    81, 82, 83, 95, 84, 85, 102, 86, 87, 96, 97, 88, 89, 90, 103, 91, 92, 93, 94,
];

/// The skill each `add_skill_id` names, as an index of the client's skill
/// table: `add_skill_id` `v` is skill `ADD_SKILL_ORDER[v]`. READ: the card's
/// taught skill goes through `0x141015570`, a switch (jump table at
/// `0x1410156dc`) from the stored id to the table index, before the Skill
/// Trainer screen names it or leaves it out of the held skills. OBSERVED
/// 2026-10-06: `add_skill_id` 11 showed as the table's 18, "One-time
/// Shot".
pub const ADD_SKILL_ORDER: [i64; 41] = [
    0, 2, 3, 4, 6, 7, 9, 10, 13, 16, 17, 18, 19, 21, 22, 23, 24, 26, 27, 29, 30, 33, 34, 35, 37,
    38, 39, 40, 25, 31, 32, 11, 8, 14, 15, 28, 36, 1, 5, 12, 20,
];

/// The goalkeeping skills by their index in the client's skill table
/// (READ names, `0x1427dd2c0`: GK Low Punt, GK High Punt, GK Long Throw, GK
/// Penalty Saver). CHOSEN: taught to goalkeepers only, so that "chosen at
/// random based on the player's Position" (`0x2260293`) holds at least that
/// far.
pub const GOALKEEPER_SKILLS: [i64; 4] = [27, 28, 30, 32];

pub const SKILLS_HELD_MAX: usize = 10;

/// `CMD_USE_MYCLUB_ADD_SKILL_ITEM` (`gameplayer_unique_id`; reads
/// `result_parameters`, `add_skill_id`, READ `0x141cda980`): one Skill
/// Trainer teaches the card a skill it does not hold, replacing one taught
/// before, drawn uniformly (CHOSEN), a goalkeeping skill only to a
/// goalkeeper. The skill goes out as its `add_skill_id`
/// ([`ADD_SKILL_ORDER`]) and the card keeps that id plus one (0 is none). A
/// card already holding [`SKILLS_HELD_MAX`] is refused, as the client
/// refuses it before asking.
pub fn use_skill(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let uid = owned_card(book, request)?;
    let had = book.card(uid).map_or(0, |c| c.add_skill);
    let taught = usize::try_from(had - 1)
        .ok()
        .and_then(|v| ADD_SKILL_ORDER.get(v))
        .copied();
    let own = book
        .card(uid)
        .and_then(|c| card_parameters(&econ.catalogue, c));
    let holds = |s: i64| {
        own.as_ref()
            .is_some_and(|p| p.get(SKILL_PARAMETER[s as usize]).is_some_and(|v| *v != 0))
    };
    let keeper = own
        .as_ref()
        .is_some_and(|p| p[pesdb::REGISTERED_POSITION] == 0);
    let open: Vec<i64> = (0..SKILLS)
        .filter(|&s| !holds(s) && Some(s) != taught && (keeper || !GOALKEEPER_SKILLS.contains(&s)))
        .collect();
    if (0..SKILLS)
        .filter(|&s| holds(s) && Some(s) != taught)
        .count()
        >= SKILLS_HELD_MAX
        || open.is_empty()
    {
        return Err("ERR_ADD_SKILL_FULL");
    }
    spend(book, ADD_SKILL, 1)?;
    let skill = open[econ.below(open.len())];
    let wire = ADD_SKILL_ORDER
        .iter()
        .position(|s| *s == skill)
        .expect("every skill has an id") as i64;
    book.card_mut(uid).expect("held").add_skill = wire + 1;
    book.ledger(
        econ.catalogue.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("ITEM", ADD_SKILL, 1),
    );
    reply.set_num("add_skill_id", wire);
    if let Some(p) = book
        .card(uid)
        .and_then(|c| card_parameters(&econ.catalogue, c))
    {
        reply.set_num_array("result_parameters", &p);
    }
    Ok(())
}

/// `CMD_USE_MYCLUB_ADD_POSITION_APTITUDE_ITEM` (`gameplayer_unique_id`,
/// `use_count`; reads `result_parameters`, READ `0x141cdf550`): each item
/// raises one outfield position rating below the maximum to it (module
/// note). The card keeps the raised ratings.
pub fn use_position(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let uid = owned_card(book, request)?;
    let n = use_count(request);
    let card = book.card(uid).cloned().ok_or("ERR_PLAYERNOTEXIST")?;
    let params = card_parameters(&econ.catalogue, &card).ok_or("ERR_PLAYERNOTEXIST")?;
    let gk = pesdb::POSITION_RATING[0];
    if params[pesdb::REGISTERED_POSITION] == 0 {
        return Err("ERR_REFUSED");
    }
    let max = i64::from(pesdb::POSITION_RATING_MAX);
    let mut low: Vec<usize> = (1..=13).filter(|&i| i != gk && params[i] < max).collect();
    if (low.len() as i64) < n {
        return Err("ERR_ADD_POSITION_FULL");
    }
    spend(book, ADD_POSITION_APTITUDE, n)?;
    let mut positions = card.positions;
    for _ in 0..n {
        let i = low.swap_remove(econ.below(low.len()));
        positions |= 1 << i;
    }
    book.card_mut(uid).expect("held").positions = positions;
    book.ledger(
        econ.catalogue.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("ITEM", ADD_POSITION_APTITUDE, n),
    );
    if let Some(p) = book
        .card(uid)
        .and_then(|c| card_parameters(&econ.catalogue, c))
    {
        reply.set_num_array("result_parameters", &p);
    }
    Ok(())
}

// Tactical Training: `docs/pes2021-community-myclub.md`, "Tactical
// Training".

/// A card's `concept{...}`, in the order the card decoder reads them (READ,
/// `0x141caf021`-`0x141caf6b7`); the card converter copies the 14 as bytes
/// into the card at `+0x28` (READ, `0x14101d600`).
pub const CONCEPT_FIELDS: [&str; 14] = [
    "transition_counter",
    "transition_possession",
    "build_up_long",
    "build_up_short",
    "attacking_area_side",
    "attacking_area_center",
    "mobility_fix",
    "mobility_float",
    "defence_type_forecheck",
    "defence_type_retreat",
    "press_rule_net_defence",
    "press_rule_seal_off",
    "first_df_aggressive",
    "first_df_safety",
];

/// The highest tactical prowess (READ, text `0x790110`: "the highest rating
/// for tactical prowess of 99").
pub const CONCEPT_MAX: i64 = 99;

/// Squads smaller than this train better (READ, text `0x22601f6`: "fewer
/// than 17 players registered").
pub const SMALL_SQUAD: usize = 17;

/// `concept{...}` for a card Tactical Training has set; `None` before, so a
/// card the server never trained is sent as it always was.
pub fn concept_record(card: &crate::pes2021_myclub_book::Card) -> Option<KvMessage> {
    (card.concept.len() == CONCEPT_FIELDS.len()).then(|| {
        let mut m = KvMessage::new();
        for (name, value) in CONCEPT_FIELDS.iter().zip(&card.concept) {
            m.set_num(name, *value);
        }
        m
    })
}

/// `CMD_USE_MYCLUB_TACTICAL_TRAINING` (request `squad_id, coach_unique_id,
/// is_offensive_formation, use_count`; reply `gameplayer_list[card]`, READ
/// decoder `0x141c08960`). READ: the reply handler (`0x1410ac600`) converts
/// each listed card into the held one (`0x14101d600`, which copies the 14
/// `concept` values) and takes `use_count` of item type 4
/// (`TACTICS_TRAINING`) off its own count; the confirmation
/// (`0x1413f0790`) sends `use_count` from the screen, at least 1.
///
/// CHOSEN: each item adds `[myclub.tactical_training] step` to all 14 values
/// of every member of the squad, up to 99, from `base` for a card never
/// trained; doubled for a squad of fewer than 17 members or one holding a
/// member at 99 (the client's own text, `0x22601f6`). Which option of each
/// Team Instruction the selected Preset Tactic uses is in the client's game
/// plan, which this server keeps but does not decode, so both options of
/// each are raised. `ERR_CONCEPT_ALL_MAX` (the client's own code) when every
/// member is at 99 everywhere, `ERR_REFUSED` when the items are short or the
/// squad is empty.
pub fn use_tactical_training(
    econ: &Economy,
    book: &mut Book,
    request: &KvMessage,
    members: &[i64],
    now: i64,
    reply: &mut KvMessage,
) -> Result<(), &'static str> {
    let c = &econ.catalogue.config.tactical_training;
    let n = use_count(request);
    let held: Vec<i64> = members
        .iter()
        .copied()
        .filter(|u| book.card(*u).is_some())
        .collect();
    if held.is_empty() {
        return Err("ERR_REFUSED");
    }
    let base = c.base.clamp(0, CONCEPT_MAX);
    let values = |card: &crate::pes2021_myclub_book::Card| {
        if card.concept.len() == CONCEPT_FIELDS.len() {
            card.concept.clone()
        } else {
            vec![base; CONCEPT_FIELDS.len()]
        }
    };
    let all: Vec<Vec<i64>> = held
        .iter()
        .filter_map(|u| book.card(*u))
        .map(values)
        .collect();
    if all.iter().all(|v| v.iter().all(|x| *x >= CONCEPT_MAX)) {
        return Err("ERR_CONCEPT_ALL_MAX");
    }
    let boosted =
        held.len() < SMALL_SQUAD || all.iter().any(|v| v.iter().any(|x| *x >= CONCEPT_MAX));
    let add = c.step.max(0) * n * if boosted { 2 } else { 1 };
    spend(book, TACTICS_TRAINING, n)?;
    let mut list = Vec::new();
    for uid in &held {
        let card = book.card_mut(*uid).expect("held");
        let next: Vec<i64> = values(card)
            .iter()
            .map(|x| (x + add).min(CONCEPT_MAX))
            .collect();
        card.concept = next;
        list.push(crate::pes2021_myclub_economy::card_record(
            &econ.catalogue,
            book.card(*uid).expect("held"),
        ));
    }
    book.ledger(
        econ.catalogue.config.history_keep,
        now,
        "CONSUMPTION",
        ("", 0, 0),
        ("ITEM", TACTICS_TRAINING, n),
    );
    reply.set_list("gameplayer_list", list);
    Ok(())
}

/// `CMD_GET_OFFMODE_PLAYER_PARAMETERLIST` (request `home_player_list`,
/// `away_player_list`, `is_equalization`; reply `home_param_playerlist` and
/// `away_param_playerlist`, each `[{gameplayer_id_info{gameplayer_unique_id,
/// gameplayer_id}, parameters}]`). READ: sent by the match menu
/// (`MatchMenu`, constructor `0x140aa4980`), and its handler (`0x1410237b0`)
/// applies each element's `parameters` (`0x14102ccb0`, exactly 108 values)
/// to the match slot of the same index, home then away, so every requested
/// player gets an element in request order. A card of the asker's that
/// differs from its database record (a Position Trainer) carries its 108
/// values; every other element carries none, which leaves the client's own
/// record. `is_equalization` is not read and changes nothing (CHOSEN).
///
/// `CMD_GET_PLAYER_PARAMETERLIST` is not answered: the client has its
/// serializer and decoder but no command object for it (the class
/// `CommandObjectCmdGetPlayerParameterlist` does not exist, unlike every
/// command the client sends), so it is never sent (INFERRED from the
/// missing class).
pub fn offmode_parameters(econ: &Economy, book: &Book, request: &KvMessage, reply: &mut KvMessage) {
    for (asked, answered) in [
        ("home_player_list", "home_param_playerlist"),
        ("away_player_list", "away_param_playerlist"),
    ] {
        let elements: Vec<KvMessage> = match request.get(asked) {
            Some(pes_proto::KvValue::List(l)) => l.clone(),
            Some(pes_proto::KvValue::Record(r)) => vec![r.clone()],
            _ => Vec::new(),
        };
        let list: Vec<KvMessage> = elements
            .iter()
            .map(|e| {
                let uid = e.num("gameplayer_unique_id").unwrap_or(0);
                let gid = e.num("gameplayer_id").unwrap_or(0);
                let mut id = KvMessage::new();
                id.set_num("gameplayer_unique_id", uid)
                    .set_num("gameplayer_id", gid);
                let mut m = KvMessage::new();
                m.set_record("gameplayer_id_info", id);
                if let Some(p) = book
                    .card(uid)
                    .filter(|c| c.gid == gid && c.positions != 0)
                    .and_then(|c| card_parameters(&econ.catalogue, c))
                {
                    m.set_num_array("parameters", &p);
                }
                m
            })
            .collect();
        reply.set_list(answered, list);
    }
}
