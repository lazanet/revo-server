//! PES 2021's myClub auction house: scouts the server puts up for auction,
//! a 1st Round of open bids, a sealed Final Round, Auto Bids, refunds, the
//! Watch List, the Wish List, the report list and the price ranking.
//! `docs/pes2021-community-myclub.md`, "Auctions, read from the client" and
//! "Running auctions server-side", is the design and lists every address
//! cited here. Off unless `[myclub.auctions] enabled`.
//!
//! # What was read
//!
//! - Every command's request and reply fields, from the client's own
//!   serializers and decoders. `ranking_kind` is text, one of `WEEKLY` and
//!   `ALL` (READ: serializer `0x141c939b0` writes it from a string at
//!   `+0xd8`; the request's prepare step `0x1410cb060` fills it from table
//!   `0x143802b10`, index 0 `WEEKLY` and 1 `ALL`, initializer `0x140221d10`,
//!   by the screen parameter's `+0x1d8`). That index 0 is the "This Week's
//!   Auctions" tab and 1 "All Auctions" is INFERRED from the order of the two
//!   texts (`0x23002ed`, `0x23002ee`).
//! - `auction_state` is the asking player's state in that auction, table
//!   `0x143801320`: `NONE`, `FINAL_ROUND`, `BID_PARTICIPATION`,
//!   `HIGHEST_BIDER`, `NOT_BE_FINAL_ROUND_BID`, `REJECTED` (READ, converter
//!   `0x141014170`). What each means is INFERRED from the texts the detail
//!   screen raises for it (`0x140d3d6f0`).
//! - The client's own rules (READ, text pack): open 1st Round bids above the
//!   current price, an outbid player gets his GP back, several bidders go to
//!   a Final Round and one bidder wins at once (paying his Auto Bid if he set
//!   one), one sealed Final Round bid each with ties to the earlier bid, the
//!   Final Round ends at its deadline or when everyone has bid, a losing
//!   Final Round bid is returned, an Auto Bid is a Final Round bid made in
//!   advance, coins cannot be used, a won scout arrives in the Inbox, and the
//!   Wish List holds 50 scout types.
//! - The client checks a 1st Round bid against `price_now` itself, and in the
//!   Final Round a 1st Round leader's entry is added to his standing bid
//!   (READ, `0x1413ca540`, dialog `0x22601b4`); that `tender_gp` from him is
//!   that increment and from anyone else the whole bid is INFERRED from the
//!   dialogs.
//! - `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP`: a reply with `total_gp` not 0 shows one toast per
//!   `refunded_gp_list` element and sets the GP header to `total_gp` (READ,
//!   `GPRefundedManager` `0x140ff93e0`). Its decoder reads `total_gp` inside
//!   the element loop (READ, `0x141bba4d8` within `[0x141bba070,
//!   0x141bba54f]`), so it is sent in every element and beside the list.
//! - `CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL` carries no field but its
//!   envelope (READ, schema); `auction_agent_id` is the lot the detail screen
//!   shows (READ, `0x140d3d6f0`). The client never sends it as a request, and
//!   sends `CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP` only on entering myClub
//!   (OBSERVED 2026-10-07), so both are pushed behind the heartbeat
//!   (`crate::pes2021_myclub`, `follow_up`).
//!
//! # What is CHOSEN
//!
//! The lots: every `interval_minutes` a round of `lots_per_round` scouts, a
//! club scout of a random club or, `special_percent` of the time, a Special
//! Scout for one player, graded by `grades`, starting at `start_price` by
//! grade. A lot's `scout_id` is the scout's `agent_id`
//! (`crate::pes2021_myclub_scouts`). Rounds are closed when anyone next
//! touches the house, from the deadlines, so a restart closes overdue rounds
//! on the first request.
//!
//! The money. Each bidder holds GP for a lot: his 1st Round bid while he
//! leads, his Auto Bid's total, or his Final Round bid, whichever is
//! largest. Every action recomputes that and takes or returns the
//! difference; GP returned to someone other than the player acting waits in
//! the house until that player next talks to the economy, and is then
//! credited and shown by the next refund poll. The winner pays what he
//! holds; everyone else gets it back. A Final Round with no bid and no Auto
//! Bid goes to the 1st Round leader at his 1st Round price. An Auto Bid is
//! set in the 1st Round only, by a bidder, as an amount over his own 1st
//! Round bid (`reservation_price`). `price_now` is the leading 1st Round bid,
//! or `price_start` before any; the first bid may equal it. `bid_num` counts
//! 1st Round bids. `is_bid` is "took part". The report list holds the
//! auctions whose state changed for the player since he last read it, and
//! reading it clears it. Pages are 50 rows. Every refusal the client has no
//! named error for is `ERR_REFUSED`; an unknown lot is `ERR_NOTFOUND`.
//!
//! The house is kept as one server setting ([`SETTING_KEY`]); the Watch and
//! Wish Lists are the player's own records.

use std::collections::{BTreeSet, HashMap};

use pes_proto::{KvMessage, KvValue};

use crate::pes2021_myclub_book::{Book, Economy, Origin, Present};
use crate::pes2021_myclub_config::Auctions;
use crate::pes2021_myclub_economy::{NO, YES};
use crate::pes2021_myclub_scouts::{self as scouts, SKILL_CATEGORIES};
use crate::player_settings::{self, Fields, PlayerSettings};

/// The commands the house answers.
pub const COMMANDS: &[&str] = &[
    "CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST",
    "CMD_GET_MYCLUB_AUCTION_WATCH_LIST",
    "CMD_GET_MYCLUB_AUCTION_REPORT_LIST",
    "CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL",
    "CMD_TENDER_MYCLUB_AUCTION_SCOUT",
    "CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION",
    "CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION_CANCEL",
    "CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL",
    "CMD_LEAVE_MYCLUB_AUCTION_SCOUT_DETAIL",
    "CMD_GET_MYCLUB_AUCTION_SCOUT_TENDER_USERINFOLIST",
    "CMD_GET_MYCLUB_AUCTION_PRICE_RANKING",
    "CMD_GET_MYCLUB_AUCTION_SUCCESSFUL_BID_INFO",
    "CMD_ADD_MYCLUB_AUCTION_WATCH_LIST",
    "CMD_DELETE_MYCLUB_AUCTION_WATCH_LIST",
    "CMD_GET_MYCLUB_AUCTION_WISH_LIST",
    "CMD_ADD_MYCLUB_AUCTION_WISH_LIST",
    "CMD_DELETE_MYCLUB_AUCTION_WISH_LIST",
    "CMD_SET_MYCLUB_WISHLIST_AT_TOP",
    "CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP",
];

/// The server setting the house is kept under. CHOSEN.
pub const SETTING_KEY: &str = "pes2021.myclub.auctions";
/// The player records. CHOSEN.
pub const WATCH_KEY: &str = "pes2021.myclub.auction_watch";
pub const WISH_KEY: &str = "pes2021.myclub.auction_wishes";

/// Scout types a Wish List holds (READ, text `0x7a00be`).
pub const WISH_MAX: usize = 50;
/// Rows a list page holds. CHOSEN.
pub const PAGE: usize = 50;
/// Rows the price ranking holds. CHOSEN.
pub const RANKING_MAX: usize = 50;
/// Latest prices the successful-bid screen lists ("Latest 5 Auctions", READ
/// text `0x2320049`).
pub const LATEST: usize = 5;

/// `auction_state`, table `0x143801320` (READ).
pub const STATES: [&str; 6] = [
    "AUCTION_USER_STATE_NONE",
    "AUCTION_USER_STATE_FINAL_ROUND",
    "AUCTION_USER_STATE_BID_PARTICIPATION",
    "AUCTION_USER_STATE_HIGHEST_BIDER",
    "AUCTION_USER_STATE_NOT_BE_FINAL_ROUND_BID",
    "AUCTION_USER_STATE_REJECTED",
];
const NONE: usize = 0;
const FINAL_ROUND: usize = 1;
const BID_PARTICIPATION: usize = 2;
const HIGHEST_BIDER: usize = 3;
const NOT_BE_FINAL_ROUND_BID: usize = 4;

