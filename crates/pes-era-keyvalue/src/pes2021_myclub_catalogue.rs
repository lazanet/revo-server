//! The myClub catalogue: every card a player can hold and every rule that
//! prices it, built once at start-up from the operator's game database
//! (`pes_gamedata`) and `[myclub]` (`crate::pes2021_myclub_config`), checked,
//! and shared read-only by every connection.
//!
//! Spellings the client compares against are its own (READ, table addresses
//! from `corpus/pes2021/reference/enum-tables.txt`). Which field each table
//! serves is INFERRED by name unless a converter ties it: `default_rarity`'s
//! is READ (`0x1410e1f8c`).

use std::collections::{BTreeMap, HashMap};

use crate::pes2021_myclub_config::{AgentConfig, CoachConfig, MyclubConfig};
use pes_gamedata::pesdb;

/// `cpu_level`, table `0x143801ce8`.
pub const CPU_LEVELS: [&str; 7] = [
    "VERYEASY", "EASY", "NORMAL", "HARD", "VERYHARD", "HARDEST", "LEGEND",
];
/// `progress_status`, table `0x143801090`, in table order.
pub const PROGRESS: [&str; 6] = [
    "PROGRESS_CREATE_TEAM",
    "PROGRESS_MEMBER_CHANGE",
    "PROGRESS_CONTRACT_SPECIAL_AGENT",
    "PROGRESS_SCOUT_SETTING",
    "PROGRESS_INFO_MYCLUB",
    "PROGRESS_CONTINUE_MYCLUB",
];

/// A squad a match can field. CHOSEN: 11 starters and 7 substitutes, the
/// number a club's own squad in the database runs to and more than the
/// client's `NOT_ENOUGH_PLAYER` verdict can want.
pub const SQUAD_SIZE: usize = 18;
/// Players offered on loan at creation when none are configured. CHOSEN.
pub const RENTAL_OFFERS: usize = 5;
/// The Loan Contract market's default size (CHOSEN).
pub const LOAN_OFFERS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rarity {
    White,
    Bronze,
    Silver,
    Gold,
    Black,
}

impl Rarity {
    pub const ALL: [Rarity; 5] = [
        Rarity::White,
        Rarity::Bronze,
        Rarity::Silver,
        Rarity::Gold,
        Rarity::Black,
    ];

    /// Table `0x143801da0`.
    pub fn wire(self) -> &'static str {
        match self {
            Rarity::White => "PLAYER_RARITY_WHITE",
            Rarity::Bronze => "PLAYER_RARITY_BRONZE",
            Rarity::Silver => "PLAYER_RARITY_SILVER",
            Rarity::Gold => "PLAYER_RARITY_GOLD",
            Rarity::Black => "PLAYER_RARITY_BLACK",
        }
    }

    /// The config's own spelling (`gold`) or the client's.
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim().to_ascii_uppercase();
        let t = t.strip_prefix("PLAYER_RARITY_").unwrap_or(&t);
        Some(match t {
            "WHITE" => Rarity::White,
            "BRONZE" => Rarity::Bronze,
            "SILVER" => Rarity::Silver,
            "GOLD" => Rarity::Gold,
            "BLACK" => Rarity::Black,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Win,
    Draw,
    Loss,
}

impl Outcome {
    /// `game_res`, INFERRED to read table `0x143800eb8` (`WIN DRAW LOSE`).
    pub fn wire(self) -> &'static str {
        match self {
            Outcome::Win => "WIN",
            Outcome::Draw => "DRAW",
            Outcome::Loss => "LOSE",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "WIN" => Outcome::Win,
            "DRAW" => Outcome::Draw,
            "LOSE" => Outcome::Loss,
            _ => return None,
        })
    }
}

/// One player a card can be made of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerEntry {
    pub id: i64,
    pub name: String,
    /// The first club `PlayerAssignment.bin` puts this player in.
    pub team_id: Option<i64>,
    /// That club's shirt number for this player.
    pub number: Option<i64>,
    pub overall: i64,
    /// The client's 108 values for this player, read from its database
    /// record (`pes_gamedata::pesdb::parameters`).
    pub parameters: [u8; pesdb::PARAMETERS],
}

/// Whether a player's registered position is GK: parameter 0 is the
/// registered position and 0 is GK (`pesdb::REGISTERED_POSITION`).
pub fn is_goalkeeper(entry: &PlayerEntry) -> bool {
    entry.parameters[pesdb::REGISTERED_POSITION] == 0
}

/// A club, with its squad in the database's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Club {
    pub id: i64,
    pub name: String,
    pub short_name: String,
    /// `(gameplayer_id, shirt number)`, squad order.
    pub members: Vec<(i64, i64)>,
}

/// `type` of an agent, table `0x143801e48`.
pub const AGENT_TYPES: [&str; 4] = ["SA_RANDOM_BOX", "SA_COMP_BOX", "SA_SINGLE", "TA_SINGLE"];

/// An agent, with its pool split by rarity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub gp: i64,
    pub coins: i64,
    pub draws: i64,
    pub limit: i64,
    pub opens: Option<i64>,
    pub closes: Option<i64>,
    /// `(rarity, weight, the pool's players of that rarity)`, only rarities
    /// with a weight and at least one player.
    pub by_rarity: Vec<(Rarity, i64, Vec<i64>)>,
    /// The whole pool.
    pub pool: Vec<i64>,
}

impl Agent {
    pub fn open(&self, now: i64) -> bool {
        self.opens.is_none_or(|t| now >= t) && self.closes.is_none_or(|t| now < t)
    }
}

/// A manager a player can hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoachEntry {
    pub id: i64,
    pub name: String,
    pub gp: i64,
    pub coins: i64,
    pub contract: i64,
    pub overall: i64,
    pub management: i64,
    pub adaptability_rate: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Catalogue {
    pub players: HashMap<i64, PlayerEntry>,
    pub clubs: BTreeMap<i64, Club>,
    pub coaches: BTreeMap<i64, CoachEntry>,
    pub pools: BTreeMap<String, Vec<i64>>,
    /// Clubs whose first 18 make a starter squad.
    pub starter_clubs: Vec<i64>,
    pub starter_coaches: Vec<i64>,
    /// Players offered on loan at creation, by `gameplayer_id`. A new club
    /// always gets one of them as a reserve, outside its 18: the client's
    /// post-creation tutorial opens the reserves and asks for a swap, and
    /// confirming on an empty list ends the process (OBSERVED).
    pub starter_rentals: Vec<i64>,
    /// Players the Loan Contract market offers, by `gameplayer_id`
    /// (`[myclub.loans]`).
    pub loan_offers: Vec<i64>,
    /// Clubs a vs COM opponent is drawn from.
    pub com_clubs: Vec<i64>,
    /// Managers on sale, in the order configured.
    pub market_coaches: Vec<i64>,
    pub agents: Vec<Agent>,
    /// [`crate::pes2021_myclub_config::TutorialAgent`], when enabled; not in
    /// [`Self::agents`], so the market lists it only during the tutorial.
    pub tutorial_agent: Option<Agent>,
    /// The update pack the database came from, 0 for the base pack.
    pub datapack: u32,
    pub config: MyclubConfig,
}

