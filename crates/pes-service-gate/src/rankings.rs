//! The ranking boards PES 2017 and PES 2021 fetch over HTTP.
//!
//! Each is a command the client posts to the URL the gate's list gives for its
//! kind, form-encoded like every other HTTP command of the generation. The
//! kinds are the client's own defaults for each command's `urltype`, set by the
//! request class's constructor (observed): `RANK` and `RANK_BYID`
//! (`CMD_GET_RANKING`, `CMD_GET_RANKING_BYID`, which PES 2017 names
//! `CMD_GET_RANKING_BYID_CLIENT`), `DIVISION_RANK` and `DIVISION_RANK_BYID`,
//! and in PES 2021 only `CLAN_RANKING` and `CLAN_RANKING_BYID`.
//!
//! # The replies
//!
//! Every field, its nesting and its type are **observed** from the client's
//! document decoder for the reply, which looks each key up and tests the value's
//! type before it reads it (`tools/pes2021-command-schema.py`, `DOC_TYPES`):
//! PES 2021 `CmdGetRankingResult` at `0x141d4aad0`, `CmdGetDivisionRankingResult`
//! at `0x141d36860`, `CmdGetClanRankingResult` at `0x141dea820`; PES 2017's
//! ranking decoder at `0x3fd6f80` and its division ranking at `0x3fd1280`. A key
//! the reply leaves out fails the type test and keeps its default, so a field
//! whose values nothing establishes is left out rather than guessed.
//!
//! ```text
//! player boards (both titles):
//!   result, date, total_rank_num,
//!   rank_list: [ { rank, point,
//!                  user: { pid, <name>, division, favoriteTeam, favoritePlayer,
//!                          intro, manner,
//!                          match_record: { win_count, draw_count, lose_count,
//!                                          win_s_max, rating } } } ]
//!   <name> in PES 2021: pname: { name, xuid_one,
//!                                psn_user_id: { account_id, online_id, is_valid_cache },
//!                                is_deleted }
//!   <name> in PES 2017: name, xuid, xuid_one (and a console-only `npid`, left out)
//!
//! clan board (PES 2021):
//!   result, date, clan_ranking_num, clan_ranking_all_list_num,
//!   clan_ranking: [ { rank, rating,
//!                     basic_settings: { clan_name, enable_request, clan_comment, is_banned,
//!                                       owner_info: { user_id: { pid, pname }, coop_level,
//!                                                     is_follow, last_login,
//!                                                     current_online_mode,
//!                                                     is_join_online_mode } },
//!                     match_stats: { match_count, win_count, draw_count, lose_count,
//!                                    win_s, win_s_max, goal, lost_goal } } ]
//! ```
//!
//! # Where the numbers come from
//!
//! From [`Standings`], which a deployment backs with the World's own ranking:
//! [`pes_world::records::Records::ranking`], the order `CMD_GET_RANKING` already
//! answers PES 2013 with. What is **chosen** here:
//!
//! - A page starts at `start_index`, counted from 0 as the World's own
//!   `GetRanking` counts, and holds `view_num` rows, at most
//!   [`pes_world::world::MAX_RANKING_PAGE`]. PES 2017's `CMD_GET_RANKING` sends
//!   no `view_num` and gets that many. A `_BYID` request gets the page holding
//!   the player its `pid` names, as the World's `around` does.
//! - `sort` and `order` choose nothing: there is one order.
//! - `point` is the World's league points ([`pes_world::records::PlayerStats::points`]).
//! - `date` is the time of the answer, in Unix seconds.
//! - `rating` is the World's ([`PlayerStats::current_rating`]) and `division`
//!   its Online Divisions standing ([`division_name`]). A clan has no rating
//!   of its own; see [`CLAN_RATING`] and [`ClanStanding::add`].
//! - A clan is ranked by its members' records added together, by the same rule
//!   as a player. `is_old_season=YES` gets an empty board: no season is kept.
//!
//! # The myClub boards
//!
//! `CMD_GET_MYCLUB_RANKING` and `_BYID` (kinds `MYCLUB_RANKING`,
//! `MYCLUB_RANKING_BYID`, both titles) and PES 2021's
//! `CMD_GET_MYCLUB_WEEKLY_RANKING` and `_BYID` (`MYCLUB_WEEKLY_RANKING`,
//! `MYCLUB_WEEKLY_RANKING_BYID`). On PC each is sent by the online ranking task
//! (`TaskOnlineRanking`, READ: PES 2021 builds the commands by name at
//! `0x14106f5d0` and `0x14106f830`, state functions of that task; PES 2017
//! names `CmdGetMyclubRanking` at `0x34b9e21` in the same task's unit).
//!
//! ```text
//! myClub board (both titles; PES 2021 decoder 0x141da1da0):
//!   result, date, total_rank_num,
//!   rank_list: [ { user: <as the player boards>, rank, team_id, team_name } ]
//! weekly board (PES 2021, decoder 0x141dbcac0):
//!   result, date, total_rank_num, group_number,
//!   rank_list: [ { pid, pname, rank, max_weekly_point } ],
//!   reward_list: [ { rank, reward: <a present> } ]
//! ```
//!
//! The keys and their types are READ. That the myClub row's `user` record
//! nests as the player board's does is INFERRED: its decoder compares the same
//! keys in the same order, with `team_id` and `team_name` where the player
//! board has `point`. CHOSEN:
//!
//! - Both boards list only players holding a myClub team
//!   ([`Standings::myclub_teams`]); `team_id` is the team's base club and
//!   `team_name` the name the player gave it.
//! - The myClub board orders them by their whole record, the player board's
//!   order. `is_coach` chooses nothing.
//! - The weekly board counts only matches finished since Monday 00:00 UTC
//!   ([`week_start`]); `max_weekly_point` is that week's league points, or,
//!   with the myClub economy, the week's myClub weekly points
//!   ([`Standings::myclub_weekly`]). Each division is one group
//!   (`group_number` 1, [`WEEKLY_GROUP`]); with `is_group_ranking=YES` the
//!   board is the named player's group, with its `division` and the
//!   season's `reward_list` (`pes_era_keyvalue::pes2021_myclub_weekly`).
//!   Without the economy there are no groups, rewards or division.
//!   `is_old_season=YES` is the week before, with the economy (the
//!   season-end screens ask for it, OBSERVED 2026-10-07: answered empty, the
//!   client showed "No ranked users found." before the reward); without it,
//!   an empty board, as on the clan board.

