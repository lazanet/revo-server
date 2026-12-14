//! A competition as the World keeps it, and the views of it the World answers
//! with. How one is run is in `crate::world::competitions`.
//!
//! A competition has `capacity` places, a power of two, and two stages. The
//! qualifying round comes first: entrants play [`QUALIFYING_MATCHES`] matches
//! each against other entrants and are ranked by points. The best
//! [`CompetitionRecord::playoff_places`] go on to the playoff, a knockout
//! bracket: round one pairs them by seed, best against worst; each later round
//! pairs the winners of neighbouring ties. The record below is the whole
//! state, which is what makes it storable as one row and restorable as one
//! value.
//!
//! A competition belongs to one title. Titles cannot play each other, so each
//! title has its own copy of every cup it offers: two titles' "Two-Player Cup"
//! are two records with the same `compe` and different `title`, with their own
//! entrants, tables and brackets. CHOSEN; no client says how Konami scoped
//! them, but a cup nobody of another title can finish must not be shown to
//! that title as full.

use serde::{Deserialize, Serialize};

use pes_proto::Title;

use crate::ids::ProfileId;
use crate::model::{PeerAddresses, PERIODS};

/// The most places a competition has. CHOSEN: PES 2013's bracket view holds
/// sixteen players (`player_list_num` at most 16, `0x5bf5f0`).
pub const MAX_CAPACITY: u8 = 16;

/// Finished competitions kept for their views. CHOSEN: one fewer than the
/// 80 a PES 2013 titleholder list holds (`0x5ba080` refuses 80 or more).
pub const FINISHED_KEPT: usize = 79;

/// Qualifying matches each entrant plays. CHOSEN: PES 2013's own entry
/// dialog says qualifying is decided "over 3 matches" (observed on a retail
/// client), and nothing the client sends or reads carries the number.
pub const QUALIFYING_MATCHES: u8 = 3;

/// How long a competition whose qualifying has stopped moving waits before
/// the World closes it, in seconds. CHOSEN: six hours, long enough for a
/// player to come back the same evening, short enough that a cup held up by
/// a player who never returns frees its places by the next day. A drawn match
/// needs no rule of its own for this (it is a draw in the table, one point
/// each); what stalls a cup is an entrant who stops playing.
pub const QUALIFYING_IDLE_SECS: i64 = 6 * 3600;

/// Points for a qualifying win and draw. CHOSEN: the usual league values;
/// the client only displays the `point` it is sent.
pub const WIN_POINTS: u32 = 3;
pub const DRAW_POINTS: u32 = 1;

/// The quick-match mode a title asks for when its search is a qualifying
/// match (PES 2013 sends `type="COMPE"`, observed). The World narrows it to
/// one competition by adding the competition's id, so a qualifying search
/// only ever pairs entrants of the same competition. The value is CHOSEN, out
/// of the range any title's own mode numbers use.
pub const QUALIFYING_SEARCH: u32 = 0x4350_0000;

/// The competition a qualifying search mode names, if it names one.
pub fn qualifying_compe(mode: u32) -> Option<u32> {
    (mode & 0xffff_0000 == QUALIFYING_SEARCH && mode != QUALIFYING_SEARCH).then_some(mode & 0xffff)
}

/// The team an entrant plays with.
///
/// `members` is the title's own description of the squad, one entry per
/// player, kept as the client sent it and handed back unread: the World has
/// no use for it beyond answering whoever asks for the team.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitionTeam {
    pub id: u16,
    pub name: String,
    pub members: Vec<String>,
}

/// One place in a competition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entrant {
    pub profile: ProfileId,
    /// The player's name when they entered, for views while they are away.
    pub name: String,
    pub team: Option<CompetitionTeam>,
    /// Knocked out.
    pub out: bool,
    /// Left the competition while it was being played; every tie still owed
    /// is given to the other side.
    pub withdrawn: bool,
}

/// One match of a round.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tie {
    pub home: ProfileId,
    pub away: ProfileId,
    pub winner: Option<ProfileId>,
    /// Goals per period, as the room counted them: both halves, both halves
    /// of extra time, penalties. All zero for a tie nobody played.
    pub home_goals: [u8; PERIODS],
    pub away_goals: [u8; PERIODS],
    /// Decided without a winner on the pitch.
    pub draw: bool,
    /// Decided on penalties.
    pub pk: bool,
}

