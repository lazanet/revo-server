//! Competitions: players enter one, play a qualifying round of quick matches
//! against other entrants, and the best of the table play a knockout playoff
//! round by round, each tie in a room of its own. The record itself is
//! `crate::competition`.
//!
//! What a title offers (names, sizes, schedules) is the title's: a client
//! names a competition by its id and the command that enters it carries the
//! size, so the World keeps only what is being played. A competition is
//! created by its first entry, stored whole on every change
//! ([`Event::CompetitionSaved`]), and forgotten once it has a champion,
//! except in memory: the last [`FINISHED_KEPT`] finished ones are kept for
//! the views of a finished competition (its champion, how far each player
//! got), which a title asks for after the final. CHOSEN; a restart forgets
//! them, as a seam for storage to fill.
//!
//! The qualifying round is what PES 2013 shows first ("Qualifying Round",
//! with a button that starts a quick-match search of type `COMPE`, observed
//! on retail clients), and it ends for each player with a push that says
//! whether they reached the playoff (read from the client, see
//! `pes_era_keyvalue::pes2013_compe`).
//!
//! CHOSEN, as nothing in any client says how Konami ran them:
//! - Qualifying matches are played from the first entry on, between any two
//!   entrants of the same competition who have named a team and are short of
//!   [`QUALIFYING_MATCHES`]. A qualifying search is a quick-match search in a
//!   mode of the competition's own, so it pairs nobody else, and its match is
//!   unranked: it counts for the competition and toward no rating.
//! - Qualifying ends once every place is taken and at most one entrant is
//!   still owed matches. The table ranks by points (win 3, draw 1), goal
//!   difference, goals scored and entry order; the top
//!   [`CompetitionRecord::playoff_places`] are drawn into the playoff by seed
//!   and the rest are out.
//! - Playoff round one pairs the seeds best against worst; later rounds pair
//!   the winners of neighbouring ties. The first of a pair is home.
//! - A tie is played in a room the World opens and seats both players in,
//!   silently, since the client never asked to join one. It is marked as a
//!   pairing's room so either player may report on it, and every report and
//!   the result then run as in any room match. The room closes with the tie.
//! - A tie that ends without a winner goes to the home player.
//! - Leaving before the playoff gives the place up. A disconnect does too,
//!   unless the player has played a qualifying match: that place is kept for
//!   them to come back to. Matches already played stay on the table for
//!   their opponents. Leaving, or disconnecting the connection the
//!   competition is played on, during the playoff is a withdrawal: the tie
//!   in hand and any later one are given to the other side.

use std::collections::HashMap;

use pes_proto::Title;

use super::{Room, World};
use crate::command::{Event, Message, Operation, Outcome, Reject};
use crate::competition::{
    qualifying_compe, seeded, CompetitionAdmin, CompetitionAnswer, CompetitionOp,
    CompetitionPairing, CompetitionQuery, CompetitionRecord, CompetitionRefusal, CompetitionSide,
    CompetitionTeam, CompetitionUpdate, CompetitionView, Entrant, QualifyingMatch, Standing, Tie,
    QUALIFYING_IDLE_SECS, QUALIFYING_SEARCH,
};
use crate::ids::{ConnId, LobbyId, ProfileId, RoomId};
use crate::model::{MatchState, QuickMatchCriteria, Score, Side, PERIODS};

/// Which competition: a cup id means one thing on each title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CompeKey {
    pub(super) title: Title,
    /// The id on the wire.
    pub(super) id: u32,
}

/// A competition being entered or played.
#[derive(Debug, Clone)]
pub(super) struct Running {
    pub(super) record: CompetitionRecord,
    /// Where each entrant is connected, if they are.
    conns: HashMap<ProfileId, ConnId>,
    /// The room each tie of the current round is played in, by tie index.
    rooms: HashMap<usize, (LobbyId, RoomId)>,
    /// Connections that asked for the count, and are pushed it as it
    /// changes. Only they: a push nobody asked for arrives with no request
    /// to answer.
    watchers: Vec<ConnId>,
    /// When each entrant took their place, on the World's clock. Not stored:
    /// an entrant restored from storage is stamped at the next tick, so a
    /// restart gives everyone a fresh [`World::set_competition_entrant_expiry`]
    /// window.
    entered: HashMap<ProfileId, i64>,
}

impl Running {
    fn new(record: CompetitionRecord) -> Self {
        Self {
            record,
            conns: HashMap::new(),
            rooms: HashMap::new(),
            watchers: Vec::new(),
            entered: HashMap::new(),
        }
    }

    /// Where the entrants are connected.
    fn conns(&self) -> Vec<ConnId> {
        self.record
            .entrants
            .iter()
            .filter_map(|e| self.conns.get(&e.profile).copied())
            .collect()
    }
}

/// Rooms seat two for a tie.
const TIE_ROOM_CAPACITY: u8 = 2;

/// The most qualifying lines one answer holds. READ: PES 2013 keeps a page
/// of the table in room for a hundred (lines of 0x160 bytes from `+0xca40`
/// of its competition object, up to `+0x15448`, parser `0x5b9730`).
const QUALIFYING_PAGE: usize = 100;

pub use crate::competition::FINISHED_KEPT;

fn update(u: CompetitionUpdate) -> Message {
    Message::Competition(u)
}

fn refuse(conn: ConnId, op: CompetitionOp, reason: CompetitionRefusal) -> Outcome {
    Outcome::send(conn, update(CompetitionUpdate::Refused { op, reason }))
}

impl World {
    /// Put competitions back as storage has them, before any connection.
    /// Nobody is connected, so no tie has a room until its players return.
    pub fn restore_competitions(&mut self, records: impl IntoIterator<Item = CompetitionRecord>) {
        for record in records {
            // A record with no title cannot be put on any title's menu.
            // Storage attributes the ones stored before competitions were
            // per title, so one arriving here untitled has no owner and is
            // left out.
            let Some(title) = record.title() else {
                continue;
            };
            let key = CompeKey {
                title,
                id: record.compe,
            };
            self.competitions.insert(key, Running::new(record));
        }
    }

    /// Put finished competitions back as storage has them, oldest first.
    pub fn restore_finished_competitions(
        &mut self,
        records: impl IntoIterator<Item = CompetitionRecord>,
    ) {
        self.finished_competitions.extend(records);
        let over = self
            .finished_competitions
            .len()
            .saturating_sub(FINISHED_KEPT);
        self.finished_competitions.drain(..over);
    }

    /// Every competition as the World holds it, in id order.
    pub fn competitions(&self) -> Vec<CompetitionRecord> {
        let mut all: Vec<CompetitionRecord> = self
            .competitions
            .values()
            .map(|r| r.record.clone())
            .collect();
        all.sort_by_key(|r| r.compe);
        all
    }

    /// The last [`FINISHED_KEPT`] competitions to end, oldest first, each
    /// with its bracket and champion. Storage keeps them across a restart
    /// (`restore_finished_competitions`).
    pub fn finished_competitions(&self) -> &[CompetitionRecord] {
        &self.finished_competitions
    }

    /// What `profile` has done in `title`'s competitions, over the finished
    /// ones kept and the running ones. See
    /// [`crate::competition::CompetitionCounts`].
    pub(super) fn competition_counts(
        &self,
        title: pes_proto::Title,
        profile: ProfileId,
    ) -> crate::competition::CompetitionCounts {
        crate::competition::counts_of(
            self.finished_competitions.iter().chain(
                self.competitions
                    .values()
                    .map(|r| &r.record)
                    .filter(|r| !r.finished),
            ),
            title,
            profile,
        )
    }

    /// The competition `profile` has entered and not been knocked out of, or
    /// entered at all if every one has knocked them out.
    fn competition_of_profile(&self, profile: ProfileId) -> Option<CompeKey> {
        let mut entered: Vec<(&CompeKey, &Running)> = self
            .competitions
            .iter()
            .filter(|(_, r)| r.record.entrant(profile).is_some())
            .collect();
        entered.sort_by_key(|(id, r)| {
            (
                r.record
                    .entrant(profile)
                    .is_some_and(|e| e.out || e.withdrawn),
                id.id,
            )
        });
        entered.first().map(|(id, _)| **id)
    }

    pub(super) fn competition_of(&self, conn: ConnId) -> Option<(CompeKey, ProfileId)> {
        let profile = self.profile_of(conn)?.id;
        Some((self.competition_of_profile(profile)?, profile))
    }

    /// Store a competition as it now is.
    pub(super) fn saved(&self, compe: CompeKey) -> Event {
        Event::CompetitionSaved {
            title: compe.title.as_str().to_string(),
            compe: compe.id,
            record: self.competitions.get(&compe).map(|r| r.record.clone()),
        }
    }

    fn player_count(&self, compe: CompeKey) -> Outcome {
        let Some(r) = self.competitions.get(&compe) else {
            return Outcome::default();
        };
        let count = r.record.entrants.len();
        let watching: Vec<ConnId> = r
            .conns()
            .into_iter()
            .filter(|c| r.watchers.contains(c))
            .collect();
        Outcome::default().with_broadcast(
            watching,
            update(CompetitionUpdate::PlayerCount {
                compe: compe.id,
                count,
            }),
        )
    }

    pub(super) fn on_enter_competition(
        &mut self,
        conn: ConnId,
        compe: u32,
        capacity: u8,
        keep_places: bool,
        ends_at: Option<i64>,
    ) -> Outcome {
        let Some(profile) = self.profile_of(conn).cloned() else {
            return refuse(conn, CompetitionOp::Enter, CompetitionRefusal::NoProfile);
        };
        let Some(title) = self.sessions.get(&conn).map(|s| s.title) else {
            return refuse(conn, CompetitionOp::Enter, CompetitionRefusal::NoProfile);
        };
        let now = self.now;
        let compe = CompeKey { title, id: compe };
        let entered = self.competition_of_profile(profile.id);
        let finished_elsewhere = entered.is_some_and(|other| {
            other != compe
                && self.competitions[&other]
                    .record
                    .entrant(profile.id)
                    .is_some_and(|e| e.out || e.withdrawn)
        });
        match entered {
            // Entering again is how a client comes back to a competition it
            // is already in, on whatever connection it now has.
            Some(id) if id == compe => {
                let r = self.competitions.get_mut(&compe).expect("found above");
                r.conns.insert(profile.id, conn);
                let select_team = r
                    .record
                    .entrant(profile.id)
                    .is_some_and(|e| e.team.is_none());
                let mut outcome = Outcome::send(
                    conn,
                    update(CompetitionUpdate::Entered {
                        compe: compe.id,
                        select_team,
                    }),
                );
                outcome = outcome.merged(self.ensure_room_for(compe, profile.id));
                return outcome;
            }
            Some(_) if !finished_elsewhere => {
                return refuse(conn, CompetitionOp::Enter, CompetitionRefusal::InAnother);
            }
            _ => {}
        }
        // A place in a competition that knocked this player out is given up
        // by entering another, so it cannot hold them in two.
        if let Some(other) = entered.filter(|_| finished_elsewhere) {
            if let Some(r) = self.competitions.get_mut(&other) {
                r.conns.remove(&profile.id);
            }
        }
        let r = self.competitions.entry(compe).or_insert_with(|| {
            Running::new(CompetitionRecord {
                keep_places,
                ends_at,
                ..CompetitionRecord::new(compe.id, capacity).for_title(title)
            })
        });
        if r.record.round() != 0 || r.record.is_full() {
            return refuse(conn, CompetitionOp::Enter, CompetitionRefusal::Full);
        }
        r.record.active_at = now;
        r.entered.insert(profile.id, now);
        r.record.entrants.push(Entrant {
            profile: profile.id,
            name: profile.name.as_str().to_string(),
            team: None,
            out: false,
            withdrawn: false,
        });
        r.conns.insert(profile.id, conn);
        Outcome::send(
            conn,
            update(CompetitionUpdate::Entered {
                compe: compe.id,
                select_team: true,
            }),
        )
        .merged(self.player_count(compe))
        .with_event(self.saved(compe))
    }