/// `ranking_kind` (READ, table `0x143802b10`).
pub const WEEKLY: &str = "WEEKLY";
pub const ALL: &str = "ALL";

pub const ERR_INSUFFICIENT_TENDER_GP: &str = "ERR_INSUFFICIENT_TENDER_GP";
pub const ERR_TENDER_TIMEOUT: &str = "ERR_TENDER_TIMEOUT";
pub const ERR_BID_USER_MAX: &str = "ERR_BID_USER_MAX";
const ERR_REFUSED: &str = "ERR_REFUSED";
const ERR_NOTFOUND: &str = "ERR_NOTFOUND";

pub fn validate(c: &Auctions) -> Result<(), String> {
    if c.interval_minutes < 1 || c.first_round_minutes < 1 || c.final_round_minutes < 1 {
        return Err("[myclub.auctions] interval_minutes, first_round_minutes and final_round_minutes: at least 1".into());
    }
    if c.grades.iter().any(|w| *w < 0) || c.grades.iter().sum::<i64>() < 1 {
        return Err("[myclub.auctions] grades: weights of 0 or more, at least one above 0".into());
    }
    if c.start_price.iter().any(|p| *p < 1) {
        return Err("[myclub.auctions] start_price: at least 1 GP".into());
    }
    if !(0..=100).contains(&c.special_percent) {
        return Err("[myclub.auctions] special_percent: between 0 and 100".into());
    }
    if c.lots_per_round > 50 || c.max_bidders < 1 || c.keep_closed > 1000 {
        return Err("[myclub.auctions] lots_per_round at most 50, max_bidders at least 1, keep_closed at most 1000".into());
    }
    Ok(())
}

/// Where a lot stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    FirstRound = 0,
    FinalRound = 1,
    Sold = 2,
    Unsold = 3,
}

impl Phase {
    fn from(n: i64) -> Self {
        match n {
            1 => Self::FinalRound,
            2 => Self::Sold,
            3 => Self::Unsold,
            _ => Self::FirstRound,
        }
    }

    pub fn is_open(self) -> bool {
        matches!(self, Self::FirstRound | Self::FinalRound)
    }
}

/// One bidder in one auction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bid {
    pub pid: i64,
    /// His highest 1st Round bid.
    pub first: i64,
    pub first_at: i64,
    /// GP he holds for this lot.
    pub held: i64,
    /// His Auto Bid's total, 0 for none.
    pub auto_total: i64,
    pub auto_at: i64,
    /// His Final Round bid's total, 0 for none.
    pub final_total: i64,
    pub final_at: i64,
}

/// One auction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lot {
    pub id: i64,
    pub agent_id: i64,
    /// An index into [`SKILL_CATEGORIES`].
    pub category: i64,
    pub skill_id: i64,
    pub grade: i64,
    pub price_start: i64,
    pub start: i64,
    pub first_end: i64,
    pub final_end: i64,
    pub phase: Phase,
    /// The 1st Round's leader, 0 for none.
    pub leader: i64,
    pub bid_count: i64,
    pub winner: i64,
    pub price: i64,
    pub closed_at: i64,
    pub updated: i64,
    /// Bumped on every change, for the detail screen's watch.
    pub version: i64,
    pub bids: Vec<Bid>,
}

impl Lot {
    fn bid(&self, pid: i64) -> Option<&Bid> {
        self.bids.iter().find(|b| b.pid == pid)
    }

    fn bid_mut(&mut self, pid: i64) -> Option<&mut Bid> {
        self.bids.iter_mut().find(|b| b.pid == pid)
    }

    pub fn price_now(&self) -> i64 {
        self.bid(self.leader).map_or(self.price_start, |b| b.first)
    }

    /// The price the screens show: the 1st Round's while the lot is open,
    /// what the winner paid once it is sold. OBSERVED 2026-10-07: a lot won
    /// with a 9,000 Final Round bid over a 7,000 1st Round lead was shown
    /// "Successful Bid (GP) 7,000" when this sent the 1st Round price.
    fn price_shown(&self) -> i64 {
        if self.phase == Phase::Sold {
            self.price
        } else {
            self.price_now()
        }
    }

    /// `my_price`: the player's own bid in the round that decided it, his
    /// Final Round bid once he made one, else his 1st Round bid. OBSERVED
    /// 2026-10-07: the winner's "Your Final Bid (GP)" read 6,000, his 1st
    /// Round bid, after a 9,000 Final Round bid (the label is the client's;
    /// that it reads `my_price` is INFERRED from the value shown).
    fn my_price(&self, pid: i64) -> i64 {
        self.bid(pid).map_or(0, |b| {
            if b.final_total > 0 {
                b.final_total
            } else {
                b.first
            }
        })
    }

    /// The `n`th highest 1st Round bid, from 0.
    fn nth_price(&self, n: usize) -> i64 {
        let mut firsts: Vec<i64> = self.bids.iter().map(|b| b.first).collect();
        firsts.sort_unstable_by(|a, b| b.cmp(a));
        firsts.get(n).copied().unwrap_or(0)
    }

    /// What `pid` must hold for this lot (module note).
    fn required(&self, pid: i64) -> i64 {
        let Some(b) = self.bid(pid) else { return 0 };
        let lead = if self.leader == pid && self.phase.is_open() {
            b.first
        } else {
            0
        };
        lead.max(b.auto_total).max(b.final_total)
    }

    fn state_for(&self, pid: i64) -> usize {
        let Some(b) = self.bid(pid) else { return NONE };
        match self.phase {
            Phase::FirstRound if self.leader == pid => HIGHEST_BIDER,
            Phase::FirstRound => BID_PARTICIPATION,
            Phase::FinalRound if b.final_total > 0 => NOT_BE_FINAL_ROUND_BID,
            Phase::FinalRound => FINAL_ROUND,
            Phase::Sold if self.winner == pid => HIGHEST_BIDER,
            Phase::Sold | Phase::Unsold => BID_PARTICIPATION,
        }
    }

    fn is_full(&self, max: usize) -> bool {
        self.bids.len() >= max
    }

    fn touch(&mut self, now: i64) {
        self.version += 1;
        self.updated = now;
    }

    fn skill_record(&self) -> KvMessage {
        skill_record(self.category, self.skill_id)
    }
}

fn skill_record(category: i64, skill_id: i64) -> KvMessage {
    let mut skill = KvMessage::new();
    skill
        .set_text(
            "skill_category",
            SKILL_CATEGORIES
                .get(category as usize)
                .copied()
                .unwrap_or("TEAM"),
        )
        .set_num("skill_id", skill_id);
    skill
}

fn yes(b: bool) -> &'static str {
    if b {
        YES
    } else {
        NO
    }
}

/// A scout won and not yet in the winner's Inbox. It carries the scout, so
/// pruning the lot does not lose it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Won {
    pub pid: i64,
    pub product: i64,
    pub agent_id: i64,
    pub category: i64,
    pub skill_id: i64,
    pub grade: i64,
    pub price: i64,
}

/// GP owed to a player by someone else's action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refund {
    pub pid: i64,
    pub product: i64,
    pub category: i64,
    pub skill_id: i64,
    pub gp: i64,
}

/// The house: every lot kept, and what it owes each player.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuctionHouse {
    /// The last round opened (its start, Unix seconds).
    pub round: i64,
    pub next_id: i64,
    pub lots: Vec<Lot>,
    /// GP returned and not yet credited.
    pub owed: Vec<Refund>,
    /// GP credited and not yet shown by a refund poll.
    pub untold: Vec<Refund>,
    /// Scouts won and not yet delivered.
    pub won: Vec<Won>,
    /// Lots whose state changed for a player since he read the report list.
    pub reports: BTreeSet<(i64, i64)>,
    /// Not kept: the lot each player's detail screen shows and the version
    /// it last saw.
    pub viewing: HashMap<i64, (i64, i64)>,
    dirty: bool,
}