impl Tie {
    pub fn new(home: ProfileId, away: ProfileId) -> Self {
        Self {
            home,
            away,
            winner: None,
            home_goals: [0; PERIODS],
            away_goals: [0; PERIODS],
            draw: false,
            pk: false,
        }
    }

    pub fn has(&self, profile: ProfileId) -> bool {
        self.home == profile || self.away == profile
    }

    pub fn opponent(&self, profile: ProfileId) -> ProfileId {
        if self.home == profile {
            self.away
        } else {
            self.home
        }
    }
}

/// One qualifying match, as it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QualifyingMatch {
    pub home: ProfileId,
    pub away: ProfileId,
    pub home_goals: u32,
    pub away_goals: u32,
    /// `None` for a draw. Kept apart from the goals because a match given up
    /// or forfeited has a winner the score does not show.
    pub winner: Option<ProfileId>,
}

/// One entrant's line of the qualifying table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualifyingRow {
    /// From 1.
    pub rank: u32,
    pub profile: ProfileId,
    pub name: String,
    pub team: Option<CompetitionTeam>,
    pub played: u32,
    pub won: u32,
    pub drawn: u32,
    pub lost: u32,
    pub goals_for: u32,
    pub goals_against: u32,
    pub points: u32,
    /// In the playoff: one of its places once it is drawn, and inside the
    /// places on the table until then.
    pub qualifies: bool,
}

/// Everything a competition is, as storage keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetitionRecord {
    pub compe: u32,
    /// The title this competition is played on, as `Title::as_str` spells
    /// it. Empty for a record stored before competitions were per title;
    /// storage attributes those when it loads them (see `title`).
    #[serde(default)]
    pub title: String,
    pub capacity: u8,
    /// In entry order.
    pub entrants: Vec<Entrant>,
    /// Every playoff round started so far, each in bracket order. Empty
    /// while entries are taken and qualifying is played.
    pub rounds: Vec<Vec<Tie>>,
    /// Every qualifying match played, in the order they ended.
    #[serde(default)]
    pub qualifying: Vec<QualifyingMatch>,
    /// The playoff's players in bracket order, drawn when qualifying ends.
    /// Empty before; a record stored before qualifying existed has none and
    /// plays its bracket in entry order.
    #[serde(default)]
    pub playoff: Vec<ProfileId>,
    /// When the competition last changed while qualifying was open: an entry,
    /// a team, a qualifying match. Unix seconds on the World's clock; 0 for a
    /// record stored before it existed, which the World stamps at its next
    /// tick. See [`QUALIFYING_IDLE_SECS`].
    #[serde(default)]
    pub active_at: i64,
    /// Places survive a disconnect. See `Command::EnterCompetition`.
    #[serde(default)]
    pub keep_places: bool,
    /// When a league competition ends. See `Command::EnterCompetition`.
    #[serde(default)]
    pub ends_at: Option<i64>,
    /// The competition is over: a champion was decided or its end time
    /// passed. Storage files a finished record apart from the running ones.
    #[serde(default)]
    pub finished: bool,
    /// Per-slot and per-player tallies of the agreed match reports. See
    /// `crate::competition_reports`.
    #[serde(default)]
    pub tallies: crate::competition_reports::Tallies,
    /// The reports of each match, newest last, whatever the verdict: a
    /// disputed or rejected record is kept with its reason and counts for
    /// nothing.
    #[serde(default)]
    pub reports: Vec<crate::competition_reports::MatchReports>,
    /// Reports refused outside any match, newest last.
    #[serde(default)]
    pub rejections: Vec<crate::competition_reports::Rejection>,
}

impl CompetitionRecord {
    /// A competition nobody has entered yet. The capacity is rounded up to a
    /// power of two between 2 and [`MAX_CAPACITY`], the only sizes a bracket
    /// comes out even at.
    pub fn new(compe: u32, capacity: u8) -> Self {
        let capacity = capacity.clamp(2, MAX_CAPACITY).next_power_of_two();
        Self {
            compe,
            title: String::new(),
            capacity,
            entrants: Vec::new(),
            rounds: Vec::new(),
            qualifying: Vec::new(),
            playoff: Vec::new(),
            active_at: 0,
            keep_places: false,
            ends_at: None,
            finished: false,
            tallies: Default::default(),
            reports: Vec::new(),
            rejections: Vec::new(),
        }
    }