    pub(super) fn on_set_competition_team(
        &mut self,
        conn: ConnId,
        team: CompetitionTeam,
    ) -> Outcome {
        let Some((compe, profile)) = self.competition_of(conn) else {
            return refuse(conn, CompetitionOp::SetTeam, CompetitionRefusal::NotEntered);
        };
        let now = self.now;
        let r = self.competitions.get_mut(&compe).expect("found above");
        // The team is fixed once the competition is under way: the ties
        // already played were played with it.
        if r.record.round() != 0 {
            return Outcome::send(conn, update(CompetitionUpdate::TeamSet));
        }
        if let Some(e) = r.record.entrant_mut(profile) {
            e.team = Some(team);
        }
        r.record.active_at = now;
        Outcome::send(conn, update(CompetitionUpdate::TeamSet))
            .merged(self.close_qualifying_if_over(compe))
            .with_event(self.saved(compe))
    }

    /// The count, answered now and pushed again whenever it changes.
    pub(super) fn on_watch_competition(&mut self, conn: ConnId) -> Outcome {
        let compe = self.competition_of(conn).map(|(c, _)| c);
        if let Some(r) = compe.and_then(|c| self.competitions.get_mut(&c)) {
            if !r.watchers.contains(&conn) {
                r.watchers.push(conn);
            }
        }
        let count = compe
            .and_then(|c| self.competitions.get(&c))
            .map_or(0, |r| r.record.entrants.len());
        Outcome::send(
            conn,
            update(CompetitionUpdate::PlayerCount {
                compe: compe.map_or(0, |c| c.id),
                count,
            }),
        )
        .merged(self.on_resume_competition(conn))
    }

    pub(super) fn on_resume_competition(&mut self, conn: ConnId) -> Outcome {
        let Some((compe, profile)) = self.competition_of(conn) else {
            return Outcome::default();
        };
        let r = self.competitions.get_mut(&compe).expect("found above");
        r.conns.insert(profile, conn);
        let round = r.record.round();
        if r.record.open_tie(profile).is_none() {
            return Outcome::default();
        }
        self.ensure_room_for(compe, profile).with_send(
            conn,
            update(CompetitionUpdate::RoundStarting {
                compe: compe.id,
                round,
            }),
        )
    }

    pub(super) fn on_describe_competition(
        &mut self,
        conn: ConnId,
        query: CompetitionQuery,
    ) -> Outcome {
        let title = self.sessions.get(&conn).map(|s| s.title);
        let standing = |w: &World, compe: u32| {
            let r = title.and_then(|title| w.competitions.get(&CompeKey { title, id: compe }));
            Standing {
                compe,
                entrants: r.map_or(0, |r| r.record.entrants.len()),
                round: r.map_or(0, |r| r.record.round()),
            }
        };
        let answer = match query {
            CompetitionQuery::Standings(ids) => {
                CompetitionAnswer::Standings(ids.into_iter().map(|c| standing(self, c)).collect())
            }
            CompetitionQuery::Info(compe) => CompetitionAnswer::Info(standing(self, compe)),
            CompetitionQuery::MyEntry => {
                CompetitionAnswer::MyEntry(self.competition_of(conn).map(|(c, _)| c.id))
            }
            CompetitionQuery::Bracket => {
                // A player whose competition has just finished still asks
                // for its bracket on the way to the end of the cup (OBSERVED
                // 2026-10-06, PES 2013: the champion's `CMD_GET_COMPLG_TOURNAMENT`
                // after `END_PLAYOFF`; refused, the client left the cup with
                // no closing scene). The latest finished competition that
                // player was in answers it.
                let profile = self.profile_of(conn).map(|p| p.id);
                match self.competition_of(conn) {
                    Some((compe, _)) => {
                        CompetitionAnswer::Bracket(self.competitions[&compe].record.clone())
                    }
                    None => match profile.and_then(|p| {
                        self.finished_competitions
                            .iter()
                            .rev()
                            .find(|r| r.title() == title && r.entrant(p).is_some())
                            .cloned()
                    }) {
                        Some(record) => CompetitionAnswer::Bracket(record),
                        None => {
                            return refuse(
                                conn,
                                CompetitionOp::Bracket,
                                CompetitionRefusal::NotEntered,
                            )
                        }
                    },
                }
            }
            CompetitionQuery::CurrentRound => {
                let Some((compe, _)) = self.competition_of(conn) else {
                    return refuse(
                        conn,
                        CompetitionOp::CurrentRound,
                        CompetitionRefusal::NotEntered,
                    );
                };
                let r = &self.competitions[&compe];
                if r.record.round() == 0 {
                    return refuse(
                        conn,
                        CompetitionOp::CurrentRound,
                        CompetitionRefusal::NotStarted,
                    );
                }
                let side = |p: ProfileId| {
                    let entrant = r.record.entrant(p);
                    CompetitionSide {
                        profile: p,
                        name: entrant.map(|e| e.name.clone()).unwrap_or_default(),
                        team: entrant.and_then(|e| e.team.clone()),
                        addresses: r
                            .conns
                            .get(&p)
                            .and_then(|c| self.sessions.get(c))
                            .map(|s| s.addresses.clone())
                            .unwrap_or_default(),
                    }
                };
                let pairings = r
                    .record
                    .current()
                    .iter()
                    .map(|t| CompetitionPairing {
                        home: side(t.home),
                        away: side(t.away),
                        winner: t.winner,
                    })
                    .collect();
                CompetitionAnswer::CurrentRound {
                    compe: compe.id,
                    round: r.record.round(),
                    rounds_total: r.record.rounds_total(),
                    pairings,
                }
            }
            CompetitionQuery::Team(profile) => {
                // Profile 0 is the asker, for a title that asks for its own
                // team without naming itself.
                let profile = match profile {
                    ProfileId(0) => match self.profile_of(conn) {
                        Some(p) => p.id,
                        None => {
                            return refuse(conn, CompetitionOp::Team, CompetitionRefusal::NoProfile)
                        }
                    },
                    named => named,
                };
                let Some(compe) = self.competition_of_profile(profile) else {
                    return refuse(conn, CompetitionOp::Team, CompetitionRefusal::NotEntered);
                };
                let e = self.competitions[&compe]
                    .record
                    .entrant(profile)
                    .expect("entered");
                CompetitionAnswer::Team {
                    compe: compe.id,
                    profile,
                    name: e.name.clone(),
                    team: e.team.clone(),
                }
            }
            CompetitionQuery::Qualifying {
                compe,
                start,
                count,
                profile,
            } => {
                let compe = if compe == 0 {
                    self.competition_of(conn).map(|(c, _)| c)
                } else {
                    title.map(|title| CompeKey { title, id: compe })
                };
                let Some(r) = compe.and_then(|c| self.competitions.get(&c)) else {
                    // A competition nobody has entered has an empty table.
                    return Outcome::send(
                        conn,
                        update(CompetitionUpdate::Answer(Box::new(
                            CompetitionAnswer::Qualifying {
                                compe: compe.map_or(0, |c| c.id),
                                total: 0,
                                rows: Vec::new(),
                            },
                        ))),
                    );
                };
                let table = r.record.qualifying_table();
                let from = match profile.and_then(|p| table.iter().position(|row| row.profile == p))
                {
                    Some(i) => i,
                    None => (start.max(1) - 1) as usize,
                };
                let count = if count == 0 {
                    QUALIFYING_PAGE
                } else {
                    (count as usize).min(QUALIFYING_PAGE)
                };
                let total = table.len();
                let rows = table.into_iter().skip(from).take(count).collect();
                CompetitionAnswer::Qualifying {
                    compe: r.record.compe,
                    total,
                    rows,
                }
            }
            CompetitionQuery::Records { compe, view } => {
                let asker = self.profile_of(conn).map(|p| p.id);
                // Only this title's own competitions: another title's players
                // are not in this title's lobbies.
                let finished = self
                    .finished_competitions
                    .iter()
                    .rev()
                    .filter(|r| r.title() == title);
                let records: Vec<CompetitionRecord> = if view == CompetitionView::Titleholders {
                    finished.cloned().collect()
                } else if compe != 0 {
                    title
                        .and_then(|title| self.competitions.get(&CompeKey { title, id: compe }))
                        .map(|r| r.record.clone())
                        .or_else(|| finished.clone().find(|r| r.compe == compe).cloned())
                        .into_iter()
                        .collect()
                } else {
                    self.competition_of(conn)
                        .map(|(c, _)| self.competitions[&c].record.clone())
                        .or_else(|| {
                            let asker = asker?;
                            finished
                                .clone()
                                .find(|r| r.entrant(asker).is_some())
                                .cloned()
                        })
                        .into_iter()
                        .collect()
                };
                CompetitionAnswer::Records {
                    view,
                    asker,
                    records,
                }
            }
        };
        Outcome::send(conn, update(CompetitionUpdate::Answer(Box::new(answer))))
    }

    pub(super) fn on_leave_competition(&mut self, conn: ConnId) -> Outcome {
        if self.competition_of(conn).is_none() {
            // A player of a competition that has just finished leaves it on
            // the way out of the cup (OBSERVED 2026-10-06): there is nothing
            // left to withdraw from, and that is done (CHOSEN).
            let title = self.sessions.get(&conn).map(|s| s.title);
            let finished = self.profile_of(conn).is_some_and(|p| {
                self.finished_competitions
                    .iter()
                    .rev()
                    .filter(|r| r.title() == title)
                    .take(1)
                    .any(|r| r.entrant(p.id).is_some())
            });
            if finished {
                return Outcome::send(conn, update(CompetitionUpdate::Left));
            }
            return refuse(conn, CompetitionOp::Leave, CompetitionRefusal::NotEntered);
        }
        self.withdraw(conn, true)
            .with_send(conn, update(CompetitionUpdate::Left))
    }

    /// A connection went: its player withdraws, if this is the connection
    /// they play the competition on. One they have since replaced, or one
    /// that never came back to it after a restart, withdraws nobody.
    pub(super) fn withdraw_from_competition(&mut self, conn: ConnId) -> Outcome {
        self.withdraw(conn, false)
    }