impl Catalogue {
    /// Build and check. `overrides` is the content of
    /// [`MyclubConfig::overall_overrides`], when one is configured. Every
    /// error names the entry and the value.
    pub fn build(
        config: MyclubConfig,
        db: &pes_gamedata::Database,
        overrides: Option<&str>,
    ) -> Result<Self, String> {
        let c = &config;
        let mut overall_of: HashMap<i64, i64> = HashMap::new();
        if let Some(text) = overrides {
            for (n, line) in text.lines().enumerate() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let mut parts = line.split(['\t', ',', ' ']).filter(|p| !p.is_empty());
                let (Some(id), Some(ov)) = (parts.next(), parts.next()) else {
                    return Err(format!(
                        "[myclub] overall_overrides line {}: expected `gameplayer_id overall`",
                        n + 1
                    ));
                };
                if id == "gameplayer_id" {
                    continue;
                }
                let (Ok(id), Ok(ov)) = (id.parse::<i64>(), ov.parse::<i64>()) else {
                    return Err(format!(
                        "[myclub] overall_overrides line {}: {line:?} is not two numbers",
                        n + 1
                    ));
                };
                overall_of.insert(id, ov);
            }
        }

        let mut first_club: HashMap<i64, (i64, i64)> = HashMap::new();
        let mut clubs: BTreeMap<i64, Club> = db
            .teams
            .iter()
            .map(|t| {
                (
                    i64::from(t.id),
                    Club {
                        id: t.id.into(),
                        name: t.name.clone(),
                        short_name: t.short_name.clone(),
                        members: Vec::new(),
                    },
                )
            })
            .collect();
        let mut ordered: Vec<&pes_gamedata::pesdb::Assignment> = db.assignments.iter().collect();
        ordered.sort_by_key(|a| (a.team_id, a.order));
        let known: std::collections::HashSet<i64> =
            db.players.iter().map(|p| i64::from(p.id)).collect();
        for a in ordered {
            let (pid, tid) = (i64::from(a.player_id), i64::from(a.team_id));
            if !known.contains(&pid) {
                continue;
            }
            first_club.entry(pid).or_insert((tid, i64::from(a.number)));
            if let Some(club) = clubs.get_mut(&tid) {
                club.members.push((pid, i64::from(a.number)));
            }
        }
        let players: HashMap<i64, PlayerEntry> = db
            .players
            .iter()
            .map(|p| {
                let id = i64::from(p.id);
                let club = first_club.get(&id);
                (
                    id,
                    PlayerEntry {
                        id,
                        name: if p.name.is_empty() {
                            p.short_name.clone()
                        } else {
                            p.name.clone()
                        },
                        team_id: club.map(|c| c.0),
                        number: club.map(|c| c.1),
                        overall: overall_of.get(&id).copied().unwrap_or(c.default_overall),
                        parameters: p.parameters,
                    },
                )
            })
            .collect();
        for id in overall_of.keys() {
            if !players.contains_key(id) {
                return Err(format!(
                    "[myclub] overall_overrides: gameplayer_id {id} is not in the loaded database"
                ));
            }
        }

        let mut config = config;
        fill_default_market(&mut config, &players);
        let c = &config;

        // Rules.
        let r = &c.rarity;
        if !(r.black >= r.gold && r.gold >= r.silver && r.silver >= r.bronze) {
            return Err("[myclub.rarity]: bands must not rise from black to bronze".into());
        }
        for rarity in Rarity::ALL {
            if c.levels.cap.get(rarity) < 1 {
                return Err(format!(
                    "[myclub.levels] cap.{rarity:?}: a level cap is at least 1"
                ));
            }
        }
        if c.levels.exp_per_level < 1 || !(c.levels.exp_growth >= 1.0 && c.levels.exp_growth <= 4.0)
        {
            return Err(
                "[myclub.levels]: exp_per_level is at least 1 and exp_growth between 1 and 4"
                    .into(),
            );
        }
        if c.inventory_max == 0
            || c.inventory_max
                > crate::pes2021_myclub_book::CARDS_PER_RECORD
                    * crate::pes2021_myclub_book::CARD_RECORDS
        {
            return Err(format!(
                "[myclub] inventory_max {}: between 1 and {}",
                c.inventory_max,
                crate::pes2021_myclub_book::CARDS_PER_RECORD
                    * crate::pes2021_myclub_book::CARD_RECORDS
            ));
        }
        if c.coaches_max == 0 || c.coaches_max > 200 {
            return Err(format!(
                "[myclub] coaches_max {}: between 1 and 200",
                c.coaches_max
            ));
        }
        for k in &c.coaches {
            if !(0..=crate::pes2021_myclub_items::FAMILIARITY_MAX).contains(&k.adaptability_rate) {
                return Err(format!(
                    "[[myclub.coaches]] id {}: adaptability_rate {} is thousandths of a percent, 0 to 120000 (60% is 60000)",
                    k.id, k.adaptability_rate
                ));
            }
        }
        if !(1..=crate::pes2021_myclub_items::FAMILIARITY_MAX)
            .contains(&c.manager_items.familiarity)
        {
            return Err(format!(
                "[myclub.manager_items] familiarity {}: thousandths of a percent, 1 to 120000 (10% is 10000)",
                c.manager_items.familiarity
            ));
        }
        if c.history_keep > 500 {
            return Err(format!(
                "[myclub] history_keep {}: at most 500",
                c.history_keep
            ));
        }
        crate::pes2021_myclub_weekly::validate(&c.weekly_season)?;
        crate::pes2021_myclub_auctions::validate(&c.auctions)?;
        if !c.trades.pool.is_empty() && !c.pools.iter().any(|p| p.name == c.trades.pool) {
            return Err(format!(
                "[myclub.trades] pool {:?} is not a [[myclub.pools]] name",
                c.trades.pool
            ));
        }
        if c.contracts.length < 1 || c.starter.contract < 1 {
            return Err(
                "[myclub.contracts] length and [myclub.starter] contract are at least 1 match"
                    .into(),
            );
        }
        if c.rewards.com_ladder.is_empty() {
            return Err("[myclub.rewards] com_ladder: empty".into());
        }
        for level in &c.rewards.com_ladder {
            if !CPU_LEVELS.contains(&level.as_str()) {
                return Err(format!(
                    "[myclub.rewards] com_ladder: {level:?} is not one of {}",
                    CPU_LEVELS.join(", ")
                ));
            }
        }
        if !c.rewards.com_ladder.contains(&c.rewards.com_start) {
            return Err(format!(
                "[myclub.rewards] com_start {:?} is not on com_ladder",
                c.rewards.com_start
            ));
        }