impl AuctionHouse {
    /// Whether anything kept changed since the last call.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn lot(&self, id: i64) -> Option<&Lot> {
        self.lots.iter().find(|l| l.id == id)
    }

    fn lot_mut(&mut self, id: i64) -> Option<&mut Lot> {
        self.lots.iter_mut().find(|l| l.id == id)
    }

    /// The stored form. Not a wire format; one record per line, numbers only.
    pub fn render(&self) -> String {
        let j = player_settings::join_numbers;
        let mut out = vec![j(&[0, self.round, self.next_id])];
        for l in &self.lots {
            out.push(j(&[
                1,
                l.id,
                l.agent_id,
                l.category,
                l.skill_id,
                l.grade,
                l.price_start,
                l.start,
                l.first_end,
                l.final_end,
                l.phase as i64,
                l.leader,
                l.bid_count,
                l.winner,
                l.price,
                l.closed_at,
                l.updated,
                l.version,
            ]));
            for b in &l.bids {
                out.push(j(&[
                    2,
                    l.id,
                    b.pid,
                    b.first,
                    b.first_at,
                    b.held,
                    b.auto_total,
                    b.auto_at,
                    b.final_total,
                    b.final_at,
                ]));
            }
        }
        for r in &self.owed {
            out.push(j(&[3, r.pid, r.product, r.category, r.skill_id, r.gp]));
        }
        for r in &self.untold {
            out.push(j(&[4, r.pid, r.product, r.category, r.skill_id, r.gp]));
        }
        for w in &self.won {
            out.push(j(&[
                5, w.pid, w.product, w.agent_id, w.category, w.skill_id, w.grade, w.price,
            ]));
        }
        for (pid, lot) in &self.reports {
            out.push(j(&[6, *pid, *lot]));
        }
        out.join("\n")
    }

    /// [`Self::render`] read back. A line it does not know is skipped.
    pub fn parse(text: &str) -> Self {
        let mut house = Self::default();
        for line in text.lines() {
            let v = player_settings::split_numbers(line);
            let refund = |v: &[i64]| Refund {
                pid: v[1],
                product: v[2],
                category: v[3],
                skill_id: v[4],
                gp: v[5],
            };
            match (v.first(), v.len()) {
                (Some(0), 3) => {
                    house.round = v[1];
                    house.next_id = v[2];
                }
                (Some(1), 18) => house.lots.push(Lot {
                    id: v[1],
                    agent_id: v[2],
                    category: v[3],
                    skill_id: v[4],
                    grade: v[5],
                    price_start: v[6],
                    start: v[7],
                    first_end: v[8],
                    final_end: v[9],
                    phase: Phase::from(v[10]),
                    leader: v[11],
                    bid_count: v[12],
                    winner: v[13],
                    price: v[14],
                    closed_at: v[15],
                    updated: v[16],
                    version: v[17],
                    bids: Vec::new(),
                }),
                (Some(2), 10) => {
                    if let Some(lot) = house.lot_mut(v[1]) {
                        lot.bids.push(Bid {
                            pid: v[2],
                            first: v[3],
                            first_at: v[4],
                            held: v[5],
                            auto_total: v[6],
                            auto_at: v[7],
                            final_total: v[8],
                            final_at: v[9],
                        });
                    }
                }
                (Some(3), 6) => house.owed.push(refund(&v)),
                (Some(4), 6) => house.untold.push(refund(&v)),
                (Some(5), 8) => house.won.push(Won {
                    pid: v[1],
                    product: v[2],
                    agent_id: v[3],
                    category: v[4],
                    skill_id: v[5],
                    grade: v[6],
                    price: v[7],
                }),
                (Some(6), 3) => {
                    house.reports.insert((v[1], v[2]));
                }
                _ => {}
            }
        }
        house
    }

    /// Open the round due and close every round past its deadline.
    pub fn tick(&mut self, econ: &Economy, now: i64) {
        let c = &econ.catalogue.config.auctions;
        let interval = c.interval_minutes.max(1) * 60;
        let due = now - now.rem_euclid(interval);
        if due > self.round {
            self.round = due;
            self.dirty = true;
            for _ in 0..c.lots_per_round {
                if let Some(lot) = self.new_lot(econ, due) {
                    self.lots.push(lot);
                }
            }
        }
        let ids: Vec<i64> = self
            .lots
            .iter()
            .filter(|l| l.phase.is_open())
            .map(|l| l.id)
            .collect();
        for id in ids {
            self.close_due(id, now);
        }
        let mut closed: Vec<(i64, i64)> = self
            .lots
            .iter()
            .filter(|l| !l.phase.is_open())
            .map(|l| (l.closed_at, l.id))
            .collect();
        if closed.len() > c.keep_closed {
            closed.sort_unstable();
            let drop: BTreeSet<i64> = closed[..closed.len() - c.keep_closed]
                .iter()
                .map(|(_, id)| *id)
                .collect();
            self.lots.retain(|l| !drop.contains(&l.id));
            let kept: BTreeSet<i64> = self.lots.iter().map(|l| l.id).collect();
            self.reports.retain(|(_, lot)| kept.contains(lot));
            self.dirty = true;
        }
    }

    fn new_lot(&mut self, econ: &Economy, start: i64) -> Option<Lot> {
        let cat = &econ.catalogue;
        let c = &cat.config.auctions;
        let total: i64 = c.grades.iter().sum();
        let mut pick = econ.below(total.max(1) as usize) as i64;
        let grade = c.grades.iter().position(|w| {
            pick -= *w;
            pick < 0
        })? as i64
            + 1;
        let scout = if (econ.below(100) as i64) < c.special_percent && !cat.players.is_empty() {
            let mut ids: Vec<i64> = cat.players.keys().copied().collect();
            ids.sort_unstable();
            scouts::special_scout(ids[econ.below(ids.len())], grade)
        } else {
            let clubs: Vec<i64> = cat
                .clubs
                .values()
                .filter(|c| !c.members.is_empty())
                .map(|c| c.id)
                .collect();
            if clubs.is_empty() {
                return None;
            }
            scouts::team_scout(clubs[econ.below(clubs.len())], grade)
        };
        self.next_id = self.next_id.max(0) + 1;
        let first_end = start + c.first_round_minutes * 60;
        Some(Lot {
            id: self.next_id,
            agent_id: scout.agent_id,
            category: scout.category,
            skill_id: scout.skill_id,
            grade,
            price_start: c.start_price[(grade - 1) as usize],
            start,
            first_end,
            final_end: first_end + c.final_round_minutes * 60,
            phase: Phase::FirstRound,
            leader: 0,
            bid_count: 0,
            winner: 0,
            price: 0,
            closed_at: 0,
            updated: start,
            version: 1,
            bids: Vec::new(),
        })
    }

    /// GP `pid` gets back from a lot without acting: owed until he next
    /// talks to the economy.
    fn owe(&mut self, lot: &Lot, pid: i64, gp: i64) {
        if gp > 0 {
            self.owed.push(Refund {
                pid,
                product: lot.id,
                category: lot.category,
                skill_id: lot.skill_id,
                gp,
            });
        }
    }

    fn report_all(&mut self, lot: &Lot, except: i64) {
        for b in &lot.bids {
            if b.pid != except {
                self.reports.insert((b.pid, lot.id));
            }
        }
    }

    /// Bring every bidder of a lot to what he must hold, returning anyone's
    /// excess (the acting player's is his to take at once).
    fn rebalance(&mut self, id: i64, actor: i64) -> i64 {
        let Some(mut lot) = self.lot(id).cloned() else {
            return 0;
        };
        let mut actor_back = 0;
        let pids: Vec<i64> = lot.bids.iter().map(|b| b.pid).collect();
        for pid in pids {
            let need = lot.required(pid);
            let b = lot.bid_mut(pid).expect("listed");
            if b.held > need {
                let back = b.held - need;
                b.held = need;
                if pid == actor {
                    actor_back += back;
                } else {
                    let snapshot = lot.clone();
                    self.owe(&snapshot, pid, back);
                }
            }
        }
        *self.lot_mut(id).expect("kept") = lot;
        actor_back
    }

    fn close_due(&mut self, id: i64, now: i64) {
        let Some(lot) = self.lot(id).cloned() else {
            return;
        };
        match lot.phase {
            Phase::FirstRound if now >= lot.first_end => match lot.bids.len() {
                0 => {
                    let l = self.lot_mut(id).expect("kept");
                    l.phase = Phase::Unsold;
                    l.closed_at = lot.first_end;
                    l.touch(lot.first_end);
                    self.dirty = true;
                }
                1 => {
                    // One bidder wins at once, paying his Auto Bid if he set
                    // one (READ, help text `0x79010f`).
                    let b = &lot.bids[0];
                    let price = if b.auto_total > 0 {
                        b.auto_total
                    } else {
                        b.first
                    };
                    self.award(id, b.pid, price, lot.first_end);
                }
                _ => {
                    let l = self.lot_mut(id).expect("kept");
                    l.phase = Phase::FinalRound;
                    l.touch(lot.first_end);
                    let snapshot = l.clone();
                    self.report_all(&snapshot, 0);
                    self.dirty = true;
                    self.close_due(id, now);
                }
            },
            Phase::FinalRound
                if now >= lot.final_end || lot.bids.iter().all(|b| b.final_total > 0) =>
            {
                let at = if now >= lot.final_end {
                    lot.final_end
                } else {
                    now
                };
                // Highest total wins, the earlier bid on a tie (READ, help
                // text `0x790122`); an Auto Bid stands for a bidder who made
                // no Final Round bid.
                let best = lot
                    .bids
                    .iter()
                    .filter_map(|b| match (b.final_total, b.auto_total) {
                        (f, _) if f > 0 => Some((b.pid, f, b.final_at)),
                        (_, a) if a > 0 => Some((b.pid, a, b.auto_at)),
                        _ => None,
                    })
                    .max_by(|x, y| x.1.cmp(&y.1).then(y.2.cmp(&x.2)));
                match best {
                    Some((pid, price, _)) => self.award(id, pid, price, at),
                    None => {
                        let price = lot.price_now();
                        self.award(id, lot.leader, price, at)
                    }
                }
            }
            _ => {}
        }
    }

    /// Close a lot to `winner` at `price`: he pays what he holds up to it,
    /// everyone else gets his back.
    fn award(&mut self, id: i64, winner: i64, price: i64, at: i64) {
        let Some(mut lot) = self.lot(id).cloned() else {
            return;
        };
        lot.phase = Phase::Sold;
        lot.winner = winner;
        lot.price = price;
        lot.closed_at = at;
        lot.touch(at);
        let backs: Vec<(i64, i64)> = lot
            .bids
            .iter_mut()
            .map(|b| {
                let keep = if b.pid == winner {
                    price.min(b.held)
                } else {
                    0
                };
                let back = b.held - keep;
                b.held = keep;
                (b.pid, back)
            })
            .collect();
        for (pid, back) in backs {
            self.owe(&lot, pid, back);
        }
        self.won.push(Won {
            pid: winner,
            product: id,
            agent_id: lot.agent_id,
            category: lot.category,
            skill_id: lot.skill_id,
            grade: lot.grade,
            price,
        });
        self.report_all(&lot, 0);
        *self.lot_mut(id).expect("kept") = lot;
        self.dirty = true;
    }

    /// Credit what the house owes `book`'s player: refunds into the wallet
    /// (then shown by the next refund poll) and won scouts into the Inbox,
    /// a scout waiting while the box is full.
    pub fn settle(&mut self, econ: &Economy, book: &mut Book, now: i64) {
        let pid = book.pid;
        let cat = &econ.catalogue;
        let keep = cat.config.history_keep;
        let (mine, rest): (Vec<Refund>, Vec<Refund>) =
            self.owed.drain(..).partition(|r| r.pid == pid);
        self.owed = rest;
        for r in mine {
            book.wallet.gp += r.gp;
            book.ledger(keep, now, "RETURN_GP", ("GP", r.product, r.gp), ("", 0, 0));
            self.untold.push(r);
            self.dirty = true;
        }
        let won: Vec<Won> = self.won.iter().copied().filter(|w| w.pid == pid).collect();
        for lot in won {
            let entity = scouts::designated_player(lot.agent_id).unwrap_or(0);
            let present = Present {
                id: 0,
                kind: crate::pes2021_myclub_presents::SCOUT,
                entity,
                count: 1,
                level: 1,
                term: 0,
                grade: lot.grade,
                category: lot.category,
                skill_id: lot.skill_id,
                item_type: 0,
                item_variation: 0,
                deadline: now + cat.config.present_days * 86_400,
                origin: Origin::Auction as i64,
                origin_ref: lot.product,
            };
            if crate::pes2021_myclub_presents::give(cat, book, present) {
                book.ledger(
                    keep,
                    now,
                    "SUCCESSFUL_BID",
                    ("SCOUT", lot.agent_id, 1),
                    ("GP", lot.product, lot.price),
                );
                self.won.retain(|w| *w != lot);
                self.dirty = true;
            }
        }
    }

    pub fn has_reports(&self, pid: i64) -> bool {
        self.reports.iter().any(|(p, _)| *p == pid)
    }
}