use std::sync::Arc;

use pes_proto::kv::KvMessage;
use pes_world::records::{PlayerStats, RankEntry, Records};
use pes_world::world::MAX_RANKING_PAGE;
use pes_world::ProfileId;

/// A clan's rating on the clan board before any member has played. **Chosen**:
/// the World keeps ratings per player only, and nothing establishes how a
/// clan's is formed, so once a member has played it is the best member's, as
/// the clan record screens show.
pub const CLAN_RATING: i64 = 0;

/// A division as the client's table names it: `D1` the top, `D12` the bottom
/// (observed in both clients), and `NONE` for a player not yet placed.
pub fn division_name(s: &PlayerStats) -> String {
    let division = s.standing.division;
    if (1..=pes_world::standings::MAX_DIVISIONS).contains(&division) {
        format!("D{division}")
    } else {
        "NONE".to_string()
    }
}

/// The client's yes and no, compared as `== "YES"` (observed, PES 2021 getter
/// `0x141b9fbd0`).
const YES: &str = "YES";
const NO: &str = "NO";

/// One clan's standing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClanStanding {
    pub name: String,
    /// The leader's profile and name, when it is known.
    pub owner: Option<(ProfileId, String)>,
    pub comment: String,
    pub recruiting: bool,
    /// Every member's profiles, so a `_BYID` request can find its own clan.
    pub members: Vec<ProfileId>,
    /// The members' records added together. See [`ClanStanding::rank`].
    pub stats: PlayerStats,
}

/// Where the boards come from.
///
/// Implemented by the server, over whatever holds the World's records; kept a
/// trait so this crate does not have to know where that is.
pub trait Standings: Send + Sync {
    /// Every ranked player, best first, ranked from 1. `division` is the one a
    /// division board asks for, `None` for the overall board.
    fn players(&self, division: Option<&str>) -> Vec<RankEntry>;
    /// Every clan, best first, with its rank from 1.
    fn clans(&self) -> Vec<(u32, ClanStanding)>;
    /// Every player holding a myClub team, with that team. Empty for a
    /// deployment that keeps no team records, which has no myClub boards.
    fn myclub_teams(&self) -> Vec<(ProfileId, MyClubTeam)> {
        Vec::new()
    }
    /// Every player ranked by the matches finished at or after `since`, Unix
    /// seconds, best first and ranked from 1.
    fn since(&self, _since: i64) -> Vec<RankEntry> {
        Vec::new()
    }
    /// [`Self::since`] over the matches finished in `[since, until)`.
    fn between(&self, since: i64, until: i64) -> Vec<RankEntry> {
        if until == i64::MAX {
            self.since(since)
        } else {
            Vec::new()
        }
    }
    /// With the myClub economy: every player on the weekly ranking with its
    /// weekly points for the week starting `since`, with a name, in no order;
    /// with `group_of`, only that player's group (division), named. `None`
    /// without the economy, and the weekly board falls back to
    /// [`Self::since`].
    fn myclub_weekly(&self, _since: i64, _group_of: Option<ProfileId>) -> Option<WeeklyBoard> {
        None
    }
    /// Every ranked player tagged with one title (`Event::ProfileTitled`),
    /// best first and ranked from 1. Empty for a deployment that keeps no
    /// tags.
    fn of_title(&self, _title: &str) -> Vec<RankEntry> {
        Vec::new()
    }
    /// [`Self::players`] for the players of one title (`Title::as_str`). The
    /// default ignores the title, for a source that keeps no tags.
    fn players_in(&self, division: Option<&str>, _title: &str) -> Vec<RankEntry> {
        self.players(division)
    }
    /// [`Self::clans`] for the clans of one title. The default ignores the
    /// title.
    fn clans_in(&self, _title: &str) -> Vec<(u32, ClanStanding)> {
        self.clans()
    }
    /// [`Self::myclub_teams`] for the players of one title. The default
    /// ignores the title.
    fn myclub_teams_in(&self, _title: &str) -> Vec<(ProfileId, MyClubTeam)> {
        self.myclub_teams()
    }
    /// [`Self::since`] over one title's players. The default ignores the
    /// title.
    fn since_in(&self, since: i64, _title: &str) -> Vec<RankEntry> {
        self.since(since)
    }
    /// [`Self::between`] over one title's players. The default ignores the
    /// title.
    fn between_in(&self, since: i64, until: i64, _title: &str) -> Vec<RankEntry> {
        self.between(since, until)
    }
    /// [`Self::myclub_weekly`] over one title's players. The default ignores
    /// the title.
    fn myclub_weekly_in(
        &self,
        since: i64,
        group_of: Option<ProfileId>,
        _title: &str,
    ) -> Option<WeeklyBoard> {
        self.myclub_weekly(since, group_of)
    }
}