        // Pools.
        let mut pools = BTreeMap::new();
        for (i, p) in c.pools.iter().enumerate() {
            let at = format!("[[myclub.pools]] {i} ({:?})", p.name);
            if p.name.is_empty() {
                return Err(format!("{at}: name is empty"));
            }
            if pools.contains_key(&p.name) {
                return Err(format!("{at}: the name is used twice"));
            }
            for id in p.ids.iter().chain(&p.exclude) {
                if !players.contains_key(id) {
                    return Err(format!(
                        "{at}: gameplayer_id {id} is not in the loaded database"
                    ));
                }
            }
            for t in &p.teams {
                if !clubs.contains_key(t) {
                    return Err(format!("{at}: team {t} is not in the loaded database"));
                }
            }
            let mut ids: Vec<i64> = players
                .values()
                .filter(|e| {
                    p.overall
                        .is_none_or(|[lo, hi]| e.overall >= lo && e.overall <= hi)
                        && (p.teams.is_empty() || e.team_id.is_some_and(|t| p.teams.contains(&t)))
                        && (p.ids.is_empty() || p.ids.contains(&e.id))
                        && !p.exclude.contains(&e.id)
                })
                .map(|e| e.id)
                .collect();
            ids.sort_unstable();
            if ids.is_empty() {
                return Err(format!("{at}: no player matches its filters"));
            }
            pools.insert(p.name.clone(), ids);
        }

        // Clubs a squad can be made of.
        let full = |id: &i64| {
            clubs
                .get(id)
                .is_some_and(|club| club.members.len() >= SQUAD_SIZE)
        };
        let pick = |listed: &[i64], key: &str| -> Result<Vec<i64>, String> {
            if listed.is_empty() {
                return Ok(clubs.keys().copied().filter(full).collect());
            }
            for t in listed {
                if !full(t) {
                    return Err(format!("[myclub] {key}: team {t} is not in the database or has fewer than {SQUAD_SIZE} players"));
                }
            }
            Ok(listed.to_vec())
        };
        let starter_clubs = pick(&c.starter.teams, "starter.teams")?;
        let com_clubs = pick(&c.rewards.com_teams, "rewards.com_teams")?;
        if com_clubs.is_empty() {
            return Err(format!(
                "[myclub.rewards]: no club has {SQUAD_SIZE} players to be a vs COM opponent"
            ));
        }
        if c.starter.pool.is_empty() {
            if starter_clubs.is_empty() {
                return Err(format!(
                    "[myclub.starter]: no club has {SQUAD_SIZE} players to be a starter squad"
                ));
            }
        } else {
            match pools.get(&c.starter.pool) {
                None => {
                    return Err(format!(
                        "[myclub.starter] pool {:?} is not a [[myclub.pools]] name",
                        c.starter.pool
                    ))
                }
                Some(ids) if ids.len() < SQUAD_SIZE => {
                    return Err(format!(
                        "[myclub.starter] pool {:?} holds {} players, fewer than {SQUAD_SIZE}",
                        c.starter.pool,
                        ids.len()
                    ))
                }
                Some(_) => {}
            }
        }

        // The loans are goalkeepers. READ: during the new-club tutorial the
        // squad screen (`0x140e18790`) walks the squad's cards, reads each
        // one's parameter 0 (the registered position, getter `0x1414cc040`)
        // and selects a card whose position is 0, GK, for the swap, naming
        // him in text `0x2260143` ("select %s, who plays at the same
        // position"; which list it walks, and so which of two keepers it
        // names, is not read). So the client swaps the loan with a
        // goalkeeper; a loan of any other position ends up in the goalkeeper's
        // slot (OBSERVED: a CMF loan swapped into slot 0, shown as "GK 40")..
        // That Konami's loans were goalkeepers is INFERRED from that text.
        // Default: each club's first goalkeeper past its 18, a keeper its own
        // starter squad does not hold, five clubs for five choices (CHOSEN).
        let keeper = |id: &i64| players.get(id).is_some_and(is_goalkeeper);
        let starter_rentals = if c.starter.rentals.is_empty() {
            let mut ids: Vec<i64> = Vec::new();
            for club in starter_clubs.iter().chain(&com_clubs) {
                if ids.len() == RENTAL_OFFERS {
                    break;
                }
                let members = &clubs[club].members;
                if let Some((gid, _)) = members.iter().skip(SQUAD_SIZE).find(|(gid, _)| keeper(gid))
                {
                    if !ids.contains(gid) {
                        ids.push(*gid);
                    }
                }
            }
            ids
        } else {
            for id in &c.starter.rentals {
                let Some(entry) = players.get(id) else {
                    return Err(format!("[myclub.starter] rentals: gameplayer_id {id} is not in the loaded database"));
                };
                if !is_goalkeeper(entry) {
                    return Err(format!(
                        "[myclub.starter] rentals: gameplayer_id {id} is not a goalkeeper; the new-club tutorial swaps the loan with the starting goalkeeper"
                    ));
                }
            }
            c.starter.rentals.clone()
        };
        if starter_rentals.is_empty() {
            return Err(
                "[myclub.starter]: no goalkeeper past a club's 18 to offer a new club on loan"
                    .into(),
            );
        }
        if c.starter.rental_contract < 1 {
            return Err("[myclub.starter] rental_contract: at least 1 match".into());
        }
        // The market's screen refuses an empty list (READ: the handler
        // `0x14110c8c0` answers `ERR_NOTFOUND` when it converted no offer), so
        // there is always at least one.
        let loan_offers = if c.loans.players.is_empty() {
            let mut ids: Vec<i64> = Vec::new();
            for club in starter_clubs.iter().chain(&com_clubs) {
                if ids.len() == LOAN_OFFERS {
                    break;
                }
                if let Some((gid, _)) = clubs[club].members.get(SQUAD_SIZE) {
                    if !ids.contains(gid) {
                        ids.push(*gid);
                    }
                }
            }
            if ids.is_empty() {
                starter_rentals.clone()
            } else {
                ids
            }
        } else {
            for id in &c.loans.players {
                if !players.contains_key(id) {
                    return Err(format!(
                        "[myclub.loans] players: gameplayer_id {id} is not in the loaded database"
                    ));
                }
            }
            c.loans.players.clone()
        };
        if c.loans.contract < 1
            || c.loans.gp < 0
            || c.loans.coins < 0
            || (c.loans.gp == 0 && c.loans.coins == 0)
        {
            return Err(
                "[myclub.loans]: contract at least 1 match, gp and coins 0 or more and not both 0"
                    .into(),
            );
        }