    /// Give up a place before the competition starts, or withdraw from it
    /// once it has: the tie in hand goes to the other side, and so will any
    /// later one.
    fn withdraw(&mut self, conn: ConnId, asked: bool) -> Outcome {
        let Some((compe, profile)) = self.competition_of(conn) else {
            return Outcome::default();
        };
        let r = self.competitions.get_mut(&compe).expect("found above");
        r.watchers.retain(|c| *c != conn);
        let playing_here = r.conns.get(&profile) == Some(&conn);
        if !(playing_here || (asked && !r.conns.contains_key(&profile))) {
            return Outcome::default();
        }
        r.conns.remove(&profile);
        if !asked && r.record.keep_places {
            return Outcome::default();
        }
        if r.record.round() == 0 {
            if !asked && r.record.qualifying_played(profile) > 0 {
                return Outcome::default();
            }
            r.record.entrants.retain(|e| e.profile != profile);
            if r.record.entrants.is_empty() {
                self.competitions.remove(&compe);
                return Outcome::default().with_event(self.saved(compe));
            }
            return self.player_count(compe).with_event(self.saved(compe));
        }
        let Some(e) = r.record.entrant_mut(profile) else {
            return Outcome::default();
        };
        if e.out || e.withdrawn {
            return Outcome::default();
        }
        e.withdrawn = true;
        let open = r.record.open_tie(profile);
        let mut outcome = Outcome::default();
        if let Some(i) = open {
            let winner = r.record.current()[i].opponent(profile);
            outcome = self.settle(compe, i, winner, true, false, None);
        }
        outcome.with_event(self.saved(compe))
    }

    /// A quick-match search's criteria as the World pairs them. A qualifying
    /// search ([`QUALIFYING_SEARCH`]) becomes a search of the searcher's own
    /// competition, unranked, or is refused when the searcher may not play a
    /// qualifying match now. Any other search is left as it is.
    pub(super) fn qualifying_criteria(
        &self,
        conn: ConnId,
        criteria: QuickMatchCriteria,
    ) -> Result<QuickMatchCriteria, Outcome> {
        if criteria.mode != QUALIFYING_SEARCH {
            return Ok(criteria);
        }
        let refused = || Outcome::reject(conn, Operation::QuickMatch, Reject::WrongPhase);
        let Some((compe, profile)) = self.competition_of(conn) else {
            return Err(refused());
        };
        if !self.competitions[&compe].record.may_qualify(profile) {
            return Err(refused());
        }
        Ok(QuickMatchCriteria {
            mode: QUALIFYING_SEARCH | compe.id,
            unranked: true,
            ..criteria
        })
    }

    /// A room's match has a result; if it was a qualifying match, put it on
    /// its competition's table, and draw the playoff if that was the last
    /// one owed.
    pub(super) fn qualifying_result(
        &mut self,
        mode: Option<u32>,
        sides: (Option<ProfileId>, Option<ProfileId>),
        winner: Option<Side>,
        score: Score,
    ) -> Outcome {
        let Some(compe) = mode.and_then(qualifying_compe) else {
            return Outcome::default();
        };
        let (Some(home), Some(away)) = sides else {
            return Outcome::default();
        };
        // The mode names the cup, not the title; the two players, who can
        // only be of one title, say which title's cup it was.
        let Some(key) = self
            .competitions
            .iter()
            .find(|(k, r)| {
                k.id == compe
                    && r.record.entrant(home).is_some()
                    && r.record.entrant(away).is_some()
            })
            .map(|(k, _)| *k)
        else {
            return Outcome::default();
        };
        let compe = key;
        let now = self.now;
        let Some(r) = self.competitions.get_mut(&compe) else {
            return Outcome::default();
        };
        let entered = |p: ProfileId| r.record.entrant(p).is_some();
        if !r.record.qualifying_open() || !entered(home) || !entered(away) {
            return Outcome::default();
        }
        r.record.active_at = now;
        r.record.qualifying.push(QualifyingMatch {
            home,
            away,
            home_goals: score.home,
            away_goals: score.away,
            winner: match winner {
                Some(Side::Home) => Some(home),
                Some(Side::Away) => Some(away),
                None => None,
            },
        });
        self.finish_reports(compe, home, away, score);
        self.close_qualifying_if_over(compe)
            .with_event(self.saved(compe))
    }

    /// Once qualifying is over: draw the playoff from the top of the table,
    /// tell every entrant whether they are in it, and start its first round.
    fn close_qualifying_if_over(&mut self, compe: CompeKey) -> Outcome {
        let Some(r) = self.competitions.get_mut(&compe) else {
            return Outcome::default();
        };
        // A league is decided by its table when its time is up.
        if r.record.ends_at.is_some() || !r.record.qualifying_over() {
            return Outcome::default();
        }
        self.close_qualifying(compe)
    }

    /// End qualifying with the table as it stands: draw the playoff from its
    /// top, tell every entrant whether they are in it, start the first round.
    /// The caller has decided qualifying is over, by the matches or by an
    /// operator or the idle rule; the table must fill the playoff.
    fn close_qualifying(&mut self, compe: CompeKey) -> Outcome {
        let Some(r) = self.competitions.get_mut(&compe) else {
            return Outcome::default();
        };
        let table = r.record.qualifying_table();
        let ranked: Vec<ProfileId> = table
            .iter()
            .take(r.record.playoff_places())
            .map(|row| row.profile)
            .collect();
        r.record.playoff = seeded(&ranked);
        let mut outcome = Outcome::default();
        // Entrants who never named a team are not on the table and are out.
        let everyone: Vec<ProfileId> = r.record.entrants.iter().map(|e| e.profile).collect();
        for profile in everyone {
            let qualified = ranked.contains(&profile);
            if let Some(e) = r.record.entrant_mut(profile) {
                e.out = !qualified;
            }
            if let Some(c) = r.conns.get(&profile) {
                outcome = outcome.with_send(
                    *c,
                    update(CompetitionUpdate::QualifyingEnded {
                        compe: compe.id,
                        qualified,
                    }),
                );
            }
        }
        outcome.merged(self.start_round(compe))
    }

    /// Whether the table can fill the playoff, which a forced close needs.
    fn can_close_qualifying(&self, compe: CompeKey) -> bool {
        self.competitions.get(&compe).is_some_and(|r| {
            r.record.qualifying_open()
                && r.record.ends_at.is_none()
                && !r.record.qualifying.is_empty()
                && r.record.qualifying_table().len() >= r.record.playoff_places()
        })
    }

    /// Take a competition away without a champion: every entrant is told it
    /// is over, its tie rooms close, and it is forgotten, so the cup takes
    /// entries again.
    fn cancel_competition(&mut self, compe: CompeKey) -> Outcome {
        let Some(r) = self.competitions.remove(&compe) else {
            return Outcome::default();
        };
        let mut outcome = Outcome::default();
        for c in r.conns.values() {
            outcome = outcome.with_send(
                *c,
                update(CompetitionUpdate::Ended {
                    compe: compe.id,
                    won: false,
                }),
            );
        }
        for (lobby, room) in r.rooms.values() {
            outcome = outcome.merged(self.close_tie_room(*lobby, *room));
        }
        outcome.with_event(Event::CompetitionSaved {
            title: compe.title.as_str().to_string(),
            compe: compe.id,
            record: None,
        })
    }

    /// Move on a competition whose qualifying has stopped: one that is full
    /// and has played matches ends qualifying with its table when
    /// [`QUALIFYING_IDLE_SECS`] pass without a change; one with nothing to
    /// rank, or whose entrants have all gone, is cancelled. CHOSEN: nothing in
    /// any client says how Konami's cups ended a qualifying round that
    /// somebody stopped playing.
    pub(super) fn settle_idle_competitions(&mut self) -> Outcome {
        let now = self.now;
        if now == 0 {
            return Outcome::default();
        }
        let mut outcome = Outcome::default();
        let keys: Vec<CompeKey> = self.competitions.keys().copied().collect();
        for key in keys {
            let Some(r) = self.competitions.get_mut(&key) else {
                continue;
            };
            if !r.record.qualifying_open() || r.record.ends_at.is_some() {
                continue;
            }
            if r.record.active_at == 0 {
                r.record.active_at = now;
                outcome = outcome.with_event(self.saved(key));
                continue;
            }
            if now - r.record.active_at < QUALIFYING_IDLE_SECS {
                continue;
            }
            let full = r.record.is_full();
            let abandoned = r.conns.is_empty();
            if full && self.can_close_qualifying(key) {
                outcome = outcome
                    .merged(self.close_qualifying(key))
                    .with_event(self.saved(key));
            } else if full || abandoned {
                outcome = outcome.merged(self.cancel_competition(key));
            }
        }
        outcome
    }

    /// Free the places of entrants who took one and have played no
    /// qualifying match within the operator's window
    /// ([`World::set_competition_entrant_expiry`]); off unless set. Only
    /// qualifying of a cup without an end time is touched: a playoff has
    /// its own forfeit rules and a league's table runs to its end. CHOSEN:
    /// whoever has played a qualifying match keeps their row, so the table
    /// never loses a result. An expired entrant who is connected is told the
    /// competition is over for them, as a cancelled cup tells its entrants.
    pub(super) fn expire_idle_entrants(&mut self) -> Outcome {
        let (now, window) = (self.now, self.competition_entrant_expiry);
        let Some(window) = window.filter(|w| *w > 0) else {
            return Outcome::default();
        };
        if now == 0 {
            return Outcome::default();
        }
        let mut outcome = Outcome::default();
        let keys: Vec<CompeKey> = self.competitions.keys().copied().collect();
        for key in keys {
            let Some(r) = self.competitions.get_mut(&key) else {
                continue;
            };
            if !r.record.qualifying_open() || r.record.ends_at.is_some() {
                continue;
            }
            let profiles: Vec<ProfileId> = r.record.entrants.iter().map(|e| e.profile).collect();
            let mut gone = Vec::new();
            for p in profiles {
                let since = *r.entered.entry(p).or_insert(now);
                if now - since >= window && r.record.qualifying_played(p) == 0 {
                    gone.push(p);
                }
            }
            if gone.is_empty() {
                continue;
            }
            for p in &gone {
                r.record.entrants.retain(|e| e.profile != *p);
                r.entered.remove(p);
                if let Some(c) = r.conns.remove(p) {
                    outcome = outcome.with_send(
                        c,
                        update(CompetitionUpdate::Ended {
                            compe: key.id,
                            won: false,
                        }),
                    );
                }
            }
            r.record.active_at = now;
            if r.record.entrants.is_empty() {
                self.competitions.remove(&key);
            } else {
                outcome = outcome.merged(self.player_count(key));
            }
            outcome = outcome.with_event(self.saved(key));
        }
        outcome
    }

    pub(super) fn on_admin_competition(
        &mut self,
        title: Title,
        compe: u32,
        action: CompetitionAdmin,
    ) -> Outcome {
        let key = CompeKey { title, id: compe };
        match action {
            CompetitionAdmin::CloseQualifying if self.can_close_qualifying(key) => {
                self.close_qualifying(key).with_event(self.saved(key))
            }
            CompetitionAdmin::CloseQualifying => Outcome::default(),
            CompetitionAdmin::Reset => self.cancel_competition(key),
            CompetitionAdmin::AcceptReport(n) => self.decide_report(key, n, true),
            CompetitionAdmin::VoidReport(n) => self.decide_report(key, n, false),
        }
    }