/// A source of standings narrowed to one title's players and clans, so a
/// title's boards never list another title's.
pub struct ForTitle(pub Arc<dyn Standings>, pub String);

impl Standings for ForTitle {
    fn players(&self, division: Option<&str>) -> Vec<RankEntry> {
        self.0.players_in(division, &self.1)
    }
    fn clans(&self) -> Vec<(u32, ClanStanding)> {
        self.0.clans_in(&self.1)
    }
    fn myclub_teams(&self) -> Vec<(ProfileId, MyClubTeam)> {
        self.0.myclub_teams_in(&self.1)
    }
    fn since(&self, since: i64) -> Vec<RankEntry> {
        self.0.since_in(since, &self.1)
    }
    fn between(&self, since: i64, until: i64) -> Vec<RankEntry> {
        self.0.between_in(since, until, &self.1)
    }
    fn myclub_weekly(&self, since: i64, group_of: Option<ProfileId>) -> Option<WeeklyBoard> {
        self.0.myclub_weekly_in(since, group_of, &self.1)
    }
    fn of_title(&self, title: &str) -> Vec<RankEntry> {
        self.0.of_title(title)
    }
}

/// The economy's weekly board. See [`Standings::myclub_weekly`].
#[derive(Debug, Clone, Default)]
pub struct WeeklyBoard {
    pub rows: Vec<(ProfileId, String, i64)>,
    /// A group board's division as the client spells it, `D12` to `D1`.
    pub division: Option<String>,
    /// `reward_list`, as the board sends it.
    pub rewards: Vec<KvMessage>,
}

/// A player's myClub team, as its board row names it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MyClubTeam {
    /// The base club the team was built on (`base_team_id`).
    pub id: i64,
    pub name: String,
}

/// The weekly board's one group. **Chosen**: nothing here splits players into
/// groups.
pub const WEEKLY_GROUP: i64 = 1;

/// The start of the week holding `now`: Monday 00:00 UTC, Unix seconds.
/// **Chosen**; when Konami's week turned over is not known.
pub fn week_start(now: i64) -> i64 {
    let day = now.div_euclid(86_400);
    // 1970-01-01 was a Thursday, three days after a Monday.
    (day - (day + 3).rem_euclid(7)) * 86_400
}

impl ClanStanding {
    /// Rank clans by the World's own rule for players, each clan's added-up
    /// record standing in for one entrant. Clans with no counted match are
    /// left out, as players are.
    pub fn rank(clans: Vec<ClanStanding>) -> Vec<(u32, ClanStanding)> {
        let mut records = Records::default();
        records.restore_stats(
            clans
                .iter()
                .enumerate()
                .map(|(i, c)| (ProfileId(i as i32), c.stats)),
        );
        let mut slots: Vec<Option<ClanStanding>> = clans.into_iter().map(Some).collect();
        records
            .ranking()
            .into_iter()
            .enumerate()
            .filter_map(|(rank, (slot, _))| {
                Some((rank as u32 + 1, slots.get_mut(slot.get() as usize)?.take()?))
            })
            .collect()
    }

    /// Add one member's record to the clan's.
    ///
    /// **Chosen**: counts add up; the two streaks take the best member's, since
    /// a clan's own run of results is not recorded anywhere.
    pub fn add(&mut self, s: &PlayerStats) {
        let t = &mut self.stats;
        t.played += s.played;
        t.won += s.won;
        t.drawn += s.drawn;
        t.lost += s.lost;
        t.goals_for += s.goals_for;
        t.goals_against += s.goals_against;
        t.win_streak = t.win_streak.max(s.win_streak);
        t.best_win_streak = t.best_win_streak.max(s.best_win_streak);
        if s.played > 0 {
            t.rating = t.rating.max(s.current_rating());
        }
    }
}

/// Which board a URL kind is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Board {
    Players { around: bool },
    Division { around: bool },
    Clans { around: bool },
    MyClub { around: bool },
    Weekly { around: bool },
}

impl Board {
    /// The board a kind names, from the path this server gave it.
    pub fn of_kind(kind: &str) -> Option<Self> {
        Some(match kind {
            "RANK" => Board::Players { around: false },
            "RANK_BYID" => Board::Players { around: true },
            "DIVISION_RANK" => Board::Division { around: false },
            "DIVISION_RANK_BYID" => Board::Division { around: true },
            "CLAN_RANKING" => Board::Clans { around: false },
            "CLAN_RANKING_BYID" => Board::Clans { around: true },
            "MYCLUB_RANKING" => Board::MyClub { around: false },
            "MYCLUB_RANKING_BYID" => Board::MyClub { around: true },
            "MYCLUB_WEEKLY_RANKING" => Board::Weekly { around: false },
            "MYCLUB_WEEKLY_RANKING_BYID" => Board::Weekly { around: true },
            _ => return None,
        })
    }