        // Managers, keyed by the `coach_id` the client files them under:
        // `Coach.bin`'s own id, and `MyclubCoach.bin`'s with bit 19 set
        // (READ, see `pesdb::MYCLUB_COACH_ID_BIT`).
        let myclub_ids: Vec<i64> = db
            .myclub_coaches
            .iter()
            .map(|k| i64::from(pesdb::myclub_coach_id(k.id)))
            .collect();
        let names: HashMap<i64, &str> = db
            .coaches
            .iter()
            .map(|k| (i64::from(k.id), k.name.as_str()))
            .chain(
                db.myclub_coaches
                    .iter()
                    .zip(&myclub_ids)
                    .map(|(k, id)| (*id, k.name.as_str())),
            )
            .collect();
        let unknown = |at: &str, id: i64| {
            let hint = match u32::try_from(id) {
                Ok(file_id) if names.contains_key(&i64::from(pesdb::myclub_coach_id(file_id))) => {
                    format!(
                        " (a MyclubCoach.bin manager is coach_id {}, its file id with bit 19 set)",
                        pesdb::myclub_coach_id(file_id)
                    )
                }
                _ => String::new(),
            };
            format!("{at} {id}: not a coach_id in the loaded database{hint}")
        };
        let mut coaches = BTreeMap::new();
        for k in &c.coaches {
            let Some(name) = names.get(&k.id) else {
                return Err(unknown("[[myclub.coaches]]", k.id));
            };
            coaches.insert(k.id, coach_entry(k, name));
        }
        let default = CoachConfig::default();
        for (id, name) in &names {
            coaches.entry(*id).or_insert_with(|| {
                coach_entry(
                    &CoachConfig {
                        id: *id,
                        ..default.clone()
                    },
                    name,
                )
            });
        }
        let starter_coaches = if c.starter.coaches.is_empty() {
            let mut ids = myclub_ids;
            ids.sort_unstable();
            ids
        } else {
            for id in &c.starter.coaches {
                if !coaches.contains_key(id) {
                    return Err(unknown("[myclub.starter] coaches:", *id));
                }
            }
            c.starter.coaches.clone()
        };
        if starter_coaches.is_empty() {
            return Err("[myclub.starter]: no manager to offer a new club".into());
        }

        let market_coaches = if c.coaches.is_empty() {
            starter_coaches.clone()
        } else {
            c.coaches.iter().map(|k| k.id).collect()
        };
        if c.coach_market_days < 1 {
            return Err("[myclub] coach_market_days: at least 1".into());
        }

        if c.agent_market_days < 1 {
            return Err("[myclub] agent_market_days: at least 1".into());
        }
        let mut agents: Vec<Agent> = Vec::new();
        for (i, a) in c.agents.iter().enumerate() {
            let at = format!("[[myclub.agents]] {i} (id {})", a.id);
            if a.id <= 0 || agents.iter().any(|b| b.id == a.id) {
                return Err(format!("{at}: id must be positive and unique"));
            }
            let Some(pool) = pools.get(&a.pool) else {
                return Err(format!(
                    "{at}: pool {:?} is not a [[myclub.pools]] name",
                    a.pool
                ));
            };
            if a.gp < 0 || a.coins < 0 || (a.gp == 0 && a.coins == 0) {
                return Err(format!("{at}: needs a gp or a coins price"));
            }
            agents.push(build_agent(&at, a, pool, &players, &c.rarity)?);
        }

        let t = &c.tutorial_agent;
        let tutorial_agent = if t.enabled {
            let at = format!("[myclub.tutorial_agent] (id {})", t.id);
            if t.id <= 0 || agents.iter().any(|b| b.id == t.id) {
                return Err(format!(
                    "{at}: id must be positive and not a [[myclub.agents]] id"
                ));
            }
            if t.gp < 1 {
                return Err(format!(
                    "{at}: gp must be positive, or the agent list draws no tile for it"
                ));
            }
            let pool: Vec<i64> = if !t.pool.is_empty() {
                pools.get(&t.pool).cloned().ok_or_else(|| {
                    format!("{at}: pool {:?} is not a [[myclub.pools]] name", t.pool)
                })?
            } else if !c.starter.pool.is_empty() {
                pools[&c.starter.pool].clone()
            } else {
                let mut ids: Vec<i64> = starter_clubs
                    .iter()
                    .flat_map(|club| clubs[club].members.iter().map(|(id, _)| *id))
                    .collect();
                ids.sort_unstable();
                ids.dedup();
                ids
            };
            let as_agent = AgentConfig {
                id: t.id,
                name: t.name.clone(),
                kind: t.kind.clone(),
                pool: t.pool.clone(),
                gp: t.gp,
                coins: 0,
                draws: t.draws,
                rates: t.rates,
                opens: None,
                closes: None,
                limit: 1,
            };
            Some(build_agent(&at, &as_agent, &pool, &players, &c.rarity)?)
        } else {
            None
        };

        // Presents.
        if c.presents_max == 0 || c.presents_max > 500 {
            return Err(format!(
                "[myclub] presents_max {}: between 1 and 500",
                c.presents_max
            ));
        }
        if c.present_days < 1 {
            return Err("[myclub] present_days: at least 1".into());
        }
        let mut grant_ids = std::collections::HashSet::new();
        for (i, g) in c.presents.iter().enumerate() {
            let at = format!("[[myclub.presents]] {i} (id {})", g.id);
            if g.id <= 0 || !grant_ids.insert(g.id) {
                return Err(format!("{at}: id must be positive and unique"));
            }
            check_present(&at, &g.present, &players, &clubs, &coaches)?;
        }
        for (i, m) in c.match_presents.iter().enumerate() {
            let at = format!("[[myclub.match_presents]] {i}");
            if m.every < 1 {
                return Err(format!("{at}: every is at least 1"));
            }
            check_present(&at, &m.present, &players, &clubs, &coaches)?;
        }
        let lb = &c.login_bonus;
        if lb.enabled {
            if !(1..=9).contains(&lb.days.len()) {
                return Err(format!(
                    "[myclub.login_bonus] days: {} days; the client's screen draws 1 to 9",
                    lb.days.len()
                ));
            }
            if !(0..24).contains(&lb.reset_hour) {
                return Err(format!(
                    "[myclub.login_bonus] reset_hour {}: between 0 and 23",
                    lb.reset_hour
                ));
            }
            for (i, d) in lb.days.iter().enumerate() {
                check_present(
                    &format!("[myclub.login_bonus] day {}", i + 1),
                    d,
                    &players,
                    &clubs,
                    &coaches,
                )?;
            }
        }
        let mut seen = std::collections::HashSet::new();
        for (i, a) in c.achievements.iter().enumerate() {
            let at = format!("[[myclub.achievements]] {i} ({:?})", a.category);
            if crate::pes2021_myclub_achievements::category_index(&a.category)
                .is_none_or(|n| n == 0)
            {
                return Err(format!(
                    "{at}: not one of {}",
                    crate::pes2021_myclub_achievements::CATEGORIES[1..].join(", ")
                ));
            }
            if !seen.insert(a.category.clone()) {
                return Err(format!("{at}: the category is listed twice"));
            }
            if !(1..=20).contains(&a.milestones.len()) {
                return Err(format!("{at}: 1 to 20 milestones"));
            }
            let mut last = 0;
            for (n, m) in a.milestones.iter().enumerate() {
                if m.target <= last {
                    return Err(format!(
                        "{at}: milestone {} target {} must be above the one before and above 0",
                        n + 1,
                        m.target
                    ));
                }
                last = m.target;
                check_present(
                    &format!("{at} milestone {}", n + 1),
                    &m.present,
                    &players,
                    &clubs,
                    &coaches,
                )?;
            }
        }
        let mut product_ids = std::collections::HashSet::new();
        for (i, p) in c.store.iter().enumerate() {
            let at = format!("[[myclub.store]] {i} (product_id {})", p.product_id);
            if !product_ids.insert(p.product_id) {
                return Err(format!("{at}: product_id must be positive and unique"));
            }
            check_product(&at, p, &players, &clubs, &coaches)?;
        }