/// One lot as the lists read it (READ, converter `0x141014020`).
fn list_record(lot: &Lot, pid: i64, watched: &BTreeSet<i64>, max: usize) -> KvMessage {
    let b = lot.bid(pid);
    let mut m = KvMessage::new();
    m.set_num("product_id", lot.id)
        .set_num("scout_id", lot.agent_id)
        .set_num("grade", lot.grade)
        .set_record("skill", lot.skill_record())
        .set_num("price_now", lot.price_shown())
        .set_num("bid_num", lot.bid_count)
        .set_num("time_limit", lot.first_end)
        .set_num("finalround_end_time", lot.final_end)
        .set_text("auction_state", STATES[lot.state_for(pid)])
        .set_text("is_bid_user_max", yes(lot.is_full(max)))
        .set_num("update_time", lot.updated)
        .set_text("is_highest_bider", yes(lot.leader == pid && b.is_some()))
        .set_text("is_register_watchlist", yes(watched.contains(&lot.id)))
        .set_text("is_bid", yes(b.is_some()));
    m
}

/// `auction_scout_detail` (READ, converter `0x141013e90`).
fn detail_record(lot: &Lot, pid: i64, max: usize) -> KvMessage {
    let b = lot.bid(pid);
    let my = lot.my_price(pid);
    let reservation = b
        .filter(|b| b.auto_total > 0)
        .map_or(0, |b| b.auto_total - b.first);
    let mut m = KvMessage::new();
    m.set_num("product_id", lot.id)
        .set_num("scout_id", lot.agent_id)
        .set_num("grade", lot.grade)
        .set_record("skill", lot.skill_record())
        .set_num("price_now", lot.price_shown())
        .set_num("price_start", lot.price_start)
        .set_num("bid_num", lot.bid_count)
        .set_text("auction_state", STATES[lot.state_for(pid)])
        .set_num("auction_start_time", lot.start)
        .set_num("auction_end_time", lot.first_end)
        .set_num("finalround_end_time", lot.final_end)
        .set_text("is_bid", yes(bid_this_round(lot, b)))
        .set_text("is_highest_bidder", yes(lot.leader == pid && b.is_some()))
        .set_text("is_bid_user_max", yes(lot.is_full(max)))
        .set_text("is_reservation", yes(reservation > 0))
        .set_num("second_price", lot.nth_price(1))
        .set_num("third_price", lot.nth_price(2))
        .set_num("my_price", my)
        .set_num("reservation_price", reservation);
    m
}

/// The detail's `is_bid`: whether the player has bid in the round now open.
/// In the Final Round that is his one sealed bid, which the client also
/// assumes for `AUCTION_USER_STATE_NOT_BE_FINAL_ROUND_BID` (READ, converter
/// `0x141013e90`). OBSERVED 2026-10-07: sent YES for a 1st Round bidder in
/// state `FINAL_ROUND`, the detail screen showed "Bid Made" and "You
/// already made a bid." and offered no Place Bid, so no Final Round bid
/// could be made.
fn bid_this_round(lot: &Lot, b: Option<&Bid>) -> bool {
    match lot.phase {
        Phase::FinalRound => b.is_some_and(|b| b.final_total > 0),
        _ => b.is_some(),
    }
}