    /// Finish every league competition whose end has come: the table stands
    /// as its result, its leader is told it won and everyone else that it is
    /// over, and it joins the finished competitions.
    pub(super) fn end_scheduled_competitions(&mut self) -> Outcome {
        let now = self.now;
        if now == 0 {
            return Outcome::default();
        }
        let due: Vec<CompeKey> = self
            .competitions
            .iter()
            .filter(|(_, r)| r.record.ends_at.is_some_and(|t| t <= now))
            .map(|(c, _)| *c)
            .collect();
        let mut outcome = Outcome::default();
        for compe in due {
            let mut r = self.competitions.remove(&compe).expect("listed above");
            r.record.finished = true;
            let leader = r.record.qualifying_table().first().map(|row| row.profile);
            for (profile, conn) in &r.conns {
                outcome = outcome.with_send(
                    *conn,
                    update(CompetitionUpdate::Ended {
                        compe: compe.id,
                        won: Some(*profile) == leader,
                    }),
                );
            }
            self.finished_competitions.push(r.record.clone());
            let over = self
                .finished_competitions
                .len()
                .saturating_sub(FINISHED_KEPT);
            self.finished_competitions.drain(..over);
            outcome = outcome.with_event(Event::CompetitionSaved {
                title: compe.title.as_str().to_string(),
                compe: compe.id,
                record: Some(r.record),
            });
        }
        outcome
    }

    /// Pair the players still in, give walkovers against anyone who has
    /// withdrawn, and open a room for every tie left to play.
    fn start_round(&mut self, compe: CompeKey) -> Outcome {
        let mut outcome = Outcome::default();
        let r = self.competitions.get_mut(&compe).expect("exists");
        let players: Vec<ProfileId> = match r.record.rounds.last() {
            None => r.record.bracket(),
            Some(last) => last.iter().filter_map(|t| t.winner).collect(),
        };
        let ties: Vec<Tie> = players
            .chunks(2)
            .filter(|p| p.len() == 2)
            .map(|p| Tie::new(p[0], p[1]))
            .collect();
        r.record.rounds.push(ties);
        r.rooms.clear();
        let round = r.record.round();

        let count = r.record.current().len();
        for i in 0..count {
            let r = &self.competitions[&compe];
            let tie = &r.record.current()[i];
            let gone = |p: ProfileId| r.record.entrant(p).is_some_and(|e| e.withdrawn);
            let walkover = match (gone(tie.home), gone(tie.away)) {
                (false, true) => Some(tie.home),
                (true, false) => Some(tie.away),
                (true, true) => Some(tie.home),
                (false, false) => None,
            };
            if let Some(winner) = walkover {
                // Settling the last tie of a round starts the next one, so a
                // walkover can finish this round's work itself.
                outcome = outcome.merged(self.settle(compe, i, winner, true, false, None));
                if self
                    .competitions
                    .get(&compe)
                    .is_none_or(|r| r.record.round() != round)
                {
                    return outcome;
                }
                continue;
            }
            let (home, away) = (tie.home, tie.away);
            outcome = outcome.merged(self.ensure_room(compe, i));
            let r = &self.competitions[&compe];
            let conns: Vec<ConnId> = [home, away]
                .iter()
                .filter_map(|p| r.conns.get(p).copied())
                .collect();
            outcome = outcome.with_broadcast(
                conns,
                update(CompetitionUpdate::RoundStarting {
                    compe: compe.id,
                    round,
                }),
            );
        }
        outcome
    }

    fn ensure_room_for(&mut self, compe: CompeKey, profile: ProfileId) -> Outcome {
        match self
            .competitions
            .get(&compe)
            .and_then(|r| r.record.open_tie(profile))
        {
            Some(i) => self.ensure_room(compe, i),
            None => Outcome::default(),
        }
    }