    /// The record played on `title`.
    pub fn for_title(mut self, title: Title) -> Self {
        self.title = title.as_str().to_string();
        self
    }

    /// The title this competition belongs to, if it has one.
    pub fn title(&self) -> Option<Title> {
        Title::from_str(&self.title)
    }

    /// The playoff round being played, from 1; 0 while entries are taken and
    /// qualifying is played.
    pub fn round(&self) -> u8 {
        self.rounds.len() as u8
    }

    /// How many places the playoff has. CHOSEN: half the field, and never
    /// fewer than two, so a two-player competition sends both to a final.
    /// Always a power of two, since the capacity is.
    pub fn playoff_places(&self) -> usize {
        (usize::from(self.capacity) / 2).max(2)
    }

    /// The playoff's players in bracket order: the drawn playoff, or the
    /// entrants in entry order for a record from before qualifying.
    pub fn bracket(&self) -> Vec<ProfileId> {
        if self.playoff.is_empty() {
            self.entrants.iter().map(|e| e.profile).collect()
        } else {
            self.playoff.clone()
        }
    }

    /// How many rounds the playoff takes.
    pub fn rounds_total(&self) -> u8 {
        let size = if self.playoff.is_empty() {
            usize::from(self.capacity)
        } else {
            self.playoff.len()
        };
        size.max(2).next_power_of_two().trailing_zeros() as u8
    }

    /// Whether qualifying matches are being played: nothing drawn yet.
    pub fn qualifying_open(&self) -> bool {
        self.rounds.is_empty() && self.playoff.is_empty()
    }

    /// Qualifying matches `profile` has played.
    pub fn qualifying_played(&self, profile: ProfileId) -> u32 {
        self.qualifying
            .iter()
            .filter(|m| m.home == profile || m.away == profile)
            .count() as u32
    }

    /// Whether `profile` may still search for a qualifying match: entered
    /// with a team, and short of [`QUALIFYING_MATCHES`].
    pub fn may_qualify(&self, profile: ProfileId) -> bool {
        self.qualifying_open()
            && self
                .entrant(profile)
                .is_some_and(|e| e.team.is_some() && !e.withdrawn)
            && self.qualifying_played(profile) < u32::from(QUALIFYING_MATCHES)
    }

    /// Whether qualifying is over: every place taken, every entrant with a
    /// team, and at most one entrant still owed matches, since one alone has
    /// nobody left to play. CHOSEN: there is no deadline; a player who stays
    /// away holds the others up, as a seam for a schedule to fill.
    pub fn qualifying_over(&self) -> bool {
        self.qualifying_open()
            && self.is_full()
            && self.entrants.iter().all(|e| e.team.is_some())
            && self
                .entrants
                .iter()
                .filter(|e| self.qualifying_played(e.profile) < u32::from(QUALIFYING_MATCHES))
                .count()
                <= 1
    }

    /// The qualifying table, best first: every entrant who has named a team,
    /// since one who has not cannot play. CHOSEN order: points, goal
    /// difference, goals scored, then entry order.
    pub fn qualifying_table(&self) -> Vec<QualifyingRow> {
        let mut rows: Vec<(usize, QualifyingRow)> = self
            .entrants
            .iter()
            .enumerate()
            .filter(|(_, e)| e.team.is_some())
            .map(|(i, e)| {
                let mut row = QualifyingRow {
                    rank: 0,
                    profile: e.profile,
                    name: e.name.clone(),
                    team: e.team.clone(),
                    played: 0,
                    won: 0,
                    drawn: 0,
                    lost: 0,
                    goals_for: 0,
                    goals_against: 0,
                    points: 0,
                    qualifies: false,
                };
                for m in self
                    .qualifying
                    .iter()
                    .filter(|m| m.home == e.profile || m.away == e.profile)
                {
                    let (scored, conceded) = if m.home == e.profile {
                        (m.home_goals, m.away_goals)
                    } else {
                        (m.away_goals, m.home_goals)
                    };
                    row.played += 1;
                    row.goals_for += scored;
                    row.goals_against += conceded;
                    match m.winner {
                        None => row.drawn += 1,
                        Some(w) if w == e.profile => row.won += 1,
                        Some(_) => row.lost += 1,
                    }
                }
                row.points = row.won * WIN_POINTS + row.drawn * DRAW_POINTS;
                (i, row)
            })
            .collect();
        rows.sort_by(|(ia, a), (ib, b)| {
            let diff = |r: &QualifyingRow| i64::from(r.goals_for) - i64::from(r.goals_against);
            b.points
                .cmp(&a.points)
                .then(diff(b).cmp(&diff(a)))
                .then(b.goals_for.cmp(&a.goals_for))
                .then(ia.cmp(ib))
        });
        let places = self.playoff_places();
        rows.into_iter()
            .enumerate()
            .map(|(i, (_, mut row))| {
                row.rank = i as u32 + 1;
                row.qualifies = if self.playoff.is_empty() {
                    i < places
                } else {
                    self.playoff.contains(&row.profile)
                };
                row
            })
            .collect()
    }