/// `update_auction_scout_detail` (READ, decoder `0x141cfe000`).
fn update_record(lot: &Lot, pid: i64, max: usize) -> KvMessage {
    let d = detail_record(lot, pid, max);
    let mut m = KvMessage::new();
    m.set_num("auction_agent_id", lot.id)
        .set_num("price_now", lot.price_shown())
        .set_num("bid_num", lot.bid_count)
        .set_text("auction_state", STATES[lot.state_for(pid)])
        .set_text("is_finished", yes(!lot.phase.is_open()))
        .set_num("successful_bid_pid", lot.winner)
        .set_text("is_bid_user_max", yes(lot.is_full(max)));
    for key in [
        "second_price",
        "third_price",
        "my_price",
        "reservation_price",
    ] {
        m.set_num(key, d.num(key).unwrap_or(0));
    }
    m
}

fn yes_in(m: &KvMessage, key: &str) -> bool {
    m.text(key) == Some(YES)
}

/// A field of the request, on the named record or flat on the request.
fn nested<'a>(request: &'a KvMessage, record: &str) -> &'a KvMessage {
    request.record(record).unwrap_or(request)
}

fn numbers(m: &KvMessage, key: &str) -> Vec<i64> {
    match m.get(key) {
        Some(KvValue::Array(a)) => a.iter().filter_map(KvValue::as_i64).collect(),
        Some(KvValue::Number(n)) => vec![*n],
        Some(KvValue::List(l)) => l.iter().filter_map(|r| r.num("grade")).collect(),
        _ => Vec::new(),
    }
}

/// `(category, skill_id)` of a request element that names a scout type.
fn skill_of(m: &KvMessage) -> Option<(i64, i64)> {
    let skill = m.record("skill").unwrap_or(m);
    let category = skill
        .text("skill_category")
        .and_then(scouts::category_index)?;
    Some((category, skill.num("skill_id").unwrap_or(0)))
}

/// The search's filters (READ, serializer `0x141cecc50`; nesting and the
/// unit of `time_limit_*`, hours, are INFERRED and CHOSEN).
fn matches_search(lot: &Lot, f: &KvMessage, now: i64) -> bool {
    if yes_in(f, "is_settings_rarity") {
        let grades = numbers(f, "grade_list");
        if !grades.is_empty() && !grades.contains(&lot.grade) {
            return false;
        }
    }
    let within = |v: i64, lo: &str, hi: &str| {
        f.num(lo).is_none_or(|l| v >= l) && f.num(hi).is_none_or(|h| h <= 0 || v <= h)
    };
    if yes_in(f, "is_settings_price") && !within(lot.price_now(), "price_min", "price_max") {
        return false;
    }
    if yes_in(f, "is_settings_time_limit")
        && !within(
            (lot.first_end - now).max(0) / 3600,
            "time_limit_min",
            "time_limit_max",
        )
    {
        return false;
    }
    if yes_in(f, "is_settings_tender") && !within(lot.bid_count, "bid_min", "bid_max") {
        return false;
    }
    if yes_in(f, "is_settings_agent_skill") {
        let wanted: Vec<(i64, i64)> = match f.get("skill_list") {
            Some(KvValue::List(l)) => l.iter().filter_map(skill_of).collect(),
            Some(KvValue::Record(r)) => skill_of(r).into_iter().collect(),
            _ => Vec::new(),
        };
        if !wanted.is_empty() && !wanted.contains(&(lot.category, lot.skill_id)) {
            return false;
        }
    }
    true
}

fn page(reply: &mut KvMessage, list: &str, total_key: &str, rows: Vec<KvMessage>, start: usize) {
    let total = rows.len();
    let rows: Vec<KvMessage> = rows.into_iter().skip(start).take(PAGE).collect();
    reply.set_num(total_key, total as i64);
    reply.set_list(list, rows);
}

/// The Watch List the player keeps (record [`WATCH_KEY`]).
fn watched(store: &PlayerSettings, pid: i64) -> BTreeSet<i64> {
    player_settings::split_numbers(&store.field(pid, WATCH_KEY, "lots").unwrap_or_default())
        .into_iter()
        .collect()
}

fn watch_record(lots: &BTreeSet<i64>) -> Fields {
    player_settings::fields(&[(
        "lots",
        player_settings::join_numbers(&lots.iter().copied().collect::<Vec<_>>()),
    )])
}

/// One Wish List entry: `(wishlist_id, category, skill_id, grade)`.
type Wish = (i64, i64, i64, i64);

fn wishes(store: &PlayerSettings, pid: i64) -> (Vec<Wish>, i64) {
    let list = store
        .field(pid, WISH_KEY, "wishes")
        .unwrap_or_default()
        .split(';')
        .filter_map(|e| {
            let v = player_settings::split_numbers(e);
            (v.len() == 4).then(|| (v[0], v[1], v[2], v[3]))
        })
        .collect();
    let next = store
        .field(pid, WISH_KEY, "next")
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or(1);
    (list, next)
}

fn wish_record(list: &[Wish], next: i64) -> Fields {
    let text = list
        .iter()
        .map(|w| player_settings::join_numbers(&[w.0, w.1, w.2, w.3]))
        .collect::<Vec<_>>()
        .join(";");
    player_settings::fields(&[("wishes", text), ("next", next.to_string())])
}

/// The player's club name, for the participants list. CHOSEN: this
/// generation keeps no other name for a `pid`.
fn club_name(store: &PlayerSettings, pid: i64) -> String {
    store
        .field(pid, crate::pes2021_myclub::TEAM_KEY, "team_name")
        .unwrap_or_default()
}

/// What an auction command changed besides the book: player records.
pub type Saves = Vec<(String, Fields)>;