        Ok(Self {
            players,
            clubs,
            coaches,
            pools,
            starter_clubs,
            starter_coaches,
            starter_rentals,
            loan_offers,
            com_clubs,
            market_coaches,
            agents,
            tutorial_agent,
            datapack: db.datapack,
            config,
        })
    }

    pub fn rarity(&self, overall: i64) -> Rarity {
        self_rarity(&self.config.rarity, overall)
    }

    /// A configured agent or the tutorial's.
    pub fn agent(&self, id: i64) -> Option<&Agent> {
        self.agents
            .iter()
            .chain(&self.tutorial_agent)
            .find(|a| a.id == id)
    }

    /// When an agent's listing ends, as `agent_end_time`: its `closes`, or
    /// the end of the current [`MyclubConfig::agent_market_days`] period.
    pub fn agent_end_time(&self, agent: &Agent, now: i64) -> i64 {
        let period = self.config.agent_market_days * 86_400;
        agent
            .closes
            .unwrap_or((now.div_euclid(period) + 1) * period)
    }

    pub fn cost(&self, overall: i64) -> i64 {
        self.config
            .contracts
            .cost_by_overall
            .iter()
            .find(|[lo, _]| overall >= *lo)
            .map_or(1, |[_, cost]| *cost)
    }

    /// Experience from `level` to `level + 1`.
    pub fn exp_step(&self, level: i64) -> i64 {
        let l = &self.config.levels;
        (l.exp_per_level as f64 * l.exp_growth.powi((level - 1).clamp(0, 200) as i32)).round()
            as i64
    }

    /// A card's level from its total experience, under its cap.
    pub fn level_of(&self, exp_total: i64, cap: i64) -> Level {
        let mut level = 1;
        let mut base = 0;
        while level < cap {
            let step = self.exp_step(level);
            if exp_total < base + step {
                return Level {
                    level,
                    cap,
                    exp_total,
                    into_level: exp_total - base,
                    step,
                };
            }
            base += step;
            level += 1;
        }
        Level {
            level: cap,
            cap,
            exp_total,
            into_level: exp_total - base,
            step: 0,
        }
    }

    /// The experience a card reaches its cap at; experience past it is not
    /// kept.
    pub fn exp_at_cap(&self, cap: i64) -> i64 {
        (1..cap).map(|l| self.exp_step(l)).sum()
    }

    /// The COM level after `index` moves `by` on the ladder.
    pub fn com_level(&self, current: &str, by: i64) -> String {
        let ladder = &self.config.rewards.com_ladder;
        let at = ladder.iter().position(|l| l == current).unwrap_or(0) as i64;
        let next = (at + by).clamp(0, ladder.len() as i64 - 1) as usize;
        ladder[next].clone()
    }
}

/// A card's place on the level curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub level: i64,
    pub cap: i64,
    pub exp_total: i64,
    /// Experience earned inside the current level.
    pub into_level: i64,
    /// Experience the current level takes; 0 at the cap.
    pub step: i64,
}

/// One agent's checks that do not depend on where its pool came from, and
/// its pool split by rarity.
fn build_agent(
    at: &str,
    a: &crate::pes2021_myclub_config::AgentConfig,
    pool: &[i64],
    players: &HashMap<i64, PlayerEntry>,
    bands: &crate::pes2021_myclub_config::RarityBands,
) -> Result<Agent, String> {
    if !AGENT_TYPES.contains(&a.kind.as_str()) {
        return Err(format!(
            "{at}: type {:?} is not one of {}",
            a.kind,
            AGENT_TYPES.join(", ")
        ));
    }
    if !(1..=10).contains(&a.draws) {
        return Err(format!("{at}: draws {} is not between 1 and 10", a.draws));
    }
    if let (Some(o), Some(cl)) = (a.opens, a.closes) {
        if o.0 >= cl.0 {
            return Err(format!("{at}: closes before it opens"));
        }
    }
    let by_rarity: Vec<(Rarity, i64, Vec<i64>)> = Rarity::ALL
        .into_iter()
        .filter_map(|r| {
            let weight = rate(&a.rates, r);
            let ids: Vec<i64> = pool
                .iter()
                .copied()
                .filter(|id| self_rarity(bands, players[id].overall) == r)
                .collect();
            (weight > 0 && !ids.is_empty()).then_some((r, weight, ids))
        })
        .collect();
    if by_rarity.is_empty() {
        return Err(format!(
            "{at}: no rarity with a positive rate has a player in its pool"
        ));
    }
    Ok(Agent {
        id: a.id,
        name: if a.name.is_empty() {
            format!("Agent {}", a.id)
        } else {
            a.name.clone()
        },
        kind: a.kind.clone(),
        gp: a.gp,
        coins: a.coins,
        draws: a.draws,
        limit: a.limit.max(0),
        opens: a.opens.map(|m| m.0),
        closes: a.closes.map(|m| m.0),
        by_rarity,
        pool: pool.to_vec(),
    })
}

/// The pool [`fill_default_market`] adds: every player in the database.
pub const DEFAULT_POOL: &str = "default-all";

/// With [`MyclubConfig::default_market`] on, give an empty `agents` a
/// default set drawing from every player, and an empty `store` a default set
/// of item products. Every price, weight and product is CHOSEN: no agent or
/// store of Konami's has been read. The weights only name rarities the loaded
/// database has, so the set builds on any database, including one where every
/// player has `default_overall` and so one rarity.
pub fn fill_default_market(
    config: &mut crate::pes2021_myclub_config::MyclubConfig,
    players: &HashMap<i64, PlayerEntry>,
) {
    use crate::pes2021_myclub_config::{
        AgentConfig, PoolConfig, PresentConfig, ProductConfig, Rates,
    };
    if !config.default_market {
        return;
    }
    if config.agents.is_empty() && !players.is_empty() {
        if !config.pools.iter().any(|p| p.name == DEFAULT_POOL) {
            config.pools.push(PoolConfig {
                name: DEFAULT_POOL.into(),
                ..Default::default()
            });
        }
        let present: Vec<Rarity> = Rarity::ALL
            .into_iter()
            .filter(|r| {
                players
                    .values()
                    .any(|p| self_rarity(&config.rarity, p.overall) == *r)
            })
            .collect();
        // Weights by rarity, white to black. A rarity the database lacks is
        // dropped; when that leaves nothing, every rarity it has weighs 1.
        let rates = |w: [i64; 5]| {
            let mut out = Rates::default();
            let mut any = false;
            for (r, n) in Rarity::ALL.into_iter().zip(w) {
                if n > 0 && present.contains(&r) {
                    set_rate(&mut out, r, n);
                    any = true;
                }
            }
            if !any {
                for r in &present {
                    set_rate(&mut out, *r, 1);
                }
            }
            out
        };
        let agent = |id, name: &str, gp, coins, draws, w| AgentConfig {
            id,
            name: name.into(),
            kind: "SA_SINGLE".into(),
            pool: DEFAULT_POOL.into(),
            gp,
            coins,
            draws,
            rates: rates(w),
            ..Default::default()
        };
        config.agents = vec![
            agent(1, "Standard Agent", 10_000, 0, 1, [50, 30, 15, 4, 1]),
            agent(2, "Premium Agent", 0, 100, 1, [0, 0, 60, 30, 10]),
            agent(3, "Premium Agent x10", 0, 1_000, 10, [0, 0, 60, 30, 10]),
            agent(4, "Top Player Agent", 0, 300, 1, [0, 0, 0, 80, 20]),
        ];
    }
    if config.store.is_empty() {
        let product = |product_id, name: &str, price, item: &str, variation: &str| {
            let mut present = PresentConfig::item(item, 1);
            present.item_variation = variation.into();
            ProductConfig {
                product_id,
                name: name.into(),
                title: name.into(),
                price,
                present,
                ..Default::default()
            }
        };
        config.store = vec![
            product(1, "Contract Renewal", 100, "EXTEND_PLAYER", "NONE"),
            product(2, "Manager Contract Renewal", 100, "EXTEND_COACH", "NONE"),
            product(3, "Fitness Recovery (All)", 50, "RECOVERY_ALL", "NONE"),
            product(4, "Tactical Training", 150, "TACTICS_TRAINING", "NONE"),
            product(
                5,
                "Special Trainer (L)",
                300,
                "SPECIAL_TRAINING_COACH",
                "LARGE",
            ),
        ];
    }
}