    /// Open the room tie `index` is played in, once both its players are
    /// connected, and seat them in it.
    fn ensure_room(&mut self, compe: CompeKey, index: usize) -> Outcome {
        let Some(r) = self.competitions.get(&compe) else {
            return Outcome::default();
        };
        if r.rooms.contains_key(&index) {
            return Outcome::default();
        }
        let Some(tie) = r.record.current().get(index) else {
            return Outcome::default();
        };
        if tie.winner.is_some() {
            return Outcome::default();
        }
        let (Some(&h), Some(&a)) = (r.conns.get(&tie.home), r.conns.get(&tie.away)) else {
            return Outcome::default();
        };
        let Some(title) = self.sessions.get(&h).map(|s| s.title) else {
            return Outcome::default();
        };
        let Some(lobby) = self
            .lobbies
            .iter()
            .find(|l| l.config.title == title && l.rooms.len() < l.config.max_rooms)
            .map(|l| l.config.id)
        else {
            return Outcome::default();
        };

        let mut outcome = Outcome::default();
        // A player still in some other room leaves it first, as anyone would
        // who walked out of a room. Its own leave of that room is still to
        // come, and must not take it out of this one.
        for conn in [h, a] {
            let before = self.sessions.get(&conn).and_then(|s| s.room);
            outcome = outcome.merged(self.remove_from_room(conn));
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.moved_from = before;
            }
        }
        let Some(l) = self.lobby_mut(lobby) else {
            return outcome;
        };
        let id = RoomId(l.next_room_id);
        l.next_room_id += 1;
        l.rooms.push(Room {
            // Made for players already matched; never offered to a searcher.
            paired: true,
            owner: None,
            match_starter: None,
            match_time: None,
            settings: None,
            lag_check: None,
            kicked_off_at: 0,
            exits: Vec::new(),
            pending_exit: None,
            id,
            name: format!("Competition {}", compe.id),
            password: None,
            invite_only: false,
            invited: Vec::new(),
            capacity: TIE_ROOM_CAPACITY,
            occupants: vec![h, a],
            ready: Vec::new(),
            match_state: MatchState::default(),
            match_id: None,
            // A pairing's room, so either player may report on its match.
            quick_match: Some(Default::default()),
            reserved: Vec::new(),
            checks: Vec::new(),
            recorded: None,
            entries: Vec::new(),
            kicked_off: false,
            announced: None,
            announce_window: (0, 0),
            last_result: Vec::new(),
            result_sent: None,
            room_match: false,
            waits_at: None,
            goals_counted: Vec::new(),
            challenger: None,
            match_minutes: crate::model::DEFAULT_MATCH_MINUTES,
            client_options: Vec::new(),
            friendly: false,
        });
        for conn in [h, a] {
            let old = self.sessions.get(&conn).and_then(|s| s.lobby);
            if old != Some(lobby) {
                if let Some(old) = old.and_then(|o| self.lobby_mut(o)) {
                    old.occupants.retain(|c| *c != conn);
                }
                if let Some(l) = self.lobby_mut(lobby) {
                    l.occupants.push(conn);
                }
            }
            if let Some(s) = self.sessions.get_mut(&conn) {
                s.lobby = Some(lobby);
                s.room = Some(id);
            }
        }
        if let Some(r) = self.competitions.get_mut(&compe) {
            r.rooms.insert(index, (lobby, id));
        }
        let by = self.profile_of(h).map(|p| p.id).unwrap_or_default();
        outcome.with_event(Event::RoomCreated {
            room: id,
            lobby,
            by,
        })
    }

    /// Close a tie's room, emptied, without telling its players: they were
    /// never told they were in it.
    fn close_tie_room(&mut self, lobby: LobbyId, room: RoomId) -> Outcome {
        let Some(l) = self.lobby_mut(lobby) else {
            return Outcome::default();
        };
        let Some(r) = l.room(room) else {
            return Outcome::default();
        };
        let occupants = r.occupants.clone();
        l.rooms.retain(|r| r.id != room);
        for conn in occupants {
            if let Some(s) = self.sessions.get_mut(&conn) {
                if s.room == Some(room) {
                    s.room = None;
                }
            }
        }
        Outcome::default().with_event(Event::RoomClosed { room })
    }

    /// A room's match has a result; if it was a competition tie, settle it.
    /// The team `profile` entered the competition with, when `room` is where
    /// one of that competition's matches is played: a tie's room, or the room
    /// of a qualifying search.
    pub(super) fn chosen_team_in(
        &self,
        lobby: LobbyId,
        room: RoomId,
        profile: ProfileId,
    ) -> Option<u16> {
        let tie = self
            .competitions
            .iter()
            .find(|(_, r)| r.rooms.values().any(|at| *at == (lobby, room)))
            .map(|(id, _)| *id);
        let compe = tie.or_else(|| {
            let id = self
                .lobby(lobby)?
                .room(room)?
                .quick_match
                .and_then(|c| qualifying_compe(c.mode))?;
            Some(CompeKey {
                title: self.lobby(lobby)?.config.title,
                id,
            })
        })?;
        let team = self
            .competitions
            .get(&compe)?
            .record
            .entrant(profile)?
            .team
            .as_ref()?;
        Some(team.id)
    }

    pub(super) fn competition_result(
        &mut self,
        lobby: LobbyId,
        room: RoomId,
        winner: Option<Side>,
        pk: bool,
        goals: ([u8; PERIODS], [u8; PERIODS]),
    ) -> Outcome {
        let found = self.competitions.iter().find_map(|(id, r)| {
            r.rooms
                .iter()
                .find(|(_, at)| **at == (lobby, room))
                .map(|(i, _)| (*id, *i))
        });
        let Some((compe, i)) = found else {
            return Outcome::default();
        };
        let tie = &self.competitions[&compe].record.current()[i];
        let (profile, draw) = match winner {
            Some(Side::Home) => (tie.home, false),
            Some(Side::Away) => (tie.away, false),
            None => (tie.home, true),
        };
        self.settle(compe, i, profile, draw, pk, Some(goals))
            .with_event(self.saved(compe))
    }

    /// Record a tie's winner, tell both players, and move the competition on
    /// once the round is over.
    fn settle(
        &mut self,
        compe: CompeKey,
        index: usize,
        winner: ProfileId,
        draw: bool,
        pk: bool,
        goals: Option<([u8; PERIODS], [u8; PERIODS])>,
    ) -> Outcome {
        let r = self.competitions.get_mut(&compe).expect("exists");
        let round = r.record.rounds.len() - 1;
        let tie = &mut r.record.rounds[round][index];
        tie.winner = Some(winner);
        tie.draw = draw;
        tie.pk = pk;
        if let Some((home, away)) = goals {
            tie.home_goals = home;
            tie.away_goals = away;
        }
        let loser = tie.opponent(winner);
        if let Some(e) = r.record.entrant_mut(loser) {
            e.out = true;
        }
        let room = r.rooms.remove(&index);
        let players: Vec<ConnId> = [winner, loser]
            .iter()
            .filter_map(|p| r.conns.get(p).copied())
            .collect();
        let loser_conn = r.conns.get(&loser).copied();

        let mut outcome = Outcome::default().with_broadcast(
            players,
            update(CompetitionUpdate::MatchEnded {
                compe: compe.id,
                winner,
                draw,
                pk,
            }),
        );
        if let Some((lobby, room)) = room {
            outcome = outcome.merged(self.close_tie_room(lobby, room));
        }
        if let Some(c) = loser_conn {
            outcome = outcome.with_send(
                c,
                update(CompetitionUpdate::Ended {
                    compe: compe.id,
                    won: false,
                }),
            );
        }

        let r = &self.competitions[&compe];
        if r.record.current().iter().any(|t| t.winner.is_none()) {
            return outcome;
        }
        if let Some(champion) = r.record.champion() {
            let mut r = self.competitions.remove(&compe).expect("exists");
            r.record.finished = true;
            self.finished_competitions.push(r.record.clone());
            let over = self
                .finished_competitions
                .len()
                .saturating_sub(FINISHED_KEPT);
            self.finished_competitions.drain(..over);
            if let Some(c) = r.conns.get(&champion) {
                outcome = outcome.with_send(
                    *c,
                    update(CompetitionUpdate::Ended {
                        compe: compe.id,
                        won: true,
                    }),
                );
            }
            return outcome.with_event(Event::CompetitionSaved {
                title: compe.title.as_str().to_string(),
                compe: compe.id,
                record: Some(r.record),
            });
        }
        outcome.merged(self.start_round(compe))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Effect;
    use crate::command::{Command, MatchEndReason, MatchReport};
    use crate::competition::{QualifyingRow, QUALIFYING_IDLE_SECS, QUALIFYING_MATCHES};
    use crate::ids::UserId;
    use crate::model::{Account, Name, Period, Profile, RelayPolicy};
    use crate::world::{LobbyConfig, LOBBY_TYPE_DEFAULT};
    use pes_proto::Title;

    /// Whether an outcome sends `conn` a message `pick` accepts.
    fn sent(outcome: &Outcome, conn: ConnId, pick: impl Fn(&Message) -> bool) -> bool {
        outcome.effects.iter().any(|e| match e {
            Effect::Send { conn: c, message } => *c == conn && pick(message),
            Effect::Broadcast { conns, message } => conns.contains(&conn) && pick(message),
            _ => false,
        })
    }

    /// Whether an outcome tells somebody their competition moved.
    fn told(outcome: &Outcome, conn: ConnId, pick: impl Fn(&CompetitionUpdate) -> bool) -> bool {
        sent(
            outcome,
            conn,
            |m| matches!(m, Message::Competition(u) if pick(u)),
        )
    }

    fn world() -> World {
        world_for(Title::Pes2013)
    }

    fn world_for(title: Title) -> World {
        World::new([LobbyConfig {
            id: LobbyId(1),
            name: "Lobby".into(),
            capacity: 40,
            max_rooms: 16,
            type_code: LOBBY_TYPE_DEFAULT,
            title,
        }])
    }

    fn seat(w: &mut World, n: u64) -> ConnId {
        seat_as(w, n, Title::Pes2013)
    }

    fn seat_as(w: &mut World, n: u64, title: Title) -> ConnId {
        let conn = ConnId(n);
        w.apply(Command::Connected { conn, title });
        w.apply(Command::Authenticated {
            conn,
            account: Account {
                id: UserId(n as u32),
                display_name: Name::new(format!("u{n}")),
                external_id: None,
                relay: RelayPolicy::Direct,
            },
            profiles: vec![Profile::new(
                ProfileId(n as i32),
                UserId(n as u32),
                Name::new(format!("p{n}")),
            )],
        });
        w.apply(Command::SelectProfile {
            conn,
            profile: ProfileId(n as i32),
        });
        conn
    }

    fn team(id: u16) -> CompetitionTeam {
        CompetitionTeam {
            id,
            name: format!("Team {id}"),
            members: vec!["gameplayer_id=1".into()],
        }
    }

    fn profile(conn: ConnId) -> ProfileId {
        ProfileId(conn.0 as i32)
    }

    /// Everyone enters and names a team; what the last naming caused.
    fn enter_all(w: &mut World, conns: &[ConnId], compe: u32) -> Outcome {
        let mut all = Outcome::default();
        for c in conns {
            all = all.merged(w.apply(Command::EnterCompetition {
                conn: *c,
                compe,
                capacity: conns.len() as u8,
                keep_places: false,
                ends_at: None,
            }));
        }
        for c in conns {
            all = all.merged(w.apply(Command::SetCompetitionTeam {
                conn: *c,
                team: team(c.0 as u16),
            }));
        }
        all
    }

    fn search(w: &mut World, conn: ConnId) -> Outcome {
        let criteria = QuickMatchCriteria {
            minutes: 5,
            mode: QUALIFYING_SEARCH,
            ..Default::default()
        };
        w.apply(Command::QuickMatch { conn, criteria })
    }

    /// One qualifying match, searched for and played as a client plays it:
    /// both search, both accept, `home` reports the sides and the goals.
    fn qualifier(w: &mut World, home: ConnId, away: ConnId, goals: (u8, u8)) -> Outcome {
        search(w, home);
        let paired = search(w, away);
        assert!(
            sent(&paired, home, |m| matches!(
                m,
                Message::QuickMatchPaired { .. }
            )),
            "{paired:?}"
        );
        w.apply(Command::AcceptQuickMatch { conn: home });
        w.apply(Command::AcceptQuickMatch { conn: away });
        let report = |w: &mut World, report| {
            w.apply(Command::ReportMatch {
                conn: home,
                report,
                at: 0,
            })
        };
        report(
            w,
            MatchReport::Sides {
                home: Some(profile(home)),
                away: Some(profile(away)),
                extras: Vec::new(),
            },
        );
        report(w, MatchReport::Period(Period::FirstHalf));
        for _ in 0..goals.0 {
            report(w, MatchReport::Goal { side: Side::Home });
        }
        for _ in 0..goals.1 {
            report(w, MatchReport::Goal { side: Side::Away });
        }
        report(
            w,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        )
    }

    /// Qualifying for an even field: neighbours play each other three times,
    /// the first of each pair winning 1-0. Returns what the last match caused.
    fn qualify_in_pairs(w: &mut World, conns: &[ConnId]) -> Outcome {
        let mut last = Outcome::default();
        for pair in conns.chunks(2) {
            for _ in 0..QUALIFYING_MATCHES {
                last = qualifier(w, pair[0], pair[1], (1, 0));
            }
        }
        last
    }

    /// Play the playoff tie `home` is in, `winner` scoring once.
    fn play(w: &mut World, home: ConnId, winner: Side) -> Outcome {
        w.apply(Command::ReportMatch {
            conn: home,
            report: MatchReport::Period(Period::FirstHalf),
            at: 0,
        });
        w.apply(Command::ReportMatch {
            conn: home,
            report: MatchReport::Goal { side: winner },
            at: 0,
        });
        w.apply(Command::ReportMatch {
            conn: home,
            report: MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
            at: 0,
        })
    }

    fn table(w: &mut World, conn: ConnId) -> Vec<QualifyingRow> {
        let query = CompetitionQuery::Qualifying {
            compe: 0,
            start: 1,
            count: 0,
            profile: None,
        };
        let out = w.apply(Command::DescribeCompetition { conn, query });
        out.effects
            .iter()
            .find_map(|e| match e {
                Effect::Send {
                    message: Message::Competition(CompetitionUpdate::Answer(a)),
                    ..
                } => match a.as_ref() {
                    CompetitionAnswer::Qualifying { rows, .. } => Some(rows.clone()),
                    _ => None,
                },
                _ => None,
            })
            .expect("a table")
    }

    fn stage_moved(outcome: &Outcome, conn: ConnId) -> bool {
        told(outcome, conn, |u| {
            matches!(
                u,
                CompetitionUpdate::QualifyingEnded { .. }
                    | CompetitionUpdate::Ended { .. }
                    | CompetitionUpdate::RoundStarting { .. }
            )
        })
    }

    #[test]
    fn a_team_that_differs_from_the_entered_one_is_flagged_not_refused() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        enter_all(&mut w, &[a, b], 1);
        search(&mut w, a);
        search(&mut w, b);
        w.apply(Command::AcceptQuickMatch { conn: a });
        w.apply(Command::AcceptQuickMatch { conn: b });
        let report = |w: &mut World, report| {
            w.apply(Command::ReportMatch {
                conn: a,
                report,
                at: 0,
            })
        };
        report(
            &mut w,
            MatchReport::Sides {
                home: Some(profile(a)),
                away: Some(profile(b)),
                extras: Vec::new(),
            },
        );
        let same = report(
            &mut w,
            MatchReport::Teams {
                home: Some(1),
                away: Some(2),
            },
        );
        assert!(same.events.is_empty(), "{same:?}");
        let other = report(
            &mut w,
            MatchReport::Teams {
                home: Some(1),
                away: Some(9),
            },
        );
        assert_eq!(
            other.events,
            vec![crate::command::Event::TeamMismatch {
                profile: profile(b),
                side: Side::Away,
                chosen: 2,
                reported: 9,
            }]
        );
        // Flag only: the match goes on and finishes.
        report(&mut w, MatchReport::Period(Period::FirstHalf));
        let end = report(
            &mut w,
            MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
        );
        assert!(end
            .events
            .iter()
            .any(|e| matches!(e, crate::command::Event::MatchCompleted { .. })));
    }

    #[test]
    fn a_fresh_two_player_cup_puts_nobody_out_before_they_play() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        let entered = enter_all(&mut w, &[a, b], 1);
        for c in [a, b] {
            assert!(!stage_moved(&entered, c), "{entered:?}");
        }
        assert_eq!(w.competitions()[0].round(), 0);
        let rows = table(&mut w, a);
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|r| r.qualifies && r.played == 0 && r.points == 0),
            "{rows:?}"
        );
        assert!(w.competitions()[0].entrants.iter().all(|e| !e.out));
    }

    #[test]
    fn a_two_player_cup_qualifies_both_and_plays_the_final() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        enter_all(&mut w, &[a, b], 1);
        let first = qualifier(&mut w, a, b, (1, 0));
        let second = qualifier(&mut w, a, b, (1, 1));
        assert!(!stage_moved(&first, a) && !stage_moved(&second, b));
        let rows = table(&mut w, b);
        assert_eq!(
            (rows[0].profile, rows[0].points, rows[0].won),
            (ProfileId(1), 4, 1)
        );
        assert_eq!(
            (rows[1].profile, rows[1].points, rows[1].drawn),
            (ProfileId(2), 1, 1)
        );

        // The third ends qualifying: level on points, b ahead on goal
        // difference, so b is the first seed and at home in the final.
        let last = qualifier(&mut w, b, a, (2, 0));
        for c in [a, b] {
            assert!(told(&last, c, |u| matches!(
                u,
                CompetitionUpdate::QualifyingEnded {
                    qualified: true,
                    ..
                }
            )));
            assert!(told(&last, c, |u| matches!(
                u,
                CompetitionUpdate::RoundStarting { round: 1, .. }
            )));
        }
        let record = &w.competitions()[0];
        assert_eq!(record.playoff, vec![ProfileId(2), ProfileId(1)]);
        assert_eq!(record.rounds[0], vec![Tie::new(ProfileId(2), ProfileId(1))]);
        assert_eq!(record.qualifying.len(), 3);
        // Qualifying is closed: another search is refused.
        let late = search(&mut w, a);
        assert!(sent(&late, a, |m| matches!(
            m,
            Message::Rejected {
                operation: Operation::QuickMatch,
                ..
            }
        )));

        let final_ = play(&mut w, b, Side::Away);
        assert!(told(&final_, a, |u| matches!(
            u,
            CompetitionUpdate::Ended { won: true, .. }
        )));
        assert!(w.competitions().is_empty());
        // The champion's bracket read after the end is the final's.
        let bracket = w.apply(Command::DescribeCompetition {
            conn: a,
            query: CompetitionQuery::Bracket,
        });
        assert!(
            sent(
                &bracket,
                a,
                |m| matches!(m, Message::Competition(CompetitionUpdate::Answer(x)) if matches!(x.as_ref(), CompetitionAnswer::Bracket(r) if r.champion() == Some(ProfileId(1))))
            ),
            "{bracket:?}"
        );

        // Finished, it is still there for the views a title asks for after
        // the final: the asker's own, and every champion.
        for view in [CompetitionView::Commendation, CompetitionView::Titleholders] {
            let (asker, records) = records(&mut w, a, 0, view);
            assert_eq!(asker, Some(ProfileId(1)));
            assert_eq!(records.len(), 1, "{view:?}");
            assert_eq!(records[0].champion(), Some(ProfileId(1)));
        }
        assert_eq!(
            records(&mut w, a, 1, CompetitionView::PlayoffResults)
                .1
                .len(),
            1
        );
        assert!(records(&mut w, a, 99, CompetitionView::PlayoffResults)
            .1
            .is_empty());
    }

    #[test]
    fn leaving_the_last_qualifying_room_keeps_a_qualifier_in_its_tie_room() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        enter_all(&mut w, &[a, b], 1);
        qualifier(&mut w, a, b, (1, 0));
        qualifier(&mut w, a, b, (1, 1));
        qualifier(&mut w, b, a, (2, 0));
        let tie = w.room_of(a).expect("seated in the final's room");
        assert_eq!(w.room_of(b), Some(tie));
        // Each client leaves the qualifying room it was in, after the World
        // has already moved it: answered, and still seated for the final.
        for c in [a, b] {
            let left = w.apply(Command::LeaveRoom { conn: c });
            assert!(
                sent(&left, c, |m| matches!(m, Message::RoomLeft { .. })),
                "{left:?}"
            );
            assert_eq!(w.room_of(c), Some(tie));
        }
        // So the final's notice barrier reaches the other player.
        let notice = w.apply(Command::SendNotice {
            conn: a,
            to: vec![profile(b)],
            data: "1".into(),
            channel: Default::default(),
        });
        assert!(
            sent(&notice, b, |m| matches!(m, Message::NoticeReceived { .. })),
            "{notice:?}"
        );
        // A second leave is a real one.
        w.apply(Command::LeaveRoom { conn: a });
        assert_eq!(w.room_of(a), None);
    }

    fn records(
        w: &mut World,
        conn: ConnId,
        compe: u32,
        view: CompetitionView,
    ) -> (Option<ProfileId>, Vec<CompetitionRecord>) {
        let out = w.apply(Command::DescribeCompetition {
            conn,
            query: CompetitionQuery::Records { compe, view },
        });
        out.effects
            .iter()
            .find_map(|e| match e {
                Effect::Send {
                    message: Message::Competition(CompetitionUpdate::Answer(a)),
                    ..
                } => match a.as_ref() {
                    CompetitionAnswer::Records { asker, records, .. } => {
                        Some((*asker, records.clone()))
                    }
                    _ => None,
                },
                _ => None,
            })
            .expect("records")
    }

    #[test]
    fn a_four_player_cup_sends_the_top_two_to_a_final() {
        let mut w = world();
        let c: Vec<ConnId> = (1..=4).map(|n| seat(&mut w, n)).collect();
        enter_all(&mut w, &c, 7);
        for _ in 0..QUALIFYING_MATCHES {
            qualifier(&mut w, c[0], c[1], (1, 0));
        }
        let mut last = Outcome::default();
        for i in 0..QUALIFYING_MATCHES {
            last = qualifier(&mut w, c[2], c[3], (2, 0));
            if i + 1 < QUALIFYING_MATCHES {
                assert!(!stage_moved(&last, c[0]), "qualifying is not over yet");
            }
        }
        for out in [c[1], c[3]] {
            assert!(told(&last, out, |u| matches!(
                u,
                CompetitionUpdate::QualifyingEnded {
                    qualified: false,
                    ..
                }
            )));
            assert!(!told(&last, out, |u| matches!(
                u,
                CompetitionUpdate::RoundStarting { .. }
            )));
        }
        for through in [c[0], c[2]] {
            assert!(told(&last, through, |u| matches!(
                u,
                CompetitionUpdate::QualifyingEnded {
                    qualified: true,
                    ..
                }
            )));
            assert!(told(&last, through, |u| matches!(
                u,
                CompetitionUpdate::RoundStarting { round: 1, .. }
            )));
        }
        let record = &w.competitions()[0];
        // Both winners have nine points; the better goal difference is home.
        assert_eq!(record.rounds[0], vec![Tie::new(ProfileId(3), ProfileId(1))]);
        assert_eq!(record.rounds_total(), 1);
        let out: Vec<i32> = record
            .entrants
            .iter()
            .filter(|e| e.out)
            .map(|e| e.profile.0)
            .collect();
        assert_eq!(out, [2, 4]);
        let rows = table(&mut w, c[1]);
        assert_eq!(
            rows.iter()
                .map(|r| (r.profile.0, r.qualifies))
                .collect::<Vec<_>>(),
            [(3, true), (1, true), (2, false), (4, false)]
        );

        let final_ = play(&mut w, c[2], Side::Home);
        assert!(told(&final_, c[2], |u| matches!(
            u,
            CompetitionUpdate::Ended { won: true, .. }
        )));
        assert!(told(&final_, c[0], |u| matches!(
            u,
            CompetitionUpdate::Ended { won: false, .. }
        )));
        assert!(
            w.competitions().is_empty(),
            "a decided competition is forgotten"
        );
        let saved = final_.events.iter().find_map(|e| match e {
            Event::CompetitionSaved {
                compe: 7,
                record: Some(r),
                ..
            } => Some(r),
            _ => None,
        });
        assert!(
            saved.is_some_and(|r| r.finished && r.champion().is_some()),
            "the end is stored as a finished record"
        );
    }

    /// A whole knockout, qualifying to champion, on each key-value title: eight
    /// entrants, four through to the playoff, two semi-finals and a final, each
    /// tie in a room of its own. The title only changes the lobby the
    /// connections sit in, which is the point: the World must not care.
    #[test]
    fn an_eight_player_cup_is_played_to_a_champion_on_every_key_value_title() {
        for title in [Title::Pes2011, Title::Pes2012, Title::Pes2013] {
            let mut w = world_for(title);
            let c: Vec<ConnId> = (1..=8).map(|n| seat_as(&mut w, n, title)).collect();
            enter_all(&mut w, &c, 5);
            let last = qualify_in_pairs(&mut w, &c);
            // Winners of each pair have nine points; the four are through.
            for (i, conn) in c.iter().enumerate() {
                assert!(
                    told(&last, *conn, |u| matches!(
                        u,
                        CompetitionUpdate::QualifyingEnded { qualified, .. }
                            if *qualified == (i % 2 == 0)
                    )),
                    "{title:?} {i}"
                );
            }
            let record = w.competitions()[0].clone();
            assert_eq!(record.playoff.len(), 4, "{title:?}");
            assert_eq!(record.rounds_total(), 2, "{title:?}");
            let conn_of = |p: ProfileId| c[(p.0 - 1) as usize];

            // Semi-finals: every home player wins.
            let semis = record.rounds[0].clone();
            assert_eq!(semis.len(), 2);
            let mut last = Outcome::default();
            for tie in &semis {
                last = play(&mut w, conn_of(tie.home), Side::Home);
            }
            let winners: Vec<ProfileId> = semis.iter().map(|t| t.home).collect();
            for p in &winners {
                assert!(
                    told(&last, conn_of(*p), |u| matches!(
                        u,
                        CompetitionUpdate::RoundStarting { round: 2, .. }
                    )),
                    "{title:?}: the final is announced to {p:?}"
                );
            }
            let record = w.competitions()[0].clone();
            assert_eq!(record.rounds.len(), 2);
            assert_eq!(
                record.rounds[1],
                vec![Tie::new(winners[0], winners[1])],
                "{title:?}"
            );
            for tie in &semis {
                assert!(record.entrant(tie.away).unwrap().out);
            }

            // The final: the away player wins.
            let ended = play(&mut w, conn_of(winners[0]), Side::Away);
            assert!(
                told(&ended, conn_of(winners[1]), |u| matches!(
                    u,
                    CompetitionUpdate::Ended { won: true, .. }
                )),
                "{title:?}"
            );
            assert!(w.competitions().is_empty(), "{title:?}");
            assert_eq!(w.finished_competitions().len(), 1);
            assert_eq!(
                w.finished_competitions()[0].champion(),
                Some(winners[1]),
                "{title:?}"
            );
            // The title holder and the winner's commendation are served.
            let (_, holders) = records(&mut w, c[0], 0, CompetitionView::Titleholders);
            assert_eq!(holders.len(), 1);
            assert_eq!(holders[0].champion(), Some(winners[1]));

            // The record screens count it: both reached the final and entered,
            // only the champion won.
            for (p, won) in [(winners[0], 0), (winners[1], 1)] {
                let out = w.apply(Command::GetProfileDetail {
                    conn: conn_of(p),
                    profile: ProfileId(0),
                });
                let detail = out
                    .effects
                    .iter()
                    .find_map(|e| match e {
                        Effect::Send {
                            message: Message::ProfileDetail(d),
                            ..
                        } => Some(d.clone()),
                        _ => None,
                    })
                    .expect("a detail");
                assert_eq!(
                    detail.competitions,
                    crate::competition::CompetitionCounts {
                        entered: 1,
                        won,
                        knockout: 1
                    },
                    "{title:?} {p:?}"
                );
            }

            // A restart: a fresh World given the stored record serves the
            // same title holder and results.
            let stored = ended
                .events
                .iter()
                .find_map(|e| match e {
                    Event::CompetitionSaved {
                        record: Some(r), ..
                    } if r.finished => Some(r.clone()),
                    _ => None,
                })
                .expect("the final stores a finished record");
            let mut again = world_for(title);
            again.restore_finished_competitions([stored.clone()]);
            assert_eq!(again.finished_competitions(), &[stored]);
            let viewer = seat_as(&mut again, 1, title);
            let (_, holders) = records(&mut again, viewer, 0, CompetitionView::Titleholders);
            assert_eq!(holders.len(), 1, "{title:?}");
            assert_eq!(holders[0].champion(), Some(winners[1]), "{title:?}");
        }
    }

    #[test]
    fn a_qualifying_search_pairs_only_its_own_cup() {
        let mut w = world();
        let c: Vec<ConnId> = (31..=35).map(|n| seat(&mut w, n)).collect();
        enter_all(&mut w, &c[0..2], 1);
        enter_all(&mut w, &c[2..4], 2);
        let refused = search(&mut w, c[4]);
        assert!(sent(&refused, c[4], |m| matches!(
            m,
            Message::Rejected {
                operation: Operation::QuickMatch,
                ..
            }
        )));
        search(&mut w, c[0]);
        let other_cup = search(&mut w, c[2]);
        assert!(!sent(&other_cup, c[2], |m| matches!(
            m,
            Message::QuickMatchPaired { .. }
        )));
        let own_cup = search(&mut w, c[1]);
        assert!(sent(&own_cup, c[1], |m| matches!(
            m,
            Message::QuickMatchPaired { .. }
        )));
        // An ordinary search pairs with neither.
        let ordinary = w.apply(Command::QuickMatch {
            conn: c[4],
            criteria: QuickMatchCriteria::default(),
        });
        assert!(!sent(&ordinary, c[4], |m| matches!(
            m,
            Message::QuickMatchPaired { .. }
        )));
    }

    #[test]
    fn a_disconnect_after_a_qualifying_match_keeps_the_place() {
        let mut w = world();
        let c: Vec<ConnId> = (41..=44).map(|n| seat(&mut w, n)).collect();
        enter_all(&mut w, &c, 3);
        qualifier(&mut w, c[0], c[1], (0, 0));
        w.apply(Command::Disconnected { conn: c[0] });
        w.apply(Command::Disconnected { conn: c[2] });
        let left: Vec<i32> = w.competitions()[0]
            .entrants
            .iter()
            .map(|e| e.profile.0)
            .collect();
        assert_eq!(
            left,
            [41, 42, 44],
            "the player who had played keeps the place"
        );
        assert_eq!(w.competitions()[0].qualifying.len(), 1);
    }

    #[test]
    fn a_kept_place_survives_the_entering_connection() {
        let mut w = world();
        let c = seat(&mut w, 51);
        w.apply(Command::EnterCompetition {
            conn: c,
            compe: 9,
            capacity: 4,
            keep_places: true,
            ends_at: None,
        });
        w.apply(Command::Disconnected { conn: c });
        assert_eq!(w.competitions()[0].entrants.len(), 1);
        let back = seat(&mut w, 51);
        let asked = w.apply(Command::DescribeCompetition {
            conn: back,
            query: CompetitionQuery::Team(ProfileId(0)),
        });
        assert!(told(&asked, back, |u| matches!(
            u,
            CompetitionUpdate::Answer(a) if matches!(**a, CompetitionAnswer::Team { profile: ProfileId(51), .. })
        )));
    }

    #[test]
    fn a_league_draws_no_playoff_and_ends_at_its_time() {
        let mut w = world();
        let c: Vec<ConnId> = (61..=62).map(|n| seat(&mut w, n)).collect();
        for conn in &c {
            w.apply(Command::EnterCompetition {
                conn: *conn,
                compe: 7,
                capacity: 2,
                keep_places: true,
                ends_at: Some(5_000),
            });
            w.apply(Command::SetCompetitionTeam {
                conn: *conn,
                team: CompetitionTeam::default(),
            });
        }
        for _ in 0..QUALIFYING_MATCHES {
            qualifier(&mut w, c[0], c[1], (1, 0));
        }
        assert!(w.competitions()[0].playoff.is_empty(), "no playoff drawn");
        w.set_now(4_999);
        w.apply(Command::Tick);
        assert_eq!(w.competitions().len(), 1);
        w.set_now(5_000);
        let ended = w.apply(Command::Tick);
        assert!(w.competitions().is_empty());
        assert!(told(&ended, c[0], |u| matches!(
            u,
            CompetitionUpdate::Ended { won: true, .. }
        )));
        assert!(told(&ended, c[1], |u| matches!(
            u,
            CompetitionUpdate::Ended { won: false, .. }
        )));
    }

    #[test]
    fn a_withdrawal_gives_the_tie_away_and_a_restart_keeps_the_bracket() {
        let mut w = world();
        let c: Vec<ConnId> = (11..=18).map(|n| seat(&mut w, n)).collect();
        enter_all(&mut w, &c, 3);
        let drawn = qualify_in_pairs(&mut w, &c);
        assert!(told(&drawn, c[6], |u| matches!(
            u,
            CompetitionUpdate::RoundStarting { round: 1, .. }
        )));
        // Four winners level on everything, seeded in entry order: 11, 13,
        // 15, 17, drawn 1-4 and 2-3.
        assert_eq!(
            w.competitions()[0].rounds[0],
            vec![
                Tie::new(ProfileId(11), ProfileId(17)),
                Tie::new(ProfileId(13), ProfileId(15))
            ]
        );
        let left = w.apply(Command::Disconnected { conn: c[6] });
        assert!(told(&left, c[0], |u| matches!(
            u,
            CompetitionUpdate::MatchEnded {
                winner: ProfileId(11),
                draw: true,
                ..
            }
        )));

        // A new process from what was stored: nobody is connected.
        let mut again = world();
        again.restore_competitions(w.competitions());
        let (c13, c15) = (seat(&mut again, 13), seat(&mut again, 15));
        let back = again.apply(Command::EnterCompetition {
            conn: c13,
            compe: 3,
            capacity: 8,
            keep_places: false,
            ends_at: None,
        });
        assert!(told(&back, c13, |u| matches!(
            u,
            CompetitionUpdate::Entered {
                select_team: false,
                ..
            }
        )));
        again.apply(Command::EnterCompetition {
            conn: c15,
            compe: 3,
            capacity: 8,
            keep_places: false,
            ends_at: None,
        });
        let resumed = again.apply(Command::WatchCompetition { conn: c13 });
        assert!(told(&resumed, c13, |u| matches!(
            u,
            CompetitionUpdate::RoundStarting { round: 1, .. }
        )));
        let played = play(&mut again, c13, Side::Away);
        assert!(told(&played, c15, |u| matches!(
            u,
            CompetitionUpdate::MatchEnded {
                winner: ProfileId(15),
                ..
            }
        )));
        assert_eq!(
            again.competitions()[0].rounds[1],
            vec![Tie::new(ProfileId(11), ProfileId(15))]
        );
    }

    #[test]
    fn entry_is_refused_when_full_or_entered_elsewhere() {
        let mut w = world();
        let c: Vec<ConnId> = (21..=23).map(|n| seat(&mut w, n)).collect();
        w.apply(Command::EnterCompetition {
            conn: c[0],
            compe: 1,
            capacity: 2,
            keep_places: false,
            ends_at: None,
        });
        w.apply(Command::EnterCompetition {
            conn: c[1],
            compe: 1,
            capacity: 2,
            keep_places: false,
            ends_at: None,
        });
        let full = w.apply(Command::EnterCompetition {
            conn: c[2],
            compe: 1,
            capacity: 2,
            keep_places: false,
            ends_at: None,
        });
        assert!(told(&full, c[2], |u| matches!(
            u,
            CompetitionUpdate::Refused {
                reason: CompetitionRefusal::Full,
                ..
            }
        )));
        let other = w.apply(Command::EnterCompetition {
            conn: c[0],
            compe: 2,
            capacity: 2,
            keep_places: false,
            ends_at: None,
        });
        assert!(told(&other, c[0], |u| matches!(
            u,
            CompetitionUpdate::Refused {
                reason: CompetitionRefusal::InAnother,
                ..
            }
        )));
        w.apply(Command::WatchCompetition { conn: c[0] });
        let gone = w.apply(Command::LeaveCompetition { conn: c[1] });
        assert!(told(&gone, c[0], |u| matches!(
            u,
            CompetitionUpdate::PlayerCount { count: 1, .. }
        )));
    }

    #[test]
    fn seeds_meet_best_against_worst() {
        let p: Vec<ProfileId> = (1..=8).map(ProfileId).collect();
        let order: Vec<i32> = seeded(&p).iter().map(|p| p.0).collect();
        assert_eq!(order, [1, 8, 4, 5, 2, 7, 3, 6]);
        assert_eq!(seeded(&p[..2]), [ProfileId(1), ProfileId(2)]);
    }

    fn two_title_world() -> World {
        World::new([
            LobbyConfig {
                id: LobbyId(1),
                name: "Eleven".into(),
                capacity: 40,
                max_rooms: 16,
                type_code: LOBBY_TYPE_DEFAULT,
                title: Title::Pes2011,
            },
            LobbyConfig {
                id: LobbyId(2),
                name: "Twelve".into(),
                capacity: 40,
                max_rooms: 16,
                type_code: LOBBY_TYPE_DEFAULT,
                title: Title::Pes2012,
            },
        ])
    }

    fn enter(w: &mut World, conn: ConnId, compe: u32) -> Outcome {
        w.apply(Command::EnterCompetition {
            conn,
            compe,
            capacity: 2,
            keep_places: false,
            ends_at: None,
        })
    }

    #[test]
    fn each_title_has_its_own_copy_of_a_cup() {
        let mut w = two_title_world();
        let (a, b) = (
            seat_as(&mut w, 1, Title::Pes2011),
            seat_as(&mut w, 2, Title::Pes2011),
        );
        let (c, d) = (
            seat_as(&mut w, 3, Title::Pes2012),
            seat_as(&mut w, 4, Title::Pes2012),
        );
        enter(&mut w, a, 1);
        enter(&mut w, b, 1);
        // PES 2011's cup is full; PES 2012's copy of it is empty.
        let info = w.apply(Command::DescribeCompetition {
            conn: c,
            query: CompetitionQuery::Info(1),
        });
        let seen = info.effects.iter().find_map(|e| match e {
            Effect::Send {
                message: Message::Competition(CompetitionUpdate::Answer(a)),
                ..
            } => match a.as_ref() {
                CompetitionAnswer::Info(s) => Some(*s),
                _ => None,
            },
            _ => None,
        });
        assert_eq!(seen.map(|s| s.entrants), Some(0));
        let first = enter(&mut w, c, 1);
        assert!(told(&first, c, |u| matches!(
            u,
            CompetitionUpdate::Entered { compe: 1, .. }
        )));
        let second = enter(&mut w, d, 1);
        assert!(!told(&second, d, |u| matches!(
            u,
            CompetitionUpdate::Refused { .. }
        )));
        let all = w.competitions();
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|r| r.entrants.len() == 2 && r.compe == 1));
        let mut titles: Vec<_> = all.iter().map(|r| r.title()).collect();
        titles.sort();
        assert_eq!(titles, [Some(Title::Pes2011), Some(Title::Pes2012)]);
        // Names, teams and qualifying stay inside a title: PES 2012's two
        // play their qualifier and PES 2011's table does not move.
        for conn in [c, d] {
            w.apply(Command::SetCompetitionTeam {
                conn,
                team: team(conn.0 as u16),
            });
        }
        qualifier(&mut w, c, d, (1, 0));
        let rows = table(&mut w, a);
        assert!(rows.iter().all(|r| r.played == 0), "{rows:?}");
        let rows = table(&mut w, c);
        assert_eq!(rows.iter().map(|r| r.played).sum::<u32>(), 2);
    }

    #[test]
    fn drawn_qualifiers_do_not_hold_a_cup_up() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        enter_all(&mut w, &[a, b], 1);
        let mut last = Outcome::default();
        for _ in 0..QUALIFYING_MATCHES {
            last = qualifier(&mut w, a, b, (0, 0));
        }
        let rows = table(&mut w, a);
        assert!(
            rows.iter().all(|r| r.drawn == 3 && r.points == 3),
            "{rows:?}"
        );
        // Equal on every count, the table falls back to entry order, so the
        // playoff is drawn and the cup moves on.
        assert!(stage_moved(&last, a), "{last:?}");
        assert!(!w.competitions()[0].playoff.is_empty());
    }

    #[test]
    fn a_full_cup_with_a_played_match_closes_when_it_goes_idle() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        w.set_now(1_000);
        enter_all(&mut w, &[a, b], 1);
        qualifier(&mut w, a, b, (0, 0));
        assert!(w.competitions()[0].playoff.is_empty());
        w.set_now(1_000 + QUALIFYING_IDLE_SECS - 1);
        w.apply(Command::Tick);
        assert!(w.competitions()[0].playoff.is_empty(), "not yet idle");
        w.set_now(1_000 + QUALIFYING_IDLE_SECS);
        let closed = w.apply(Command::Tick);
        assert!(stage_moved(&closed, a), "{closed:?}");
        assert!(!w.competitions()[0].playoff.is_empty());
    }

    #[test]
    fn entrant_expiry_is_off_unless_the_operator_sets_it() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        w.set_now(1_000);
        enter_all(&mut w, &[a, b], 1);
        w.set_now(1_000 + 3 * 3600);
        w.apply(Command::Tick);
        assert_eq!(w.competitions()[0].entrants.len(), 2);
    }

    #[test]
    fn an_entrant_who_never_plays_loses_the_place_after_the_window() {
        let mut w = world();
        w.set_competition_entrant_expiry(Some(3600));
        let seats: Vec<ConnId> = (1..=5).map(|n| seat(&mut w, n)).collect();
        w.set_now(1_000);
        enter_all(&mut w, &seats[..4], 1);
        qualifier(&mut w, seats[0], seats[1], (1, 0));
        w.set_now(1_000 + 3599);
        w.apply(Command::Tick);
        assert_eq!(w.competitions()[0].entrants.len(), 4, "not yet");
        w.set_now(1_000 + 3600);
        let out = w.apply(Command::Tick);
        let left: Vec<_> = w.competitions()[0]
            .entrants
            .iter()
            .map(|e| e.profile)
            .collect();
        assert_eq!(left.len(), 2, "the two who played stay: {left:?}");
        assert!(told(&out, seats[2], |u| matches!(
            u,
            CompetitionUpdate::Ended { won: false, .. }
        )));
        assert!(out.events.iter().any(|e| matches!(
            e,
            Event::CompetitionSaved {
                record: Some(_),
                ..
            }
        )));
        // The freed places take new entrants.
        let again = w.apply(Command::EnterCompetition {
            conn: seats[4],
            compe: 1,
            capacity: 4,
            keep_places: false,
            ends_at: None,
        });
        assert!(told(&again, seats[4], |u| matches!(
            u,
            CompetitionUpdate::Entered { .. }
        )));
    }

    #[test]
    fn expiry_that_empties_a_cup_forgets_it() {
        let mut w = world();
        w.set_competition_entrant_expiry(Some(600));
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        w.set_now(1_000);
        enter_all(&mut w, &[a, b], 1);
        w.set_now(1_600);
        w.apply(Command::Tick);
        assert!(w.competitions().is_empty());
    }

    #[test]
    fn a_cup_with_nothing_to_rank_is_cancelled_when_idle() {
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        w.set_now(1_000);
        enter_all(&mut w, &[a, b], 1);
        w.set_now(1_000 + QUALIFYING_IDLE_SECS);
        let out = w.apply(Command::Tick);
        assert!(w.competitions().is_empty());
        assert!(told(&out, a, |u| matches!(
            u,
            CompetitionUpdate::Ended { won: false, .. }
        )));
        assert!(out.events.iter().any(|e| matches!(
            e,
            Event::CompetitionSaved { title, compe: 1, record: None } if title == "pes2013"
        )));
        // The cup takes entries again.
        let again = enter(&mut w, a, 1);
        assert!(told(&again, a, |u| matches!(
            u,
            CompetitionUpdate::Entered { .. }
        )));
    }

    #[test]
    fn an_operator_can_close_qualifying_or_reset_a_cup() {
        use crate::competition::CompetitionAdmin;
        let mut w = world();
        let (a, b) = (seat(&mut w, 1), seat(&mut w, 2));
        enter_all(&mut w, &[a, b], 1);
        // Nothing played: there is no table to close on.
        w.apply(Command::AdminCompetition {
            title: Title::Pes2013,
            compe: 1,
            action: CompetitionAdmin::CloseQualifying,
        });
        assert!(w.competitions()[0].playoff.is_empty());
        qualifier(&mut w, a, b, (2, 1));
        let closed = w.apply(Command::AdminCompetition {
            title: Title::Pes2013,
            compe: 1,
            action: CompetitionAdmin::CloseQualifying,
        });
        assert!(stage_moved(&closed, a));
        assert_eq!(w.competitions()[0].playoff.len(), 2);
        let reset = w.apply(Command::AdminCompetition {
            title: Title::Pes2013,
            compe: 1,
            action: CompetitionAdmin::Reset,
        });
        assert!(w.competitions().is_empty());
        assert!(told(&reset, b, |u| matches!(
            u,
            CompetitionUpdate::Ended { won: false, .. }
        )));
    }

    // --- competition match reports -----------------------------------

    use crate::competition_reports::{Refusal, Report as Rep, Verdict};

    /// A qualifying match brought to kickoff, as `qualifier` does, but not
    /// ended.
    fn kick_off(w: &mut World, home: ConnId, away: ConnId) {
        search(w, home);
        search(w, away);
        w.apply(Command::AcceptQuickMatch { conn: home });
        w.apply(Command::AcceptQuickMatch { conn: away });
        for report in [
            MatchReport::Sides {
                home: Some(profile(home)),
                away: Some(profile(away)),
                extras: Vec::new(),
            },
            MatchReport::Period(Period::FirstHalf),
        ] {
            w.apply(Command::ReportMatch {
                conn: home,
                report,
                at: 0,
            });
        }
    }

    fn end_match(w: &mut World, home: ConnId, goals: (u8, u8)) {
        for _ in 0..goals.0 {
            w.apply(Command::ReportMatch {
                conn: home,
                report: MatchReport::Goal { side: Side::Home },
                at: 0,
            });
        }
        for _ in 0..goals.1 {
            w.apply(Command::ReportMatch {
                conn: home,
                report: MatchReport::Goal { side: Side::Away },
                at: 0,
            });
        }
        w.apply(Command::ReportMatch {
            conn: home,
            report: MatchReport::Ended {
                reason: MatchEndReason::Normal,
            },
            at: 0,
        });
    }

    fn say(w: &mut World, conn: ConnId, report: Rep) {
        w.apply(Command::CompetitionReport { conn, report });
    }

    fn result(own: u32, other: u32) -> Rep {
        Rep::Result {
            own_points: own,
            team_slot: 0,
            other_points: other,
        }
    }

    fn pair() -> (World, ConnId, ConnId) {
        let mut w = world_for(Title::Pes6);
        let a = seat_as(&mut w, 1, Title::Pes6);
        let b = seat_as(&mut w, 2, Title::Pes6);
        enter_all(&mut w, &[a, b], 601);
        (w, a, b)
    }

    fn record(w: &World) -> CompetitionRecord {
        w.competitions().remove(0)
    }

    #[test]
    fn an_honest_two_sided_match_is_agreed_and_tallied() {
        let (mut w, a, b) = pair();
        kick_off(&mut w, a, b);
        say(&mut w, a, Rep::Goal { scorer: 9 });
        say(&mut w, a, Rep::Assist { slot: 4 });
        say(&mut w, a, Rep::Goal { scorer: 9 });
        say(&mut w, b, Rep::Goal { scorer: 7 });
        say(&mut w, b, Rep::Booking { slot: 3 });
        end_match(&mut w, a, (2, 1));
        say(&mut w, a, result(30, 10));
        say(&mut w, b, result(10, 30));
        let r = record(&w);
        assert_eq!(r.reports.len(), 1);
        assert_eq!(r.reports[0].verdict, Verdict::Agreed, "{:?}", r.reports[0]);
        let ta = r.tallies.totals(profile(a));
        assert_eq!((ta.goals, ta.assists, ta.matches), (2, 1, 1));
        assert_eq!(r.tallies.totals(profile(b)).yellows, 1);
    }

    #[test]
    fn a_score_the_goal_reports_contradict_is_disputed_and_not_counted() {
        let (mut w, a, b) = pair();
        kick_off(&mut w, a, b);
        say(&mut w, a, Rep::Goal { scorer: 9 });
        end_match(&mut w, a, (2, 0));
        say(&mut w, a, result(30, 10));
        say(&mut w, b, result(10, 30));
        let r = record(&w);
        assert_eq!(r.reports[0].verdict, Verdict::Disputed);
        assert!(r.reports[0].reason.contains("do not add up"));
        assert_eq!(r.tallies.totals(profile(a)).goals, 0);
        assert_eq!(r.tallies.totals(profile(a)).matches, 0);
    }

    #[test]
    fn a_forged_scorer_slot_rejects_the_record() {
        let (mut w, a, b) = pair();
        kick_off(&mut w, a, b);
        say(&mut w, a, Rep::Goal { scorer: 200 });
        end_match(&mut w, a, (0, 0));
        say(&mut w, a, result(20, 20));
        say(&mut w, b, result(20, 20));
        let r = record(&w);
        assert_eq!(r.reports[0].verdict, Verdict::Rejected);
        assert_eq!(r.reports[0].reason, Refusal::BadSlot.words());
        assert!(r.tallies.slots.is_empty());
    }

    #[test]
    fn reports_from_a_non_participant_are_logged_and_never_counted() {
        let mut w = world_for(Title::Pes6);
        let [a, b, c, d] = [1, 2, 3, 4].map(|n| seat_as(&mut w, n, Title::Pes6));
        enter_all(&mut w, &[a, b, c, d], 601);
        kick_off(&mut w, a, b);
        // c is in the cup but not in a's match.
        say(&mut w, c, Rep::Goal { scorer: 1 });
        let r = record(&w);
        assert_eq!(r.rejections.len(), 1);
        assert_eq!(r.rejections[0].why, Refusal::NotInMatch);
        end_match(&mut w, a, (0, 0));
        say(&mut w, a, result(20, 20));
        say(&mut w, b, result(20, 20));
        let r = record(&w);
        assert_eq!(r.reports[0].verdict, Verdict::Agreed);
        assert_eq!(r.tallies.totals(profile(c)).goals, 0);
    }

    #[test]
    fn a_flood_of_goal_reports_cannot_inflate_a_tally() {
        let (mut w, a, b) = pair();
        kick_off(&mut w, a, b);
        for _ in 0..200 {
            say(&mut w, a, Rep::Goal { scorer: 1 });
        }
        end_match(&mut w, a, (1, 0));
        say(&mut w, b, result(10, 30));
        w.set_now(1_000);
        w.apply(Command::Tick);
        let r = record(&w);
        assert_eq!(r.reports[0].verdict, Verdict::Rejected);
        assert_eq!(r.tallies.totals(profile(a)).goals, 0);
        assert!(r.reports[0].home.goals() <= crate::competition_reports::MAX_GOALS);
    }

    #[test]
    fn an_operator_can_accept_a_disputed_record() {
        let (mut w, a, b) = pair();
        kick_off(&mut w, a, b);
        say(&mut w, a, Rep::Goal { scorer: 9 });
        end_match(&mut w, a, (2, 0));
        say(&mut w, a, result(30, 10));
        say(&mut w, b, result(10, 30));
        let key = (Title::Pes6, 601);
        w.apply(Command::AdminCompetition {
            title: key.0,
            compe: key.1,
            action: crate::competition::CompetitionAdmin::AcceptReport(1),
        });
        let r = record(&w);
        assert_eq!(r.reports[0].verdict, Verdict::Agreed);
        assert!(r.reports[0].by_operator);
        assert_eq!(r.tallies.totals(profile(a)).goals, 1);
    }
}