/// Answer one auction command. The house has been ticked and the player's
/// debts settled by the caller; a refusal leaves both as they were only if
/// the caller restores them (`crate::pes2021_myclub`).
#[allow(clippy::too_many_arguments)]
pub fn answer(
    econ: &Economy,
    house: &mut AuctionHouse,
    store: &PlayerSettings,
    book: &mut Book,
    command: &str,
    request: &KvMessage,
    now: i64,
    reply: &mut KvMessage,
    saves: &mut Saves,
) -> Result<(), &'static str> {
    let pid = book.pid;
    let c = &econ.catalogue.config.auctions;
    let max = c.max_bidders;
    let product = request.num("product_id").unwrap_or(0);
    match command {
        "CMD_GET_MYCLUB_REFINE_SEARCH_AUCTION_LIST" => {
            let filters = nested(request, "refine_search_auction");
            let watch = watched(store, pid);
            let rows: Vec<KvMessage> = house
                .lots
                .iter()
                .filter(|l| l.phase.is_open() && matches_search(l, filters, now))
                .map(|l| list_record(l, pid, &watch, max))
                .collect();
            let start = request
                .num("start_index")
                .or_else(|| filters.num("start_index"))
                .unwrap_or(0)
                .max(0) as usize;
            page(
                reply,
                "auction_info_list",
                "total_auction_info_list_num",
                rows,
                start,
            );
        }
        "CMD_GET_MYCLUB_AUCTION_WATCH_LIST" => {
            let watch = watched(store, pid);
            let mut lots: Vec<&Lot> = house
                .lots
                .iter()
                .filter(|l| watch.contains(&l.id) || l.bid(pid).is_some())
                .collect();
            lots.sort_by_key(|l| (!l.phase.is_open(), l.first_end, l.id));
            let rows = lots
                .into_iter()
                .map(|l| list_record(l, pid, &watch, max))
                .collect();
            page(
                reply,
                "auction_info_list",
                "total_auction_info_list_num",
                rows,
                0,
            );
        }
        "CMD_GET_MYCLUB_AUCTION_REPORT_LIST" => {
            let watch = watched(store, pid);
            let ids: Vec<i64> = house
                .reports
                .iter()
                .filter(|(p, _)| *p == pid)
                .map(|(_, l)| *l)
                .collect();
            let rows: Vec<KvMessage> = ids
                .iter()
                .filter_map(|id| house.lot(*id))
                .map(|l| list_record(l, pid, &watch, max))
                .collect();
            if !ids.is_empty() {
                house.reports.retain(|(p, _)| *p != pid);
                house.dirty = true;
            }
            reply.set_num("total_auction_report_list_num", rows.len() as i64);
            reply.set_list("auction_report_list", rows);
        }
        "CMD_GET_MYCLUB_AUCTION_SCOUT_DETAIL" => {
            let lot = house.lot(product).ok_or(ERR_NOTFOUND)?;
            reply.set_record("auction_scout_detail", detail_record(lot, pid, max));
            let version = lot.version;
            house.viewing.insert(pid, (product, version));
        }
        "CMD_WATCH_MYCLUB_AUCTION_SCOUT_DETAIL" => {
            if let Some((id, seen)) = house.viewing.get(&pid).copied() {
                if let Some(lot) = house.lot(id).filter(|l| l.version > seen) {
                    reply.set_record("update_auction_scout_detail", update_record(lot, pid, max));
                    let version = lot.version;
                    house.viewing.insert(pid, (id, version));
                }
            }
        }
        "CMD_LEAVE_MYCLUB_AUCTION_SCOUT_DETAIL" => {
            house.viewing.remove(&pid);
        }
        "CMD_TENDER_MYCLUB_AUCTION_SCOUT" => {
            let amount = request.num("tender_gp").unwrap_or(0);
            tender(econ, house, book, product, amount, now)?;
            let lot = house.lot(product).expect("bid on");
            reply
                .set_record("auction_scout_detail", detail_record(lot, pid, max))
                .set_num("gp", book.wallet.gp);
        }
        "CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION" => {
            let amount = request.num("tender_gp").unwrap_or(0);
            reserve(econ, house, book, product, amount, now)?;
            let lot = house.lot(product).expect("reserved on");
            reply
                .set_record("auction_scout_detail", detail_record(lot, pid, max))
                .set_num("gp", book.wallet.gp);
        }
        "CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION_CANCEL" => {
            let gain = cancel_reservation(econ, house, book, product, now)?;
            let lot = house.lot(product).expect("cancelled on");
            reply
                .set_record("auction_scout_detail", detail_record(lot, pid, max))
                .set_num("gp", book.wallet.gp)
                .set_num("gain_gp", gain);
        }
        "CMD_GET_MYCLUB_AUCTION_SCOUT_TENDER_USERINFOLIST" => {
            let lot = house.lot(product).ok_or(ERR_NOTFOUND)?;
            let rows: Vec<KvMessage> = lot
                .bids
                .iter()
                .map(|b| {
                    let mut m = KvMessage::new();
                    m.set_num("pid", b.pid).set_record(
                        "pname",
                        crate::pairing::player_name(&club_name(store, b.pid)),
                    );
                    m
                })
                .collect();
            reply.set_num("auction_tender_userlist_num", rows.len() as i64);
            reply.set_list("auction_tender_userlist", rows);
        }
        "CMD_GET_MYCLUB_AUCTION_PRICE_RANKING" => {
            let since = if request.text("ranking_kind") == Some(ALL) {
                i64::MIN
            } else {
                crate::pes2021_myclub_economy::week_start(now)
            };
            let mut sold: Vec<&Lot> = house
                .lots
                .iter()
                .filter(|l| l.phase == Phase::Sold && l.closed_at >= since)
                .collect();
            sold.sort_by(|a, b| b.price.cmp(&a.price).then(a.closed_at.cmp(&b.closed_at)));
            let rows: Vec<KvMessage> = sold
                .iter()
                .take(RANKING_MAX)
                .enumerate()
                .map(|(i, l)| {
                    let mut m = KvMessage::new();
                    m.set_num("product_id", l.id)
                        .set_num("rank", i as i64 + 1)
                        .set_num("scout_id", l.agent_id)
                        .set_num("grade", l.grade)
                        .set_record("skill", l.skill_record())
                        .set_num("price", l.price)
                        .set_num("end_time", l.closed_at);
                    m
                })
                .collect();
            reply.set_num("auction_price_ranking_num", rows.len() as i64);
            reply.set_list("auction_price_ranking", rows);
        }
        "CMD_GET_MYCLUB_AUCTION_SUCCESSFUL_BID_INFO" => {
            let scout = request.num("scout_id").unwrap_or(0);
            let grade = request.num("grade").unwrap_or(0);
            let mut sold: Vec<&Lot> = house
                .lots
                .iter()
                .filter(|l| l.phase == Phase::Sold && l.agent_id == scout && l.grade == grade)
                .collect();
            sold.sort_by_key(|l| std::cmp::Reverse(l.closed_at));
            let latest: Vec<i64> = sold.iter().take(LATEST).map(|l| l.price).collect();
            // READ: the list is read as bare numbers (no field names under
            // it in decoder `0x141c86b70`); that they are prices is INFERRED
            // from the screen's "Latest 5 Auctions".
            if !latest.is_empty() {
                reply.set_num_array("auction_successful_bid_list", &latest);
            }
            reply.set_num("auction_successful_bid_list_num", latest.len() as i64);
            if let Some(best) = sold
                .iter()
                .max_by(|a, b| a.price.cmp(&b.price).then(b.closed_at.cmp(&a.closed_at)))
            {
                reply
                    .set_num("best_bid_amount_price", best.price)
                    .set_num("best_bid_amount_day", best.closed_at);
            }
            let mean = if sold.is_empty() {
                0
            } else {
                sold.iter().map(|l| l.price).sum::<i64>() / sold.len() as i64
            };
            reply.set_num("average_bid_price", mean);
        }
        "CMD_ADD_MYCLUB_AUCTION_WATCH_LIST" => {
            house.lot(product).ok_or(ERR_NOTFOUND)?;
            let mut watch = watched(store, pid);
            watch.retain(|id| house.lot(*id).is_some());
            if !watch.contains(&product) {
                if watch.len() >= c.watch_max {
                    return Err(ERR_REFUSED);
                }
                watch.insert(product);
            }
            saves.push((WATCH_KEY.to_string(), watch_record(&watch)));
        }
        "CMD_DELETE_MYCLUB_AUCTION_WATCH_LIST" => {
            let mut watch = watched(store, pid);
            if yes_in(request, "is_all") {
                watch.clear();
            } else {
                watch.remove(&product);
            }
            saves.push((WATCH_KEY.to_string(), watch_record(&watch)));
        }
        "CMD_GET_MYCLUB_AUCTION_WISH_LIST" => {
            let (list, _) = wishes(store, pid);
            let rows: Vec<KvMessage> = list
                .iter()
                .map(|w| {
                    let exhibited = house.lots.iter().any(|l| {
                        l.phase == Phase::FirstRound
                            && l.category == w.1
                            && l.skill_id == w.2
                            && l.grade == w.3
                    });
                    let mut m = KvMessage::new();
                    m.set_num("wishlist_id", w.0)
                        .set_record("skill", skill_record(w.1, w.2))
                        .set_num("grade", w.3)
                        .set_text("is_exhibited", yes(exhibited));
                    m
                })
                .collect();
            let start = request.num("start_index").unwrap_or(0).max(0) as usize;
            page(
                reply,
                "wish_info_list",
                "total_wish_info_list_num",
                rows,
                start,
            );
        }
        "CMD_ADD_MYCLUB_AUCTION_WISH_LIST" => {
            let wanted = request.record("agent").unwrap_or(request);
            let (category, skill_id) = skill_of(wanted)
                .or_else(|| skill_of(request))
                .ok_or(ERR_REFUSED)?;
            let grade = wanted
                .num("grade")
                .or_else(|| request.num("grade"))
                .unwrap_or(0);
            let (mut list, next) = wishes(store, pid);
            if list
                .iter()
                .any(|w| (w.1, w.2, w.3) == (category, skill_id, grade))
            {
                return Err(ERR_REFUSED);
            }
            if list.len() >= WISH_MAX {
                return Err(ERR_REFUSED);
            }
            list.push((next.max(1), category, skill_id, grade));
            saves.push((WISH_KEY.to_string(), wish_record(&list, next.max(1) + 1)));
        }
        "CMD_DELETE_MYCLUB_AUCTION_WISH_LIST" => {
            let (mut list, next) = wishes(store, pid);
            let wanted = request.record("agent").unwrap_or(request);
            match wanted
                .num("wishlist_id")
                .or_else(|| request.num("wishlist_id"))
                .filter(|id| *id > 0)
            {
                Some(id) => list.retain(|w| w.0 != id),
                None => {
                    let (category, skill_id) = skill_of(wanted).ok_or(ERR_NOTFOUND)?;
                    let grade = wanted.num("grade").unwrap_or(0);
                    list.retain(|w| (w.1, w.2, w.3) != (category, skill_id, grade));
                }
            }
            saves.push((WISH_KEY.to_string(), wish_record(&list, next)));
        }
        "CMD_SET_MYCLUB_WISHLIST_AT_TOP" => {
            let (mut list, next) = wishes(store, pid);
            let id = request.num("wishlist_id").unwrap_or(0);
            let at = list.iter().position(|w| w.0 == id).ok_or(ERR_NOTFOUND)?;
            let w = list.remove(at);
            list.insert(0, w);
            saves.push((WISH_KEY.to_string(), wish_record(&list, next)));
        }
        "CMD_REQWATCH_MYCLUB_AUCTION_REFUNDED_GP" => {
            let mine: Vec<Refund> = house
                .untold
                .iter()
                .copied()
                .filter(|r| r.pid == pid)
                .collect();
            if !mine.is_empty() {
                house.untold.retain(|r| r.pid != pid);
                house.dirty = true;
                let total = book.wallet.gp;
                let rows: Vec<KvMessage> = mine
                    .iter()
                    .map(|r| {
                        let mut m = KvMessage::new();
                        m.set_num("product_id", r.product)
                            .set_record("skill", skill_record(r.category, r.skill_id))
                            .set_num("gp", r.gp)
                            .set_num("total_gp", total);
                        m
                    })
                    .collect();
                reply
                    .set_list("refunded_gp_list", rows)
                    .set_num("total_gp", total);
            }
        }
        _ => {}
    }
    Ok(())
}