fn set_rate(r: &mut crate::pes2021_myclub_config::Rates, rarity: Rarity, n: i64) {
    match rarity {
        Rarity::White => r.white = n,
        Rarity::Bronze => r.bronze = n,
        Rarity::Silver => r.silver = n,
        Rarity::Gold => r.gold = n,
        Rarity::Black => r.black = n,
    }
}

fn self_rarity(r: &crate::pes2021_myclub_config::RarityBands, overall: i64) -> Rarity {
    if overall >= r.black {
        Rarity::Black
    } else if overall >= r.gold {
        Rarity::Gold
    } else if overall >= r.silver {
        Rarity::Silver
    } else if overall >= r.bronze {
        Rarity::Bronze
    } else {
        Rarity::White
    }
}

fn rate(r: &crate::pes2021_myclub_config::Rates, rarity: Rarity) -> i64 {
    match rarity {
        Rarity::White => r.white,
        Rarity::Bronze => r.bronze,
        Rarity::Silver => r.silver,
        Rarity::Gold => r.gold,
        Rarity::Black => r.black,
    }
    .max(0)
}

fn coach_entry(k: &CoachConfig, name: &str) -> CoachEntry {
    CoachEntry {
        id: k.id,
        name: name.to_string(),
        gp: k.gp,
        coins: k.coins,
        contract: k.contract,
        overall: k.overall,
        management: k.management,
        adaptability_rate: k.adaptability_rate,
    }
}

/// `present_type`, table `0x143801010`, in index order (READ; the present
/// converter `0x141014cd0` looks a present's spelling up in it).
pub const PRESENT_TYPES: [&str; 10] = [
    "PES_POINT",
    "GP",
    "COACH",
    "AGENT",
    "SCOUT",
    "RENTAL_PLAYER",
    "ITEM",
    "UNIFORM",
    "PLAYER",
    "E_FOOTBALL_POINT",
];
/// The present types this server grants. `AGENT` (an agent's free use) and
/// `UNIFORM` need content this server does not hold.
pub const HOSTED_PRESENT_TYPES: [&str; 8] = [
    "PES_POINT",
    "GP",
    "COACH",
    "SCOUT",
    "RENTAL_PLAYER",
    "ITEM",
    "PLAYER",
    "E_FOOTBALL_POINT",
];
/// `item_type`, table `0x1438017f0`, in index order (READ; converter
/// `0x141014cd0` through getter `0x141b9f910`).
pub const ITEM_TYPES: [&str; 10] = [
    "RECOVERY_ONE",
    "RECOVERY_ALL",
    "EXTEND_PLAYER",
    "EXTEND_COACH",
    "TACTICS_TRAINING",
    "IMPROVE_TEAM_ADAPTABILITY_RATE",
    "IMPROVE_MANAGEMENT",
    "SPECIAL_TRAINING_COACH",
    "ADD_SKILL",
    "ADD_POSITION_APTITUDE",
];
/// `item_variation`, table `0x143801cc8` (READ, getter `0x141b9f920`).
pub const ITEM_VARIATIONS: [&str; 4] = ["NONE", "SMALL", "MEDIUM", "LARGE"];

pub fn index_of(table: &[&str], text: &str) -> Option<i64> {
    table.iter().position(|t| *t == text).map(|i| i as i64)
}

/// One eFootball point store product's checks: what start-up applies to each
/// `[[myclub.store]]` entry and the admin page applies to a product an
/// operator defines.
pub fn check_product(
    at: &str,
    p: &crate::pes2021_myclub_config::ProductConfig,
    players: &HashMap<i64, PlayerEntry>,
    clubs: &BTreeMap<i64, Club>,
    coaches: &BTreeMap<i64, CoachEntry>,
) -> Result<(), String> {
    if p.product_id <= 0 {
        return Err(format!("{at}: product_id must be positive and unique"));
    }
    if p.price < 1 {
        return Err(format!("{at}: price is at least 1 eFootball point"));
    }
    if !["PLAYER", "RENTAL_PLAYER", "ITEM"].contains(&p.present.present_type.as_str()) {
        return Err(format!(
            "{at}: present_type {:?} is not PLAYER, RENTAL_PLAYER or ITEM",
            p.present.present_type
        ));
    }
    if let (Some(o), Some(cl)) = (p.opens, p.closes) {
        if o.0 >= cl.0 {
            return Err(format!("{at}: closes before it opens"));
        }
    }
    check_present(at, &p.present, players, clubs, coaches)
}