    pub fn is_full(&self) -> bool {
        self.entrants.len() >= self.capacity as usize
    }

    pub fn entrant(&self, profile: ProfileId) -> Option<&Entrant> {
        self.entrants.iter().find(|e| e.profile == profile)
    }

    pub fn entrant_mut(&mut self, profile: ProfileId) -> Option<&mut Entrant> {
        self.entrants.iter_mut().find(|e| e.profile == profile)
    }

    /// The current round's ties.
    pub fn current(&self) -> &[Tie] {
        self.rounds.last().map(Vec::as_slice).unwrap_or_default()
    }

    /// The tie `profile` still has to play this round, by index.
    pub fn open_tie(&self, profile: ProfileId) -> Option<usize> {
        self.current()
            .iter()
            .position(|t| t.winner.is_none() && t.has(profile))
    }

    /// Who won the last round, if every tie of it is decided and it was the
    /// final.
    pub fn champion(&self) -> Option<ProfileId> {
        let last = self.rounds.last()?;
        (self.round() == self.rounds_total() && last.len() == 1).then_some(last[0].winner?)
    }
}

/// How many competitions a player has taken part in, for the record screens
/// of PES 2011 and 2012 (`compe_list` of `CMD_GET_PLAYERINFO`).
///
/// CHOSEN throughout, since the client only displays the three numbers:
/// - `entered`: competitions the player holds a place in that were not
///   withdrawn from, running or finished.
/// - `won`: finished competitions the player is the champion of, or, for a
///   league that ended by its clock, the leader of its table.
/// - `knockout`: competitions whose playoff was drawn with the player in it.
///   Reaching the playoff counts, whatever happened in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompetitionCounts {
    pub entered: u32,
    pub won: u32,
    pub knockout: u32,
}

/// `profile`'s counts over `records`, those of `title` only (titles cannot
/// play each other, so a PES 2012 player's record never includes PES 2011's).
/// The caller passes the finished competitions it keeps and the running ones;
/// a running record is skipped when it is already marked finished, so a
/// record in both lists is counted once.
pub fn counts_of<'a>(
    records: impl IntoIterator<Item = &'a CompetitionRecord>,
    title: Title,
    profile: ProfileId,
) -> CompetitionCounts {
    let mut c = CompetitionCounts::default();
    for r in records {
        if r.title != title.as_str() {
            continue;
        }
        let Some(entrant) = r.entrant(profile) else {
            continue;
        };
        if entrant.withdrawn {
            continue;
        }
        c.entered += 1;
        if !r.rounds.is_empty() && r.bracket().contains(&profile) {
            c.knockout += 1;
        }
        if r.finished {
            let champion = r.champion().or_else(|| {
                if r.rounds.is_empty() && r.ends_at.is_some() {
                    r.qualifying_table().first().map(|row| row.profile)
                } else {
                    None
                }
            });
            if champion == Some(profile) {
                c.won += 1;
            }
        }
    }
    c
}