/// Take `delta` from the wallet, or give it back when negative.
fn charge(book: &mut Book, delta: i64) -> Result<(), &'static str> {
    if delta > book.wallet.gp {
        return Err(ERR_INSUFFICIENT_TENDER_GP);
    }
    book.wallet.gp -= delta;
    Ok(())
}

/// `CMD_TENDER_MYCLUB_AUCTION_SCOUT`.
pub fn tender(
    econ: &Economy,
    house: &mut AuctionHouse,
    book: &mut Book,
    product: i64,
    amount: i64,
    now: i64,
) -> Result<(), &'static str> {
    let pid = book.pid;
    let c = &econ.catalogue.config.auctions;
    let keep = econ.catalogue.config.history_keep;
    let mut lot = house.lot(product).cloned().ok_or(ERR_NOTFOUND)?;
    if amount <= 0 {
        return Err(ERR_REFUSED);
    }
    match lot.phase {
        Phase::FirstRound => {
            let known = lot.bid(pid).is_some();
            if !known && lot.is_full(c.max_bidders) {
                return Err(ERR_BID_USER_MAX);
            }
            let leads = lot.leader == pid && known;
            let floor_ok = if leads {
                amount > lot.bid(pid).map_or(0, |b| b.first)
            } else if lot.leader == 0 {
                amount >= lot.price_start
            } else {
                amount > lot.price_now()
            };
            if !floor_ok {
                return Err(ERR_REFUSED);
            }
            if !known {
                lot.bids.push(Bid {
                    pid,
                    ..Default::default()
                });
            }
            let previous = lot.leader;
            {
                let b = lot.bid_mut(pid).expect("added");
                b.first = amount;
                b.first_at = now;
            }
            lot.leader = pid;
            let need = lot.required(pid);
            let held = lot.bid(pid).map_or(0, |b| b.held);
            charge(book, need - held)?;
            lot.bid_mut(pid).expect("added").held = need;
            lot.bid_count += 1;
            lot.touch(now);
            *house.lot_mut(product).expect("kept") = lot.clone();
            house.rebalance(product, pid);
            if previous != 0 && previous != pid {
                house.reports.insert((previous, product));
            }
            book.ledger(
                keep,
                now,
                if known { "ADD_BID" } else { "BID" },
                ("", 0, 0),
                ("GP", product, need - held),
            );
        }
        Phase::FinalRound => {
            let b = lot.bid(pid).ok_or(ERR_TENDER_TIMEOUT)?;
            if b.final_total > 0 {
                return Err(ERR_REFUSED);
            }
            let total = if lot.leader == pid {
                b.first + amount
            } else {
                amount
            };
            if total < lot.price_now() {
                return Err(ERR_REFUSED);
            }
            {
                let b = lot.bid_mut(pid).expect("found");
                b.final_total = total;
                b.final_at = now;
                b.auto_total = 0;
            }
            let need = lot.required(pid);
            let held = lot.bid(pid).map_or(0, |b| b.held);
            charge(book, need - held)?;
            lot.bid_mut(pid).expect("found").held = need;
            lot.touch(now);
            *house.lot_mut(product).expect("kept") = lot;
            book.ledger(
                keep,
                now,
                "ADD_BID",
                ("", 0, 0),
                ("GP", product, need - held),
            );
            house.close_due(product, now);
        }
        Phase::Sold | Phase::Unsold => return Err(ERR_TENDER_TIMEOUT),
    }
    house.dirty = true;
    Ok(())
}

/// `CMD_TENDER_MYCLUB_AUCTION_SCOUT_FINALROUND_RESERVATION`: an Auto Bid of
/// `amount` over the player's own 1st Round bid.
pub fn reserve(
    econ: &Economy,
    house: &mut AuctionHouse,
    book: &mut Book,
    product: i64,
    amount: i64,
    now: i64,
) -> Result<(), &'static str> {
    let pid = book.pid;
    let keep = econ.catalogue.config.history_keep;
    let mut lot = house.lot(product).cloned().ok_or(ERR_NOTFOUND)?;
    if lot.phase != Phase::FirstRound {
        return Err(ERR_TENDER_TIMEOUT);
    }
    let b = lot.bid(pid).ok_or(ERR_REFUSED)?;
    if amount <= 0 {
        return Err(ERR_REFUSED);
    }
    let total = b.first + amount;
    {
        let b = lot.bid_mut(pid).expect("found");
        b.auto_total = total;
        b.auto_at = now;
    }
    let need = lot.required(pid);
    let held = lot.bid(pid).map_or(0, |b| b.held);
    charge(book, need - held)?;
    lot.bid_mut(pid).expect("found").held = need;
    lot.touch(now);
    *house.lot_mut(product).expect("kept") = lot;
    if need != held {
        book.ledger(
            keep,
            now,
            "BID_RESERVATION",
            ("", 0, 0),
            ("GP", product, need - held),
        );
    }
    house.dirty = true;
    Ok(())
}