/// One present's checks against the client's tables and the database.
pub fn check_present(
    at: &str,
    p: &crate::pes2021_myclub_config::PresentConfig,
    players: &HashMap<i64, PlayerEntry>,
    clubs: &BTreeMap<i64, Club>,
    coaches: &BTreeMap<i64, CoachEntry>,
) -> Result<(), String> {
    let kind = p.present_type.as_str();
    if !HOSTED_PRESENT_TYPES.contains(&kind) {
        return Err(format!(
            "{at}: present_type {kind:?} is not one of {}",
            HOSTED_PRESENT_TYPES.join(", ")
        ));
    }
    if p.count < 1 {
        return Err(format!("{at}: count is at least 1"));
    }
    match kind {
        "PLAYER" | "RENTAL_PLAYER" => {
            if !players.contains_key(&p.entity_id) {
                return Err(format!(
                    "{at}: entity_id {} is not a gameplayer_id in the loaded database",
                    p.entity_id
                ));
            }
            if p.level < 1 {
                return Err(format!("{at}: level is at least 1"));
            }
        }
        "COACH" => {
            if !coaches.contains_key(&p.entity_id) {
                return Err(format!(
                    "{at}: entity_id {} is not a coach_id in the loaded database",
                    p.entity_id
                ));
            }
        }
        "SCOUT" => {
            if !(1..=5).contains(&p.grade) {
                return Err(format!("{at}: grade {} is not between 1 and 5", p.grade));
            }
            match p.skill_category.as_str() {
                "TEAM" if clubs.contains_key(&p.skill_id) => {}
                "TEAM" => {
                    return Err(format!(
                        "{at}: skill_id {} is not a club in the loaded database",
                        p.skill_id
                    ))
                }
                "SPECIAL" | "SPECIAL_AGENT" if players.contains_key(&p.entity_id) => {}
                "SPECIAL" | "SPECIAL_AGENT" => {
                    return Err(format!(
                        "{at}: a {} scout's entity_id {} is not a gameplayer_id",
                        p.skill_category, p.entity_id
                    ))
                }
                other => {
                    return Err(format!(
                        "{at}: skill_category {other:?} is not TEAM, SPECIAL or SPECIAL_AGENT"
                    ))
                }
            }
        }
        "ITEM" => {
            if index_of(&ITEM_TYPES, &p.item_type).is_none() {
                return Err(format!(
                    "{at}: item_type {:?} is not one of {}",
                    p.item_type,
                    ITEM_TYPES.join(", ")
                ));
            }
            if index_of(&ITEM_VARIATIONS, &p.item_variation).is_none() {
                return Err(format!(
                    "{at}: item_variation {:?} is not one of {}",
                    p.item_variation,
                    ITEM_VARIATIONS.join(", ")
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// The `coach_id` of [`test_database`]'s first myClub manager.
pub const MYCLUB_COACH_6: i64 = 0x8_0006;

/// A synthetic database for tests: `clubs` clubs of `per_club` players each,
/// ids `club * 1000 + n`, three myClub managers (file ids 6, 7 and 8, so
/// `coach_id`s [`MYCLUB_COACH_6`], 524295 and 524296), and one licensed
/// manager, `Coach.bin` id 2.
pub fn test_database(clubs: u32, per_club: u32) -> pes_gamedata::Database {
    use pes_gamedata::pesdb::{Assignment, Coach, Player, Team};
    let mut db = pes_gamedata::Database::default();
    for c in 1..=clubs {
        let team = 100 + c;
        db.teams.push(Team {
            id: team,
            name: format!("CLUB {c}"),
            short_name: format!("C{c:02}"),
        });
        for n in 0..per_club {
            let id = team * 1000 + n;
            // The conversion of an empty record, with the registered position
            // and its rating set from the squad order, as a club's squad runs:
            // a goalkeeper first, a second on the bench (11) and a third past
            // the 18 (18), a CB second, CF for the rest.
            let mut parameters = pesdb::parameters(&[0u8; pesdb::PLAYER_RECORD]);
            let position = match n {
                0 | 11 | 18 => 0,
                1 => 1,
                _ => 12,
            };
            parameters[pesdb::REGISTERED_POSITION] = position;
            parameters[pesdb::POSITION_RATING[usize::from(position)]] = pesdb::POSITION_RATING_MAX;
            db.players.push(Player {
                id,
                name: format!("PLAYER {id}"),
                short_name: format!("P{id}"),
                parameters,
            });
            db.assignments.push(Assignment {
                player_id: id,
                team_id: team,
                number: (n + 1) as u8,
                order: n as u8,
            });
        }
    }
    for (id, name) in [(6, "ESPIMAS"), (7, "VALENY"), (8, "KELSEN")] {
        db.myclub_coaches.push(Coach {
            id,
            name: name.into(),
        });
    }
    db.coaches.push(Coach {
        id: 2,
        name: "A COACH".into(),
    });
    db
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes2021_myclub_config::PoolConfig;

    fn enabled() -> MyclubConfig {
        MyclubConfig {
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn the_defaults_build_from_a_small_database() {
        let cat = Catalogue::build(enabled(), &test_database(3, 20), None).expect("builds");
        assert_eq!(cat.players.len(), 60);
        assert_eq!(cat.starter_clubs, [101, 102, 103]);
        assert_eq!(
            cat.starter_coaches,
            [MYCLUB_COACH_6, MYCLUB_COACH_6 + 1, MYCLUB_COACH_6 + 2]
        );
        assert_eq!(cat.coaches[&MYCLUB_COACH_6].name, "ESPIMAS");
        assert_eq!(
            cat.coaches[&2].name, "A COACH",
            "a licensed manager keeps its own id"
        );
        assert_eq!(
            cat.starter_rentals,
            [101_018, 102_018, 103_018],
            "each club's first goalkeeper past its 18"
        );
        assert!(cat
            .starter_rentals
            .iter()
            .all(|id| is_goalkeeper(&cat.players[id])));
        assert_eq!(cat.players[&101_000].team_id, Some(101));
        assert_eq!(cat.players[&101_000].overall, 70);
        assert_eq!(cat.rarity(70), Rarity::Bronze);
        assert_eq!(cat.clubs[&102].members[0], (102_000, 1));
    }

    #[test]
    fn an_empty_market_takes_the_default_set() {
        let db = test_database(2, 20);
        let cat = Catalogue::build(enabled(), &db, None).expect("builds");
        let names: Vec<&str> = cat.agents.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Standard Agent",
                "Premium Agent",
                "Premium Agent x10",
                "Top Player Agent"
            ]
        );
        // Every test player is bronze, so each agent draws bronze alone.
        assert!(cat
            .agents
            .iter()
            .all(|a| a.by_rarity.len() == 1 && a.by_rarity[0].0 == Rarity::Bronze));
        assert_eq!(cat.agents[0].gp, 10_000);
        assert_eq!(cat.agents[2].draws, 10);
        assert_eq!(cat.config.store.len(), 5);
        assert!(cat.pools.contains_key(DEFAULT_POOL));

        let c = enabled();
        let overrides = "101000 90\n101001 82\n101002 77\n";
        let cat = Catalogue::build(c, &db, Some(overrides)).expect("builds");
        let rarities: Vec<Rarity> = cat.agents[1].by_rarity.iter().map(|r| r.0).collect();
        assert_eq!(rarities, [Rarity::Silver, Rarity::Gold, Rarity::Black]);
        let rarities: Vec<Rarity> = cat.agents[3].by_rarity.iter().map(|r| r.0).collect();
        assert_eq!(rarities, [Rarity::Gold, Rarity::Black]);
    }

    #[test]
    fn a_configured_market_or_the_switch_off_keeps_the_default_set_out() {
        let db = test_database(2, 20);
        let mut c = enabled();
        c.default_market = false;
        let cat = Catalogue::build(c, &db, None).expect("builds");
        assert!(cat.agents.is_empty() && cat.config.store.is_empty());

        let mut c = enabled();
        c.pools.push(PoolConfig {
            name: "all".into(),
            ..Default::default()
        });
        c.agents.push(AgentConfig {
            id: 7,
            kind: "SA_SINGLE".into(),
            pool: "all".into(),
            gp: 1,
            rates: crate::pes2021_myclub_config::Rates {
                bronze: 1,
                ..Default::default()
            },
            ..Default::default()
        });
        let cat = Catalogue::build(c, &db, None).expect("builds");
        assert_eq!(cat.agents.len(), 1);
        assert!(!cat.pools.contains_key(DEFAULT_POOL));
    }

    #[test]
    fn every_validation_error_names_its_entry() {
        let db = test_database(2, 20);
        let fails = |c: MyclubConfig, needle: &str| {
            let err = Catalogue::build(c, &db, None).unwrap_err();
            assert!(err.contains(needle), "{err:?} does not name {needle:?}");
        };
        let mut c = enabled();
        c.pools.push(PoolConfig {
            name: "top".into(),
            overall: Some([90, 99]),
            ..Default::default()
        });
        fails(c, "\"top\"");
        let mut c = enabled();
        c.pools.push(PoolConfig {
            name: "x".into(),
            ids: vec![5],
            ..Default::default()
        });
        fails(c, "gameplayer_id 5");
        let mut c = enabled();
        c.rewards.com_ladder.push("IMPOSSIBLE".into());
        fails(c, "IMPOSSIBLE");
        let mut c = enabled();
        c.rewards.com_start = "LEGEND2".into();
        fails(c, "LEGEND2");
        let mut c = enabled();
        c.starter.pool = "missing".into();
        fails(c, "\"missing\"");
        let mut c = enabled();
        c.starter.teams = vec![999];
        fails(c, "team 999");
        let mut c = enabled();
        c.coaches.push(CoachConfig {
            id: 77,
            ..Default::default()
        });
        fails(c, "77");
        let mut c = enabled();
        c.starter.coaches = vec![6];
        fails(c, "coach_id 524294");
        let mut c = enabled();
        c.starter.rentals = vec![5];
        fails(c, "rentals: gameplayer_id 5");
        let mut c = enabled();
        c.starter.rentals = vec![101_019];
        fails(c, "gameplayer_id 101019 is not a goalkeeper");
        let mut c = enabled();
        c.rarity.gold = 90;
        fails(c, "[myclub.rarity]");
        let small = test_database(1, 10);
        let err = Catalogue::build(enabled(), &small, None).unwrap_err();
        assert!(err.contains("18 players"), "{err}");
        let err = Catalogue::build(enabled(), &db, Some("101000\t88\n5\t70\n")).unwrap_err();
        assert!(err.contains("gameplayer_id 5"), "{err}");
    }

    #[test]
    fn an_agent_is_checked_against_the_clients_types_and_its_pool() {
        use crate::pes2021_myclub_config::{AgentConfig, Rates};
        let db = test_database(2, 20);
        let with = |a: AgentConfig| {
            let mut c = enabled();
            c.pools.push(PoolConfig {
                name: "all".into(),
                ..Default::default()
            });
            c.agents.push(a);
            Catalogue::build(c, &db, None)
        };
        let good = AgentConfig {
            id: 1,
            kind: "SA_SINGLE".into(),
            pool: "all".into(),
            gp: 100,
            draws: 1,
            rates: Rates {
                bronze: 3,
                gold: 1,
                ..Default::default()
            },
            ..Default::default()
        };
        let cat = with(good.clone()).expect("builds");
        let agent = cat.agent(1).unwrap();
        assert_eq!(
            agent.by_rarity.len(),
            1,
            "no gold player in a pool of 70s, so gold is never drawn"
        );
        assert_eq!(agent.by_rarity[0].2.len(), 40);
        for (bad, needle) in [
            (
                AgentConfig {
                    kind: "SA_BOX".into(),
                    ..good.clone()
                },
                "SA_BOX",
            ),
            (
                AgentConfig {
                    pool: "none".into(),
                    ..good.clone()
                },
                "\"none\"",
            ),
            (
                AgentConfig {
                    gp: 0,
                    ..good.clone()
                },
                "price",
            ),
            (
                AgentConfig {
                    draws: 0,
                    ..good.clone()
                },
                "draws",
            ),
            (
                AgentConfig {
                    rates: Rates {
                        gold: 1,
                        ..Default::default()
                    },
                    ..good.clone()
                },
                "no rarity",
            ),
        ] {
            let err = with(bad).unwrap_err();
            assert!(
                err.contains(needle) && err.contains("[[myclub.agents]]"),
                "{err}"
            );
        }
    }

    #[test]
    fn the_tutorial_agent_is_free_in_coins_and_ends_with_the_rotation() {
        let db = test_database(2, 20);
        let cat = Catalogue::build(enabled(), &db, None).expect("builds");
        let t = cat.tutorial_agent.as_ref().expect("on by default");
        assert_eq!(
            (t.coins, t.limit, t.pool.len()),
            (0, 1, 40),
            "the starter clubs' players"
        );
        assert_eq!(cat.agent(t.id), Some(t));
        let week = 7 * 86_400;
        assert_eq!(cat.agent_end_time(t, 3 * week + 5), 4 * week);
        assert_eq!(
            cat.agent_end_time(
                &Agent {
                    closes: Some(99),
                    ..t.clone()
                },
                3 * week
            ),
            99
        );

        let mut c = enabled();
        c.pools.push(PoolConfig {
            name: "all".into(),
            ..Default::default()
        });
        c.agents.push(AgentConfig {
            id: 900_001,
            kind: "SA_SINGLE".into(),
            pool: "all".into(),
            gp: 1,
            rates: crate::pes2021_myclub_config::Rates {
                bronze: 1,
                ..Default::default()
            },
            ..Default::default()
        });
        let err = Catalogue::build(c, &db, None).unwrap_err();
        assert!(err.contains("[myclub.tutorial_agent]"), "{err}");
        let mut c = enabled();
        c.tutorial_agent.gp = 0;
        assert!(Catalogue::build(c, &db, None).unwrap_err().contains("tile"));
        let mut c = enabled();
        c.tutorial_agent.enabled = false;
        assert!(Catalogue::build(c, &db, None)
            .unwrap()
            .tutorial_agent
            .is_none());
    }

    #[test]
    fn overrides_set_overall_and_pools_filter_on_it() {
        let mut c = enabled();
        c.pools.push(PoolConfig {
            name: "stars".into(),
            overall: Some([85, 99]),
            ..Default::default()
        });
        let cat = Catalogue::build(
            c,
            &test_database(2, 20),
            Some("gameplayer_id\toverall\n101000\t88\n102003,91\n"),
        )
        .unwrap();
        assert_eq!(cat.pools["stars"], [101_000, 102_003]);
        assert_eq!(cat.rarity(cat.players[&102_003].overall), Rarity::Black);
    }

    #[test]
    fn the_level_curve_steps_and_caps() {
        let cat = Catalogue::build(enabled(), &test_database(1, 19), None).unwrap();
        assert_eq!(cat.exp_step(1), 100);
        assert_eq!(cat.exp_step(2), 108);
        let l = cat.level_of(150, 30);
        assert_eq!((l.level, l.into_level, l.step), (2, 50, 108));
        let at_cap = cat.exp_at_cap(3);
        assert_eq!(at_cap, 208);
        let l = cat.level_of(at_cap + 500, 3);
        assert_eq!((l.level, l.step), (3, 0));
        assert_eq!(cat.com_level("NORMAL", 1), "HARD");
        assert_eq!(cat.com_level("LEGEND", 1), "LEGEND");
        assert_eq!(cat.com_level("VERYEASY", -1), "VERYEASY");
    }
}