    fn command(self) -> &'static str {
        match self {
            Board::Players { around: false } => "CMD_GET_RANKING",
            Board::Players { around: true } => "CMD_GET_RANKING_BYID",
            Board::Division { around: false } => "CMD_GET_DIVISION_RANKING",
            Board::Division { around: true } => "CMD_GET_DIVISION_RANKING_BYID",
            Board::Clans { around: false } => "CMD_GET_CLAN_RANKING",
            Board::Clans { around: true } => "CMD_GET_CLAN_RANKING_BYID",
            Board::MyClub { around: false } => "CMD_GET_MYCLUB_RANKING",
            Board::MyClub { around: true } => "CMD_GET_MYCLUB_RANKING_BYID",
            Board::Weekly { around: false } => "CMD_GET_MYCLUB_WEEKLY_RANKING",
            Board::Weekly { around: true } => "CMD_GET_MYCLUB_WEEKLY_RANKING_BYID",
        }
    }

    fn around(self) -> bool {
        matches!(
            self,
            Board::Players { around: true }
                | Board::Division { around: true }
                | Board::Clans { around: true }
                | Board::MyClub { around: true }
                | Board::Weekly { around: true }
        )
    }
}

/// Which title's record shapes to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Pes2017,
    Pes2021,
}

/// The rows `fields` asks for out of `rows`, as (position from 0, row).
///
/// The same paging the World's `GetRanking` does: `start_index` and `view_num`,
/// or the page holding `target` when there is one.
fn page<T>(rows: &[T], fields: &[(String, String)], target: Option<usize>) -> (usize, usize) {
    let num = |key: &str| field(fields, key).and_then(|v| v.parse::<i64>().ok());
    let count = num("view_num").map_or(MAX_RANKING_PAGE, |n| {
        n.clamp(1, i64::from(MAX_RANKING_PAGE)) as u32
    }) as usize;
    let from = match target {
        Some(i) => i / count * count,
        None => num("start_index").map_or(0, |n| n.max(0) as usize),
    };
    (from.min(rows.len()), count)
}

fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// The requested player, from a `_BYID` request's `pid`.
fn target_pid(fields: &[(String, String)]) -> Option<ProfileId> {
    let pid = field(fields, "pid")?.parse::<i64>().ok()?;
    Some(ProfileId(pid as u32 as i32))
}

/// The client's `pid` for a profile: its 32 bits, unsigned.
fn pid(profile: ProfileId) -> i64 {
    pes_world::ids::wire_pid(profile.get())
}

/// PES 2021's name record, as its decoders read it everywhere.
fn pname(name: &str) -> KvMessage {
    let mut platform = KvMessage::new();
    platform
        .set_num("account_id", 0)
        .set_text("online_id", name)
        .set_text("is_valid_cache", NO);
    let mut record = KvMessage::new();
    record
        .set_text("name", name)
        .set_text("xuid_one", "")
        .set_record("psn_user_id", platform)
        .set_text("is_deleted", NO);
    record
}

fn match_record(s: &PlayerStats) -> KvMessage {
    let mut r = KvMessage::new();
    r.set_num("win_count", i64::from(s.won))
        .set_num("draw_count", i64::from(s.drawn))
        .set_num("lose_count", i64::from(s.lost))
        .set_num("win_s_max", i64::from(s.best_win_streak))
        .set_num("rating", i64::from(s.current_rating()));
    r
}

fn player_row(entry: &RankEntry, dialect: Dialect) -> KvMessage {
    let mut row = KvMessage::new();
    row.set_num("rank", i64::from(entry.rank))
        .set_num("point", i64::from(entry.stats.points()))
        .set_record("user", user_record(entry, dialect));
    row
}

fn myclub_row(entry: &RankEntry, team: &MyClubTeam, dialect: Dialect) -> KvMessage {
    let mut row = KvMessage::new();
    row.set_record("user", user_record(entry, dialect))
        .set_num("rank", i64::from(entry.rank))
        .set_num("team_id", team.id)
        .set_text("team_name", &team.name);
    row
}

fn weekly_row(entry: &RankEntry) -> KvMessage {
    let mut row = KvMessage::new();
    row.set_num("pid", pid(entry.profile))
        .set_record("pname", pname(&entry.name))
        .set_num("rank", i64::from(entry.rank))
        .set_num("max_weekly_point", i64::from(entry.stats.points()));
    row
}

/// The economy's weekly points as ranked entries, best first. A row shows
/// `stats.points()` as `max_weekly_point`, so the points ride in `won` and
/// `drawn` (three a win, one a draw) without changing what a row shows.
fn weekly_entries(mut weekly: Vec<(ProfileId, String, i64)>) -> Vec<RankEntry> {
    weekly.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    weekly
        .into_iter()
        .enumerate()
        .map(|(i, (profile, name, points))| {
            let points = u32::try_from(points.max(0)).unwrap_or(u32::MAX);
            let stats = PlayerStats {
                won: points / 3,
                drawn: points % 3,
                ..Default::default()
            };
            RankEntry {
                rank: i as u32 + 1,
                profile,
                name,
                stats,
            }
        })
        .collect()
}