/// `..._RESERVATION_CANCEL`: the Auto Bid withdrawn and its GP returned at
/// once; the GP returned.
pub fn cancel_reservation(
    econ: &Economy,
    house: &mut AuctionHouse,
    book: &mut Book,
    product: i64,
    now: i64,
) -> Result<i64, &'static str> {
    let pid = book.pid;
    let keep = econ.catalogue.config.history_keep;
    let mut lot = house.lot(product).cloned().ok_or(ERR_NOTFOUND)?;
    if !lot.phase.is_open() {
        return Err(ERR_TENDER_TIMEOUT);
    }
    let b = lot
        .bid_mut(pid)
        .filter(|b| b.auto_total > 0)
        .ok_or(ERR_REFUSED)?;
    b.auto_total = 0;
    lot.touch(now);
    *house.lot_mut(product).expect("kept") = lot;
    let back = house.rebalance(product, pid);
    book.wallet.gp += back;
    if back > 0 {
        book.ledger(keep, now, "RETURN_GP", ("GP", product, back), ("", 0, 0));
    }
    house.dirty = true;
    Ok(back)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pes2021_myclub_catalogue::{test_database, Catalogue};
    use crate::pes2021_myclub_config::MyclubConfig;

    fn econ() -> Economy {
        let mut config = MyclubConfig {
            enabled: true,
            ..Default::default()
        };
        config.auctions.enabled = true;
        config.auctions.lots_per_round = 3;
        Economy::with_seed(
            Catalogue::build(config, &test_database(4, 22), None).expect("catalogue"),
            7,
        )
    }

    fn book(store: &PlayerSettings, pid: i64, gp: i64) -> Book {
        let mut b = Book::load(store, pid);
        b.wallet.progress = "PROGRESS_CONTINUE_MYCLUB".into();
        b.wallet.gp = gp;
        b
    }

    const T0: i64 = 1_800_000_000 - 1_800_000_000 % 21_600;

    #[test]
    fn a_round_opens_on_the_interval_and_survives_storage() {
        let e = econ();
        let mut h = AuctionHouse::default();
        h.tick(&e, T0 + 10);
        assert_eq!(h.lots.len(), 3);
        assert!(h.take_dirty());
        h.tick(&e, T0 + 20);
        assert_eq!(h.lots.len(), 3, "one round per interval");
        assert!(!h.take_dirty());
        let back = AuctionHouse::parse(&h.render());
        assert_eq!(back.lots, h.lots);
        assert_eq!(back.round, h.round);
        assert!(
            h.lots.iter().all(|l| (3..=5).contains(&l.grade)),
            "the default weights give 3 to 5 stars"
        );
    }

    #[test]
    fn an_outbid_player_is_refunded_and_a_lone_bidder_wins_at_once() {
        let e = econ();
        let store = PlayerSettings::default();
        let mut h = AuctionHouse::default();
        h.tick(&e, T0);
        let id = h.lots[0].id;
        let start = h.lots[0].price_start;
        let (mut a, mut b) = (book(&store, 1, 100_000), book(&store, 2, 100_000));
        tender(&e, &mut h, &mut a, id, start, T0 + 5).expect("first bid at the start price");
        assert_eq!(a.wallet.gp, 100_000 - start);
        assert_eq!(
            tender(&e, &mut h, &mut b, id, start, T0 + 6),
            Err(ERR_REFUSED),
            "must beat the price"
        );
        tender(&e, &mut h, &mut b, id, start + 100, T0 + 7).expect("outbids");
        assert_eq!(
            h.owed,
            vec![Refund {
                pid: 1,
                product: id,
                category: h.lots[0].category,
                skill_id: h.lots[0].skill_id,
                gp: start
            }]
        );
        assert!(
            h.reports.contains(&(1, id)),
            "the outbid player has a report"
        );
        h.settle(&e, &mut a, T0 + 8);
        assert_eq!(a.wallet.gp, 100_000, "credited on the next request");
        assert_eq!(h.untold.len(), 1, "and shown by the next refund poll");

        // A lot with one bidder closes to him at the 1st Round's end.
        let lone = h.lots[1].id;
        let price = h.lots[1].price_start;
        tender(&e, &mut h, &mut a, lone, price, T0 + 9).expect("bid");
        h.tick(&e, h.lots[1].first_end);
        let l = h.lot(lone).expect("kept");
        assert_eq!((l.phase, l.winner, l.price), (Phase::Sold, 1, price));
        h.settle(&e, &mut a, h.lots[1].first_end);
        assert_eq!(a.presents.len(), 1, "the scout is in the Inbox");
        assert_eq!(a.presents[0].origin, Origin::Auction as i64);
    }

    #[test]
    fn the_final_round_is_sealed_and_the_higher_total_wins() {
        let e = econ();
        let store = PlayerSettings::default();
        let mut h = AuctionHouse::default();
        h.tick(&e, T0);
        let id = h.lots[0].id;
        let start = h.lots[0].price_start;
        let (mut a, mut b) = (book(&store, 1, 100_000), book(&store, 2, 100_000));
        tender(&e, &mut h, &mut a, id, start, T0 + 1).unwrap();
        tender(&e, &mut h, &mut b, id, start + 1_000, T0 + 2).unwrap();
        h.settle(&e, &mut a, T0 + 3);
        // An Auto Bid: 3,000 over a's own 1st Round bid, held at once.
        reserve(&e, &mut h, &mut a, id, 3_000, T0 + 4).unwrap();
        assert_eq!(a.wallet.gp, 100_000 - start - 3_000);
        let first_end = h.lot(id).unwrap().first_end;
        h.tick(&e, first_end);
        assert_eq!(h.lot(id).unwrap().phase, Phase::FinalRound);
        assert_eq!(h.lot(id).unwrap().state_for(1), FINAL_ROUND);
        let is_bid = |h: &AuctionHouse, pid| {
            detail_record(h.lot(id).unwrap(), pid, 30)
                .text("is_bid")
                .map(str::to_string)
        };
        assert_eq!(
            is_bid(&h, 2).as_deref(),
            Some("NO"),
            "a 1st Round bid is not a Final Round bid"
        );
        // The leader adds 500 to his standing bid; a's Auto Bid is higher.
        tender(&e, &mut h, &mut b, id, 500, first_end + 10).unwrap();
        assert_eq!(is_bid(&h, 2).as_deref(), Some("YES"));
        assert_eq!(b.wallet.gp, 100_000 - start - 1_500);
        assert_eq!(
            tender(&e, &mut h, &mut b, id, 500, first_end + 11),
            Err(ERR_REFUSED),
            "one Final Round bid each"
        );
        let final_end = h.lot(id).unwrap().final_end;
        h.tick(&e, final_end);
        let l = h.lot(id).unwrap();
        assert_eq!(
            (l.winner, l.price),
            (1, start + 3_000),
            "a's Auto Bid of {} beats b's {}",
            start + 3_000,
            start + 1_500
        );
        h.settle(&e, &mut b, final_end);
        assert_eq!(
            b.wallet.gp, 100_000,
            "the loser's Final Round bid is returned"
        );
        h.settle(&e, &mut a, final_end);
        assert_eq!(a.wallet.gp, 100_000 - start - 3_000);
        assert_eq!(a.presents.len(), 1);
    }

    #[test]
    fn everyone_bidding_ends_the_final_round_and_a_tie_goes_to_the_earlier_bid() {
        let e = econ();
        let store = PlayerSettings::default();
        let mut h = AuctionHouse::default();
        h.tick(&e, T0);
        let id = h.lots[0].id;
        let start = h.lots[0].price_start;
        let (mut a, mut b) = (book(&store, 1, 100_000), book(&store, 2, 100_000));
        tender(&e, &mut h, &mut a, id, start, T0 + 1).unwrap();
        tender(&e, &mut h, &mut b, id, start + 10, T0 + 2).unwrap();
        let first_end = h.lot(id).unwrap().first_end;
        h.tick(&e, first_end);
        h.settle(&e, &mut a, first_end);
        tender(&e, &mut h, &mut a, id, start + 2_010, first_end + 1).unwrap();
        tender(&e, &mut h, &mut b, id, 2_000, first_end + 2).unwrap();
        let l = h.lot(id).unwrap();
        assert_eq!(l.phase, Phase::Sold, "closed when both had bid");
        assert_eq!(l.winner, 1, "equal totals: the earlier bid");
    }

    #[test]
    fn a_cancelled_auto_bid_returns_its_gp() {
        let e = econ();
        let store = PlayerSettings::default();
        let mut h = AuctionHouse::default();
        h.tick(&e, T0);
        let id = h.lots[0].id;
        let start = h.lots[0].price_start;
        let mut a = book(&store, 1, 100_000);
        tender(&e, &mut h, &mut a, id, start, T0 + 1).unwrap();
        reserve(&e, &mut h, &mut a, id, 2_000, T0 + 2).unwrap();
        assert_eq!(
            cancel_reservation(&e, &mut h, &mut a, id, T0 + 3),
            Ok(2_000)
        );
        assert_eq!(a.wallet.gp, 100_000 - start);
        assert_eq!(
            reserve(&e, &mut h, &mut a, id, 1_000_000, T0 + 4),
            Err(ERR_INSUFFICIENT_TENDER_GP)
        );
    }

    #[test]
    fn the_bidder_cap_refuses_a_newcomer() {
        let mut e = econ();
        let mut cat = e.catalogue.clone();
        cat.config.auctions.max_bidders = 1;
        e = Economy::with_seed(cat, 7);
        let store = PlayerSettings::default();
        let mut h = AuctionHouse::default();
        h.tick(&e, T0);
        let id = h.lots[0].id;
        let start = h.lots[0].price_start;
        tender(&e, &mut h, &mut book(&store, 1, 100_000), id, start, T0 + 1).unwrap();
        assert_eq!(
            tender(
                &e,
                &mut h,
                &mut book(&store, 2, 100_000),
                id,
                start + 1,
                T0 + 2
            ),
            Err(ERR_BID_USER_MAX)
        );
    }
}