/// The key storage files a competition under. The same cup of two titles is
/// two rows, so the title is part of it: a stable hash of the title's name in
/// the high half, the cup id in the low half. A record with no title keeps the
/// bare cup id it was stored under before competitions were per title, which
/// no hashed key can equal because the hash is never zero.
pub fn storage_key(title: Option<Title>, compe: u32) -> i64 {
    let Some(title) = title else {
        return i64::from(compe);
    };
    let mut hash: u32 = 0x811c_9dc5;
    for b in title.as_str().bytes() {
        hash = (hash ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    let hash = i64::from((hash & 0x7fff_ffff) | 1);
    (hash << 32) | i64::from(compe)
}

/// Players ranked best first, in the bracket order that pairs the best
/// against the worst and keeps the top two seeds apart until the final:
/// eight seeds play 1-8, 4-5, 2-7, 3-6. CHOSEN, the usual draw. `ranked`'s
/// length is a power of two.
pub fn seeded(ranked: &[ProfileId]) -> Vec<ProfileId> {
    let mut order: Vec<usize> = vec![1];
    while order.len() < ranked.len() {
        let size = order.len() * 2;
        order = order.iter().flat_map(|&s| [s, size + 1 - s]).collect();
    }
    order
        .into_iter()
        .filter_map(|s| ranked.get(s - 1).copied())
        .collect()
}

/// What a competition command asks to see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompetitionQuery {
    /// How these competitions stand, for a list of them.
    Standings(Vec<u32>),
    /// How one competition stands, for its details.
    Info(u32),
    /// The asker's competition, every round of it.
    Bracket,
    /// The current round of the asker's competition, with what each player
    /// needs to reach the other.
    CurrentRound,
    /// Which competition the asker has entered.
    MyEntry,
    /// The team a player has entered with; profile 0 is the asker.
    Team(ProfileId),
    /// The qualifying table of a competition (0: the asker's), `count` lines
    /// from `start` (from 1; 0 for the top), or from `profile`'s own line
    /// when one is named.
    Qualifying {
        compe: u32,
        start: u32,
        count: u32,
        profile: Option<ProfileId>,
    },
    /// A competition's whole record, for one of the title's views of it: the
    /// one named (0: the asker's), running or finished, or for
    /// [`CompetitionView::Titleholders`] every finished one.
    Records { compe: u32, view: CompetitionView },
}

/// Which view of a competition's record a [`CompetitionQuery::Records`] is
/// for. The World answers each the same way; the title renders it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompetitionView {
    /// The asker's own qualifying matches.
    MyResults,
    /// How the playoff went, and how far the asker got.
    PlayoffResults,
    /// The champion.
    Commendation,
    /// How many entrants chose each team.
    TeamRanking,
    /// The current round's ties.
    MatchList,
    /// Every finished competition's champion.
    Titleholders,
}

/// What an operator can do to a stuck competition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompetitionAdmin {
    /// End qualifying now with the table as it stands and start the playoff.
    /// Does nothing when the table cannot fill the playoff.
    CloseQualifying,
    /// Cancel the competition: every entrant is told it is over and the
    /// cup opens again for entries.
    Reset,
    /// Count a disputed or rejected match report record (by its number).
    AcceptReport(u32),
    /// Take a match report record out of the counts.
    VoidReport(u32),
}

/// How a competition stands, for a listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Standing {
    pub compe: u32,
    pub entrants: usize,
    /// As [`CompetitionRecord::round`]; 0 for one nobody has entered.
    pub round: u8,
}

/// One player of a tie in the current round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompetitionSide {
    pub profile: ProfileId,
    pub name: String,
    pub team: Option<CompetitionTeam>,
    /// Empty while the player is not connected.
    pub addresses: PeerAddresses,
}

/// A tie of the current round, both players described.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompetitionPairing {
    pub home: CompetitionSide,
    pub away: CompetitionSide,
    pub winner: Option<ProfileId>,
}

/// The answer to a [`CompetitionQuery`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompetitionAnswer {
    Standings(Vec<Standing>),
    Info(Standing),
    Bracket(CompetitionRecord),
    CurrentRound {
        compe: u32,
        round: u8,
        rounds_total: u8,
        pairings: Vec<CompetitionPairing>,
    },
    MyEntry(Option<u32>),
    Team {
        /// The competition the profile is entered in.
        compe: u32,
        profile: ProfileId,
        name: String,
        team: Option<CompetitionTeam>,
    },
    /// Some lines of a qualifying table; `total` is how many it has.
    Qualifying {
        compe: u32,
        total: usize,
        rows: Vec<QualifyingRow>,
    },
    /// The records a [`CompetitionQuery::Records`] names, newest first; empty
    /// when there is none. `asker` is the player who asked, if one is
    /// selected.
    Records {
        view: CompetitionView,
        asker: Option<ProfileId>,
        records: Vec<CompetitionRecord>,
    },
}

/// Which competition command a refusal answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompetitionOp {
    Enter,
    Leave,
    SetTeam,
    Bracket,
    CurrentRound,
    Team,
    Qualifying,
}