/// `entries` cut down to the players holding a team, ranked again from 1, each
/// with its team.
fn with_teams(
    entries: Vec<RankEntry>,
    teams: &[(ProfileId, MyClubTeam)],
) -> Vec<(RankEntry, MyClubTeam)> {
    entries
        .into_iter()
        .filter_map(|e| {
            teams
                .iter()
                .find(|(p, _)| *p == e.profile)
                .map(|(_, t)| (e, t.clone()))
        })
        .enumerate()
        .map(|(i, (mut e, t))| {
            e.rank = i as u32 + 1;
            (e, t)
        })
        .collect()
}

fn user_record(entry: &RankEntry, dialect: Dialect) -> KvMessage {
    let mut user = KvMessage::new();
    user.set_num("pid", pid(entry.profile));
    match dialect {
        Dialect::Pes2021 => {
            user.set_record("pname", pname(&entry.name));
        }
        Dialect::Pes2017 => {
            user.set_text("name", &entry.name)
                .set_num("xuid", 0)
                .set_text("xuid_one", "");
        }
    }
    // The favourites and introduction are the player card's to show
    // (`CMD_GET_PLAYERINFO`); a board row sends them empty. `manner` as the
    // pairing record sends it: text, "0".
    user.set_text("division", &division_name(&entry.stats))
        .set_text("favoriteTeam", "")
        .set_text("favoritePlayer", "")
        .set_text("intro", "")
        .set_text("manner", "0")
        .set_record("match_record", match_record(&entry.stats));
    user
}

/// PES 2018 reads a player's `pname` as text, as the member records of its
/// clan replies do (`corpus/pes2018/reference/decoder-types.txt`; OBSERVED on a
/// retail board: the record there showed the owner as `NotImplement`).
fn clan_row(rank: u32, clan: &ClanStanding, dialect: Dialect) -> KvMessage {
    let mut basic = KvMessage::new();
    basic.set_text("clan_name", &clan.name);
    if let Some((owner, name)) = &clan.owner {
        let mut user_id = KvMessage::new();
        user_id.set_num("pid", pid(*owner));
        match dialect {
            Dialect::Pes2021 => user_id.set_record("pname", pname(name)),
            Dialect::Pes2017 => user_id.set_text("pname", name),
        };
        let mut owner_info = KvMessage::new();
        // The member record the clan handler sends for someone not online.
        owner_info
            .set_record("user_id", user_id)
            .set_num("coop_level", 1)
            .set_text("is_follow", NO)
            .set_num("last_login", 0)
            .set_text("current_online_mode", "")
            .set_text("is_join_online_mode", NO);
        basic.set_record("owner_info", owner_info);
    }
    basic
        .set_text("enable_request", if clan.recruiting { YES } else { NO })
        .set_text("clan_comment", &clan.comment)
        .set_text("is_banned", NO);
    let s = &clan.stats;
    let mut stats = KvMessage::new();
    stats
        .set_num("match_count", i64::from(s.played))
        .set_num("win_count", i64::from(s.won))
        .set_num("draw_count", i64::from(s.drawn))
        .set_num("lose_count", i64::from(s.lost))
        .set_num("win_s", i64::from(s.win_streak))
        .set_num("win_s_max", i64::from(s.best_win_streak))
        .set_num("goal", i64::from(s.goals_for))
        .set_num("lost_goal", i64::from(s.goals_against));
    // `division_change_type` is left out: its values are not established.
    let mut row = KvMessage::new();
    row.set_num("rank", i64::from(rank))
        .set_num(
            "rating",
            if s.played > 0 {
                i64::from(s.rating)
            } else {
                CLAN_RATING
            },
        )
        .set_record("basic_settings", basic)
        .set_record("match_stats", stats);
    row
}

/// Answer one board request. `standings` is `None` for a deployment that keeps
/// no records, which gets empty boards.
pub fn answer(
    board: Board,
    fields: &[(String, String)],
    standings: Option<&Arc<dyn Standings>>,
    dialect: Dialect,
    now: i64,
) -> KvMessage {
    let mut reply = KvMessage::new();
    reply
        .set_text("msgid", field(fields, "msgid").unwrap_or(board.command()))
        .set_num(
            "rqid",
            field(fields, "rqid")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
        )
        .set_text("result", "NOERR");
    let target = if board.around() {
        target_pid(fields)
    } else {
        None
    };
    match board {
        Board::Players { .. } | Board::Division { .. } => {
            let division = matches!(board, Board::Division { .. })
                .then(|| field(fields, "division").unwrap_or(""));
            let players = standings.map(|s| s.players(division)).unwrap_or_default();
            let at = target.and_then(|t| players.iter().position(|e| e.profile == t));
            let (from, count) = page(&players, fields, at);
            let rows = players
                .iter()
                .skip(from)
                .take(count)
                .map(|e| player_row(e, dialect))
                .collect();
            reply
                .set_num("date", now)
                .set_list("rank_list", rows)
                .set_num("total_rank_num", players.len() as i64);
        }
        Board::Clans { .. } => {
            let clans = if field(fields, "is_old_season") == Some(YES) {
                Vec::new()
            } else {
                standings.map(|s| s.clans()).unwrap_or_default()
            };
            let at = target.and_then(|t| clans.iter().position(|(_, c)| c.members.contains(&t)));
            let (from, count) = page(&clans, fields, at);
            let rows: Vec<KvMessage> = clans
                .iter()
                .skip(from)
                .take(count)
                .map(|(rank, c)| clan_row(*rank, c, dialect))
                .collect();
            reply
                .set_list("clan_ranking", rows.clone())
                .set_num("clan_ranking_num", rows.len() as i64)
                .set_num("clan_ranking_all_list_num", clans.len() as i64)
                .set_num("date", now);
        }
        Board::MyClub { .. } | Board::Weekly { .. } => {
            let teams = standings.map(|s| s.myclub_teams()).unwrap_or_default();
            let old = field(fields, "is_old_season") == Some(YES);
            // A group board names whose group by `group_search_target_pid`,
            // or by `pid` on `_BYID` (INFERRED from the names; READ that the
            // request carries `is_group_ranking`).
            let group_of = (field(fields, "is_group_ranking") == Some(YES))
                .then(|| {
                    field(fields, "group_search_target_pid")
                        .or_else(|| field(fields, "pid"))
                        .and_then(|v| v.parse::<i64>().ok())
                        .map(|p| ProfileId(p as u32 as i32))
                })
                .flatten();
            let mut group = WeeklyBoard::default();
            let entries = match (board, standings) {
                (_, None) => Vec::new(),
                (Board::Weekly { .. }, Some(s)) => match s.myclub_weekly(
                    if old {
                        week_start(now) - 7 * 86_400
                    } else {
                        week_start(now)
                    },
                    group_of,
                ) {
                    Some(weekly) => {
                        group = weekly;
                        weekly_entries(std::mem::take(&mut group.rows))
                    }
                    None if old => Vec::new(),
                    None => s.since(week_start(now)),
                },
                (_, Some(s)) => s.players(None),
            };
            let ranked = with_teams(entries, &teams);
            let at = target.and_then(|t| ranked.iter().position(|(e, _)| e.profile == t));
            let (from, count) = page(&ranked, fields, at);
            let page = ranked.iter().skip(from).take(count);
            let rows: Vec<KvMessage> = match board {
                Board::Weekly { .. } => page.map(|(e, _)| weekly_row(e)).collect(),
                _ => page.map(|(e, t)| myclub_row(e, t, dialect)).collect(),
            };
            reply
                .set_num("date", now)
                .set_list("rank_list", rows)
                .set_num("total_rank_num", ranked.len() as i64);
            if matches!(board, Board::Weekly { .. }) {
                reply
                    .set_num("group_number", WEEKLY_GROUP)
                    .set_list("reward_list", group.rewards);
                if let Some(division) = &group.division {
                    reply.set_text("division", division);
                }
            }
        }
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(rank: u32, profile: i32, name: &str, won: u32) -> RankEntry {
        RankEntry {
            rank,
            profile: ProfileId(profile),
            name: name.into(),
            stats: PlayerStats {
                played: won,
                won,
                ..Default::default()
            },
        }
    }

    struct Fixed(Vec<RankEntry>, Vec<ClanStanding>);

    impl Standings for Fixed {
        fn players(&self, _division: Option<&str>) -> Vec<RankEntry> {
            self.0.clone()
        }
        fn clans(&self) -> Vec<(u32, ClanStanding)> {
            ClanStanding::rank(self.1.clone())
        }
    }

    fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn source(players: Vec<RankEntry>, clans: Vec<ClanStanding>) -> Arc<dyn Standings> {
        Arc::new(Fixed(players, clans))
    }

    #[test]
    fn a_page_starts_where_asked_and_a_byid_page_holds_the_player() {
        let players: Vec<RankEntry> = (1..=7).map(|i| entry(i, i as i32, "p", 10 - i)).collect();
        let s = source(players, Vec::new());
        let reply = answer(
            Board::Players { around: false },
            &fields(&[("start_index", "2"), ("view_num", "3")]),
            Some(&s),
            Dialect::Pes2021,
            5,
        );
        let ranks: Vec<i64> = reply
            .list("rank_list")
            .unwrap()
            .iter()
            .map(|r| r.num("rank").unwrap())
            .collect();
        assert_eq!(ranks, [3, 4, 5]);
        assert_eq!(reply.num("total_rank_num"), Some(7));
        let reply = answer(
            Board::Players { around: true },
            &fields(&[("pid", "7"), ("view_num", "3")]),
            Some(&s),
            Dialect::Pes2021,
            5,
        );
        let ranks: Vec<i64> = reply
            .list("rank_list")
            .unwrap()
            .iter()
            .map(|r| r.num("rank").unwrap())
            .collect();
        assert_eq!(ranks, [7]);
    }

    #[test]
    fn a_ranking_row_and_an_around_request_use_the_unsigned_pid() {
        let high = 2_400_500_286u32;
        let s = source(vec![entry(1, high as i32, "Hi", 2)], Vec::new());
        let reply = answer(
            Board::Players { around: true },
            &fields(&[("pid", "2400500286"), ("view_num", "3")]),
            Some(&s),
            Dialect::Pes2021,
            0,
        );
        let rows = reply.list("rank_list").unwrap();
        assert_eq!(rows.len(), 1, "the request named the player");
        assert_eq!(
            rows[0].record("user").unwrap().num("pid"),
            Some(i64::from(high))
        );
    }

    #[test]
    fn the_two_titles_name_a_player_differently() {
        let s = source(vec![entry(1, 5, "Ana", 2)], Vec::new());
        let row = |d| {
            answer(Board::Players { around: false }, &[], Some(&s), d, 0)
                .list("rank_list")
                .unwrap()[0]
                .clone()
        };
        let user21 = row(Dialect::Pes2021).record("user").unwrap().clone();
        assert_eq!(
            user21.record("pname").and_then(|p| p.text("name")),
            Some("Ana")
        );
        let user17 = row(Dialect::Pes2017).record("user").unwrap().clone();
        assert_eq!(user17.text("name"), Some("Ana"));
        assert!(user17.record("pname").is_none());
        assert_eq!(
            user17
                .record("match_record")
                .and_then(|m| m.num("win_count")),
            Some(2)
        );
    }

    #[test]
    fn clans_rank_by_their_members_records_added_up() {
        let clan = |name: &str, won: u32, members: &[i32]| {
            let mut c = ClanStanding {
                name: name.into(),
                members: members.iter().map(|m| ProfileId(*m)).collect(),
                ..Default::default()
            };
            c.add(&PlayerStats {
                played: won,
                won,
                ..Default::default()
            });
            c
        };
        let s = source(
            Vec::new(),
            vec![
                clan("Low", 1, &[1]),
                clan("High", 3, &[2, 3]),
                clan("Idle", 0, &[4]),
            ],
        );
        let reply = answer(
            Board::Clans { around: true },
            &fields(&[("pid", "3")]),
            Some(&s),
            Dialect::Pes2021,
            0,
        );
        let rows = reply.list("clan_ranking").unwrap();
        let names: Vec<&str> = rows
            .iter()
            .map(|r| {
                r.record("basic_settings")
                    .unwrap()
                    .text("clan_name")
                    .unwrap()
            })
            .collect();
        assert_eq!(names, ["High", "Low"], "a clan with no match is not ranked");
        assert_eq!(rows[0].num("rank"), Some(1));
        assert_eq!(reply.num("clan_ranking_all_list_num"), Some(2));
    }

    #[test]
    fn a_clan_row_shows_the_best_members_rating_once_anyone_has_played() {
        let mut clan = ClanStanding {
            name: "House".into(),
            ..Default::default()
        };
        assert_eq!(clan_row(1, &clan, Dialect::Pes2021).num("rating"), Some(0));
        let mut member = PlayerStats {
            played: 2,
            won: 2,
            ..Default::default()
        };
        member.rating = 540;
        clan.add(&member);
        assert_eq!(
            clan_row(1, &clan, Dialect::Pes2021).num("rating"),
            Some(i64::from(clan.stats.rating))
        );
        assert!(clan.stats.rating > 0);
    }

    #[test]
    fn a_clan_owner_is_named_as_text_for_pes2018_and_as_a_record_otherwise() {
        let clan = ClanStanding {
            name: "House".into(),
            owner: Some((ProfileId(5), "Ana".into())),
            ..Default::default()
        };
        let owner = |dialect| {
            let row = clan_row(1, &clan, dialect);
            row.record("basic_settings")
                .and_then(|b| b.record("owner_info"))
                .and_then(|o| o.record("user_id"))
                .cloned()
                .unwrap()
        };
        assert_eq!(owner(Dialect::Pes2017).text("pname"), Some("Ana"));
        assert!(owner(Dialect::Pes2021).record("pname").is_some());
    }

    struct WithTeams(Vec<RankEntry>, Vec<RankEntry>, Vec<(ProfileId, MyClubTeam)>);

    impl Standings for WithTeams {
        fn players(&self, _: Option<&str>) -> Vec<RankEntry> {
            self.0.clone()
        }
        fn clans(&self) -> Vec<(u32, ClanStanding)> {
            Vec::new()
        }
        fn myclub_teams(&self) -> Vec<(ProfileId, MyClubTeam)> {
            self.2.clone()
        }
        fn since(&self, _: i64) -> Vec<RankEntry> {
            self.1.clone()
        }
    }

    struct Weekly(Vec<(ProfileId, MyClubTeam)>);

    impl Standings for Weekly {
        fn players(&self, _: Option<&str>) -> Vec<RankEntry> {
            Vec::new()
        }
        fn clans(&self) -> Vec<(u32, ClanStanding)> {
            Vec::new()
        }
        fn myclub_teams(&self) -> Vec<(ProfileId, MyClubTeam)> {
            self.0.clone()
        }
        fn myclub_weekly(&self, _: i64, group_of: Option<ProfileId>) -> Option<WeeklyBoard> {
            let rows = vec![
                (ProfileId(1), "Ana".into(), 4),
                (ProfileId(2), "Ben".into(), 10),
                (ProfileId(3), "Cy".into(), 7),
            ];
            let mut reward = KvMessage::new();
            reward.set_num("rank", 1);
            Some(match group_of {
                None => WeeklyBoard {
                    rows,
                    ..Default::default()
                },
                Some(_) => WeeklyBoard {
                    rows: rows[1..].to_vec(),
                    division: Some("D11".into()),
                    rewards: vec![reward],
                },
            })
        }
    }

    /// With the economy, the weekly board ranks its weekly points, still only
    /// for players holding a team.
    #[test]
    fn the_weekly_board_ranks_the_economys_weekly_points() {
        let teams = vec![
            (ProfileId(1), team(100, "Ana FC")),
            (ProfileId(2), team(101, "Ben FC")),
        ];
        let s: Arc<dyn Standings> = Arc::new(Weekly(teams));
        let reply = answer(
            Board::Weekly { around: false },
            &[],
            Some(&s),
            Dialect::Pes2021,
            9,
        );
        let rows = reply.list("rank_list").unwrap();
        let points: Vec<(Option<i64>, Option<i64>, Option<i64>)> = rows
            .iter()
            .map(|r| (r.num("pid"), r.num("rank"), r.num("max_weekly_point")))
            .collect();
        assert_eq!(
            points,
            [(Some(2), Some(1), Some(10)), (Some(1), Some(2), Some(4))]
        );
        assert!(
            reply.text("division").is_none(),
            "the overall board names no division"
        );

        let asked = fields(&[
            ("is_group_ranking", "YES"),
            ("group_search_target_pid", "2"),
        ]);
        let group = answer(
            Board::Weekly { around: false },
            &asked,
            Some(&s),
            Dialect::Pes2021,
            9,
        );
        assert_eq!(group.text("division"), Some("D11"));
        assert_eq!(group.list("reward_list").map(<[_]>::len), Some(1));
        assert_eq!(
            group.list("rank_list").map(<[_]>::len),
            Some(1),
            "Ben alone holds a team in the group"
        );
    }

    fn team(id: i64, name: &str) -> MyClubTeam {
        MyClubTeam {
            id,
            name: name.into(),
        }
    }

    /// Only players with a team are on the myClub board, ranked among
    /// themselves, each row carrying its team where the player board carries
    /// points.
    #[test]
    fn the_myclub_board_ranks_the_players_holding_a_team() {
        let players = vec![
            entry(1, 1, "Ana", 5),
            entry(2, 2, "Ben", 4),
            entry(3, 3, "Cy", 3),
        ];
        let teams = vec![
            (ProfileId(3), team(101, "Cy FC")),
            (ProfileId(1), team(100, "Ana FC")),
        ];
        let s: Arc<dyn Standings> = Arc::new(WithTeams(players, Vec::new(), teams));
        let reply = answer(
            Board::MyClub { around: false },
            &[],
            Some(&s),
            Dialect::Pes2021,
            9,
        );
        assert_eq!(reply.num("total_rank_num"), Some(2));
        let rows = reply.list("rank_list").unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r.text("team_name").unwrap()).collect();
        assert_eq!(names, ["Ana FC", "Cy FC"]);
        assert_eq!(rows[1].num("rank"), Some(2));
        assert_eq!(rows[1].num("team_id"), Some(101));
        assert!(rows[1].num("point").is_none());
        let user = rows[1].record("user").unwrap();
        assert_eq!(user.num("pid"), Some(3));
        assert_eq!(
            user.record("pname").and_then(|p| p.text("name")),
            Some("Cy")
        );
        // PES 2017 names its player as its own player board does.
        let reply = answer(
            Board::MyClub { around: true },
            &fields(&[("pid", "3")]),
            Some(&s),
            Dialect::Pes2017,
            9,
        );
        let row = &reply.list("rank_list").unwrap()[1];
        assert_eq!(row.record("user").and_then(|u| u.text("name")), Some("Cy"));
        assert_eq!(reply.text("msgid"), Some("CMD_GET_MYCLUB_RANKING_BYID"));
    }

    /// The weekly board ranks this week's matches, flat rows, one group and no
    /// rewards; without the economy last season's board is empty.
    #[test]
    fn the_weekly_board_counts_this_weeks_points() {
        let week = vec![entry(1, 2, "Ben", 2), entry(2, 1, "Ana", 1)];
        let teams = vec![
            (ProfileId(1), team(100, "Ana FC")),
            (ProfileId(2), team(7, "Ben FC")),
        ];
        let s: Arc<dyn Standings> = Arc::new(WithTeams(Vec::new(), week, teams));
        let reply = answer(
            Board::Weekly { around: false },
            &[],
            Some(&s),
            Dialect::Pes2021,
            9,
        );
        let rows = reply.list("rank_list").unwrap();
        assert_eq!(rows[0].num("pid"), Some(2));
        assert_eq!(rows[0].num("max_weekly_point"), Some(6));
        assert_eq!(
            rows[0].record("pname").and_then(|p| p.text("name")),
            Some("Ben")
        );
        assert_eq!(rows[1].num("rank"), Some(2));
        assert_eq!(reply.num("group_number"), Some(WEEKLY_GROUP));
        assert_eq!(reply.list("reward_list").map(<[_]>::len), Some(0));
        let old = answer(
            Board::Weekly { around: true },
            &fields(&[("is_old_season", "YES")]),
            Some(&s),
            Dialect::Pes2021,
            9,
        );
        assert_eq!(old.num("total_rank_num"), Some(0));
    }

    #[test]
    fn a_week_starts_on_monday_utc() {
        // 2026-10-02 12:00 UTC, a Friday; that Monday is 2026-09-28.
        assert_eq!(week_start(1_790_942_400), 1_790_553_600);
        assert_eq!(week_start(1_790_553_600), 1_790_553_600);
    }

    #[test]
    fn with_no_records_every_board_is_empty() {
        for board in [
            Board::Players { around: false },
            Board::Division { around: true },
            Board::MyClub { around: false },
            Board::Weekly { around: true },
        ] {
            let reply = answer(board, &[], None, Dialect::Pes2017, 0);
            assert_eq!(reply.text("result"), Some("NOERR"));
            assert_eq!(reply.num("total_rank_num"), Some(0));
            assert_eq!(reply.list("rank_list").map(|l| l.len()), Some(0));
        }
    }
}