/// Why a competition command was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompetitionRefusal {
    /// No player selected on this connection.
    NoProfile,
    /// Every place is taken, or it has started.
    Full,
    /// Already entered in a different competition.
    InAnother,
    /// Not entered in any competition.
    NotEntered,
    /// Entered, but no round has started.
    NotStarted,
}

/// How a competition stands, told to its entrants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompetitionUpdate {
    /// Answers entering; `select_team` while the player has no team yet.
    Entered { compe: u32, select_team: bool },
    /// Answers leaving.
    Left,
    /// Answers naming a team.
    TeamSet,
    Refused {
        op: CompetitionOp,
        reason: CompetitionRefusal,
    },
    /// How many have entered. Answers a watch and is pushed to every entrant
    /// when it changes.
    PlayerCount { compe: u32, count: usize },
    /// Answers a [`CompetitionQuery`].
    Answer(Box<CompetitionAnswer>),
    /// The player's tie in `round` is ready to be played.
    RoundStarting { compe: u32, round: u8 },
    /// A tie is decided, told to both its players.
    MatchEnded {
        compe: u32,
        winner: ProfileId,
        draw: bool,
        pk: bool,
    },
    /// Qualifying is over: the player is in the playoff, or out.
    QualifyingEnded { compe: u32, qualified: bool },
    /// The competition is over for this player: knocked out, or champion.
    Ended { compe: u32, won: bool },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entrant(id: i32) -> Entrant {
        Entrant {
            profile: ProfileId(id),
            name: format!("p{id}"),
            team: None,
            out: false,
            withdrawn: false,
        }
    }

    /// A two-player cup of `title` played to a final that `winner` won.
    fn finished_final(title: Title, winner: i32) -> CompetitionRecord {
        let mut r = CompetitionRecord::new(1, 2).for_title(title);
        r.entrants = vec![entrant(1), entrant(2)];
        r.playoff = vec![ProfileId(1), ProfileId(2)];
        let mut tie = Tie::new(ProfileId(1), ProfileId(2));
        tie.winner = Some(ProfileId(winner));
        r.rounds = vec![vec![tie]];
        r.finished = true;
        r
    }

    #[test]
    fn a_lost_final_is_entered_and_knockout_and_not_won() {
        let r = finished_final(Title::Pes2012, 2);
        let loser = counts_of([&r], Title::Pes2012, ProfileId(1));
        assert_eq!(
            loser,
            CompetitionCounts {
                entered: 1,
                won: 0,
                knockout: 1
            }
        );
        let winner = counts_of([&r], Title::Pes2012, ProfileId(2));
        assert_eq!(
            winner,
            CompetitionCounts {
                entered: 1,
                won: 1,
                knockout: 1
            }
        );
    }

    #[test]
    fn another_title_s_competition_does_not_count() {
        let r = finished_final(Title::Pes2011, 1);
        assert_eq!(
            counts_of([&r], Title::Pes2012, ProfileId(1)),
            CompetitionCounts::default()
        );
    }

    #[test]
    fn a_running_cup_counts_as_entered_until_its_playoff_is_drawn() {
        let mut r = CompetitionRecord::new(2, 4).for_title(Title::Pes2012);
        r.entrants = vec![entrant(1), entrant(2)];
        assert_eq!(
            counts_of([&r], Title::Pes2012, ProfileId(1)),
            CompetitionCounts {
                entered: 1,
                won: 0,
                knockout: 0
            }
        );
        r.playoff = vec![ProfileId(1), ProfileId(2)];
        r.rounds = vec![vec![Tie::new(ProfileId(1), ProfileId(2))]];
        assert_eq!(counts_of([&r], Title::Pes2012, ProfileId(1)).knockout, 1);
        assert_eq!(counts_of([&r], Title::Pes2012, ProfileId(1)).won, 0);
    }

    #[test]
    fn a_withdrawn_entrant_and_a_stranger_count_nothing() {
        let mut r = finished_final(Title::Pes2012, 1);
        r.entrants[1].withdrawn = true;
        assert_eq!(
            counts_of([&r], Title::Pes2012, ProfileId(2)),
            CompetitionCounts::default()
        );
        assert_eq!(
            counts_of([&r], Title::Pes2012, ProfileId(9)),
            CompetitionCounts::default()
        );
    }
}
