//! Finished matches becoming records, and the reads that report them.
//!
//! A child of `world` so it reaches the World's own state. Both eras end
//! their matches through [`World::conclude`], so a fixed-binary match and a
//! key-value one are counted by the same rule; see [`crate::records`].

use super::World;
use crate::command::{Event, MatchEndReason, Message, Outcome};
use crate::ids::{ConnId, MatchId, ProfileId, RoomId};
use crate::model::{MatchState, Period, Profile, Side};
use crate::records::{
    MatchRecord, MatchSide, PlayerRecord, Ranking, RecordView, Records, HISTORY_LEN,
};
use crate::standings::{DivisionReport, DivisionView, ResultLine, SeasonMatch};

impl World {
    /// A finished match as history keeps it, from the room's match state.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn match_record(
        &self,
        match_id: MatchId,
        date: i64,
        played: &MatchState,
        (home, away): (ProfileId, ProfileId),
        winner: Option<Side>,
        reason: MatchEndReason,
        abandoned_by: Option<ProfileId>,
        ranked: bool,
    ) -> MatchRecord {
        let side =
            |profile: ProfileId, team: Option<u16>, goals: [u8; crate::model::PERIODS]| MatchSide {
                profile,
                name: self.current_name(profile),
                team,
                goals,
                progress: None,
            };
        MatchRecord {
            match_id,
            date,
            home: side(home, played.home_team, played.home_goals.0),
            away: side(away, played.away_team, played.away_goals.0),
            winner,
            reason,
            abandoned_by,
            last_period: if played.state == super::RESULT_SENT {
                Period::FirstHalf
            } else {
                Period::from_match_state(played.state)
            },
            duration: 0,
            started_at: 0,
            extras: played.extras.clone(),
            ranked,
            coop: None,
            season: 0,
            extra: None,
        }
    }

    /// The name a profile is playing under now, or failing that the last one
    /// this World knew it by.
    pub(super) fn current_name(&self, profile: ProfileId) -> String {
        self.sessions
            .values()
            .flat_map(|s| s.profiles.iter())
            .find(|p| p.id == profile)
            .map(|p| p.name.as_str().to_string())
            .unwrap_or_else(|| self.records.name_of(profile))
    }

    /// Close the fixed-binary season: see [`crate::records::Records::close_season`].
    /// Every connected copy of a placed profile shows its fresh counts.
    pub(super) fn on_close_season(&mut self) -> Outcome {
        let season = self.records.season();
        let rows = self.records.close_season();
        let placed: Vec<ProfileId> = rows.iter().map(|r| r.profile).collect();
        self.refresh_stats(&placed);
        Outcome::default().with_event(Event::SeasonClosed {
            season,
            rows,
            closed_at: self.now,
        })
    }

    /// [`Event::MatchEndedEarly`] for a match between these profiles, named
    /// from their live sessions. `None` when neither is online, since the
    /// title is then unknown; a player who left a moment ago is the usual
    /// case, so the caller builds the event before removing the session where
    /// it can.
    pub(super) fn ended_early(
        &self,
        room: RoomId,
        home: Option<ProfileId>,
        away: Option<ProfileId>,
        kicked_off: bool,
    ) -> Option<Event> {
        let find = |p: Option<ProfileId>| {
            let p = p?;
            let s = self.sessions.values().find(|s| s.active == Some(p))?;
            Some((s.title, s.active_profile()?.name.as_str().to_owned()))
        };
        let (h, a) = (find(home), find(away));
        let title = h.as_ref().or(a.as_ref())?.0;
        let name = |x: Option<(pes_proto::Title, String)>| x.map(|x| x.1).unwrap_or_default();
        Some(Event::MatchEndedEarly {
            room,
            title: title.as_str().to_owned(),
            home: name(h),
            away: name(a),
            kicked_off,
        })
    }

    /// Count a finished match and say so: `Event::MatchCompleted`, then
    /// `Event::MatchAbandoned` for whoever walked out of it. Returns the events
    /// and each player's line for the result screen.
    ///
    /// In that order so storage has the match's row before it is told who
    /// abandoned it. The rating and division outcome is worked out first and
    /// travels in the record, so storage copies it rather than recomputing it
    /// (see [`crate::standings`]).
    pub(super) fn conclude(
        &mut self,
        room: RoomId,
        mut record: MatchRecord,
    ) -> (Vec<Event>, Vec<ResultLine>) {
        let before: Vec<(ProfileId, u32, u32)> = record
            .participants()
            .into_iter()
            .map(|p| {
                let s = self.records.stats(p);
                (p, s.fixed_points(), s.current_rating())
            })
            .collect();
        self.records.progress(&mut record);
        record.season = self.records.season();
        let (match_id, home, away) = (record.match_id, record.home.profile, record.away.profile);
        let score = (
            record.home.total().min(255) as u8,
            record.away.total().min(255) as u8,
        );
        let abandoned_by = record.abandoned_by;
        let reason = record.reason;
        let (home_name, away_name) = (record.home.name.clone(), record.away.name.clone());
        let captain_lines = [Side::Home, Side::Away].map(|side| {
            let s = record.side(side);
            (
                side,
                s.profile,
                s.team,
                s.progress,
                record.finish(side),
                true,
            )
        });
        // The side's other players take its result too (the same rule as
        // `Records::apply`): the side's team and finish, their own rating.
        // CHOSEN: a line shows the side's league points, and moves the rating
        // only where the side played at a shared one.
        let extra_lines = record
            .extras
            .iter()
            .filter(|(p, _)| *p != crate::records::COM)
            .map(|(p, side)| {
                let s = record.side(*side);
                (*side, *p, s.team, s.progress, record.finish(*side), false)
            });
        let sides: Vec<_> = captain_lines.into_iter().chain(extra_lines).collect();
        let everyone = record.participants();
        if self.maintenance {
            self.maintenance_kick.extend(everyone.iter().copied());
        }
        let ranked = record.ranked;
        // A co-op match writes no rating line (the match against the COM has
        // no opponent to rate against). PES 2013 and PES 2014 keep an
        // unranked match without lines on purpose (their pushes list the
        // players by id alone, `pes2013_match`); PES 2015 and later push the
        // rating on both sides, so they need the player's own.
        let show_rating = record.coop.is_none()
            && self
                .title_of_profile(home)
                .or(self.title_of_profile(away))
                .is_some_and(|t| {
                    use pes_proto::Title::*;
                    matches!(
                        t,
                        Pes2015 | Pes2016 | Pes2017 | Pes2018 | Pes2019 | Pes2020 | Pes2021
                    )
                });
        self.records.record(record.clone());
        // Where each player stands now the match is counted, beside where
        // they stood before it.
        if let Some(extra) = record.extra.as_mut() {
            extra.after = before
                .iter()
                .map(|(p, points, rating)| {
                    let s = self.records.stats(*p);
                    crate::records::PlayerAfter {
                        profile: *p,
                        points: s.fixed_points(),
                        rating: s.current_rating(),
                        points_diff: i64::from(s.fixed_points()) - i64::from(*points),
                        rating_diff: i64::from(s.current_rating()) - i64::from(*rating),
                    }
                })
                .collect();
        }
        let mut events = vec![Event::MatchCompleted {
            match_id,
            home,
            away,
            score,
            record: Some(Box::new(record)),
        }];
        if let Some(by) = abandoned_by {
            self.records.abandoned(by);
            events.push(Event::MatchAbandoned { match_id, room, by });
        }
        if !matches!(reason, crate::command::MatchEndReason::Normal) {
            if let Some(title) = self.title_of_profile(home).or(self.title_of_profile(away)) {
                events.push(Event::MatchEndedEarly {
                    room,
                    title: title.as_str().to_owned(),
                    home: home_name,
                    away: away_name,
                    kicked_off: true,
                });
            }
        }
        if ranked {
            events.extend(self.cup_match(home, away, (u32::from(score.0), u32::from(score.1))));
        }
        self.refresh_stats(&everyone);
        let lines = sides
            .into_iter()
            .filter_map(|(side, profile, team, progress, finish, captain)| {
                let stats = self.records.stats(profile);
                // An unranked match moves nothing, but its result screen still
                // shows where the player stands, so the line says the rating
                // did not change instead of leaving the era to guess the
                // starting rating.
                let progress = if captain || progress.is_some_and(|p| p.shared) {
                    progress
                } else {
                    // Another player of the side: the side's points, this
                    // player's own rating, which a ranked match leaves alone.
                    let rating = stats.current_rating();
                    progress.map(|p| crate::standings::Progress {
                        rating_before: rating,
                        rating_after: rating,
                        standing: stats.standing,
                        ..p
                    })
                };
                let progress = progress.or_else(|| {
                    if !show_rating {
                        return None;
                    }
                    let rating = stats.current_rating();
                    Some(crate::standings::Progress {
                        finish: finish?,
                        rating_before: rating,
                        rating_after: rating,
                        points: 0,
                        standing: stats.standing,
                        shared: false,
                        ladder_delta: 0,
                    })
                })?;
                Some(ResultLine {
                    profile,
                    side,
                    team,
                    progress,
                    stats,
                })
            })
            .collect();
        (events, lines)
    }

    /// Bring every connected copy of these profiles up to date with their
    /// records, so whatever renders a profile next shows the new numbers.
    pub(super) fn refresh_stats(&mut self, profiles: &[ProfileId]) {
        let records = &self.records;
        let hide_stats = self.hide_stats;
        for session in self.sessions.values_mut() {
            let hide = hide_stats && session.title.spec().lobby_player_records;
            for p in session
                .profiles
                .iter_mut()
                .filter(|p| profiles.contains(&p.id))
            {
                World::with_record(records, hide, p);
            }
        }
    }

    /// The profile a read names, with zero meaning the requester's own.
    fn named_or_own(&self, conn: ConnId, profile: ProfileId) -> ProfileId {
        if profile == ProfileId(0) {
            self.profile_of(conn).map(|p| p.id).unwrap_or(profile)
        } else {
            profile
        }
    }

    pub(super) fn on_get_player_record(
        &mut self,
        conn: ConnId,
        profile: ProfileId,
        view: RecordView,
    ) -> Outcome {
        let profile = self.named_or_own(conn, profile);
        let matches: Vec<MatchRecord> = self
            .records
            .history(profile)
            .into_iter()
            .take(HISTORY_LEN)
            .collect();
        let record = PlayerRecord {
            view,
            profile,
            name: if profile == ProfileId(0) {
                String::new()
            } else {
                self.current_name(profile)
            },
            stats: self.records.stats(profile),
            rank: self
                .records
                .rank_of_in(profile, self.rank_order(conn), self.rank_pool(conn)),
            matches: matches.clone(),
            names: matches
                .iter()
                .flat_map(|m| m.extras.iter().map(|(p, _)| *p))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .map(|p| (p, self.current_name(p)))
                .collect(),
        };
        Outcome::send(conn, Message::PlayerRecord(Box::new(record)))
    }

    /// The score of the match in the requester's room. The World knows the
    /// goals a title reports during play (PES 2013) and the teams a result
    /// names; a title that reports only the final result (PES 2021) shows
    /// zeros until the result is in.
    pub(super) fn on_get_room_score(&mut self, conn: ConnId) -> Outcome {
        let score = self.room_of(conn).and_then(|(lobby, room)| {
            let m = &self.lobby(lobby)?.room(room)?.match_state;
            Some(Box::new(crate::command::RoomScore {
                home_team: m.home_team,
                away_team: m.away_team,
                home_goals: m.home_goals,
                away_goals: m.away_goals,
            }))
        });
        Outcome::send(conn, Message::RoomScore(score))
    }

    /// The order a title's own ranking reads, for the rank a record or a
    /// profile shows beside it.
    ///
    /// PES 2013 ranks by rating: its help text says Ranking Match results
    /// "affect your Rating which are reflected on your overall Online
    /// Ranking", and its ranking screen asks for the rating order unless the
    /// player sorts it (READ, `pes_era_keyvalue::match_records::ranking_query`).
    /// Every other title keeps the points order (CHOSEN).
    pub(super) fn rank_order(&self, conn: ConnId) -> crate::records::RankOrder {
        match self.sessions.get(&conn).map(|s| s.title) {
            Some(pes_proto::Title::Pes2013) => crate::records::RankOrder::Rating,
            _ => crate::records::RankOrder::Points,
        }
    }

    /// The ranking pool of the asker's title: every ranking, rank and
    /// division table a client reads counts only players of its own title
    /// (see [`crate::records::ranking_pool`]).
    pub(super) fn rank_pool(&self, conn: ConnId) -> Option<&'static str> {
        self.sessions
            .get(&conn)
            .map(|s| crate::records::ranking_pool(s.title.as_str()))
    }

    pub(super) fn on_get_ranking(
        &mut self,
        conn: ConnId,
        from: u32,
        count: u32,
        around: Option<ProfileId>,
        order: crate::records::RankOrder,
    ) -> Outcome {
        let ranked = self.records.ranking_in(order, self.rank_pool(conn));
        // Chosen: the page the key-value clients ask for (`MAX_RANKING_PAGE`,
        // 100), so a request naming a larger count cannot have the whole
        // ranking copied into one reply.
        let ranking = Ranking::page(&ranked, from, count, around, |p| self.current_name(p));
        Outcome::send(conn, Message::Ranking(Box::new(ranking)))
    }

    /// The people in each quick match mode among the asker's own title.
    ///
    /// A quick match room counts from the moment a search holds a seat in it
    /// until it is closed, so a pairing being played counts as well as one
    /// waiting. Two-a-side is a search with local guests or one for four
    /// consoles; a console with a guest is two people.
    pub(super) fn on_get_quick_match_numbers(&mut self, conn: ConnId) -> Outcome {
        let title = self.sessions.get(&conn).map(|s| s.title);
        let mut numbers = crate::command::QuickMatchNumbers::default();
        for room in self.lobbies.iter().flat_map(|l| l.rooms.iter()) {
            let Some(criteria) = room.quick_match else {
                continue;
            };
            let mut consoles: Vec<ConnId> = room.reserved.clone();
            for c in &room.occupants {
                if !consoles.contains(c) {
                    consoles.push(*c);
                }
            }
            let consoles = consoles
                .iter()
                .filter(|c| self.sessions.get(c).map(|s| s.title) == title)
                .count() as u32;
            let guests = criteria.mode & crate::model::GUEST_SEARCH != 0;
            let two_a_side = guests || criteria.mode & crate::model::FOUR_PLAYER_SEARCH != 0;
            let people = consoles * if guests { 2 } else { 1 };
            match (criteria.unranked, two_a_side) {
                (false, false) => numbers.rank_1vs1 += people,
                (false, true) => numbers.rank_2vs2 += people,
                (true, true) => numbers.free_2vs2 += people,
                (true, false) => {}
            }
        }
        Outcome::send(conn, Message::QuickMatchNumbers(numbers))
    }

    pub(super) fn on_get_division(
        &mut self,
        conn: ConnId,
        profile: ProfileId,
        view: DivisionView,
    ) -> Outcome {
        let profile = self.named_or_own(conn, profile);
        let stats = self.records.stats(profile);
        let standing = self.records.standing(profile);
        // The season under way is the matches whose standing afterwards still
        // belongs to it: same season, and not the match that ended the last
        // one, which leaves a standing with nothing played.
        let mut season: Vec<SeasonMatch> = self
            .records
            .history(profile)
            .iter()
            .filter_map(|m| {
                let side = m.side_of(profile)?;
                let progress = m.side(side).progress?;
                let current = progress.standing.season == standing.season
                    && progress.standing.season_played > 0;
                current.then(|| {
                    let them = m.side(side.other());
                    SeasonMatch {
                        points: progress.points,
                        side,
                        opponent_name: them.name.clone(),
                        opponent_team: them.team,
                        home_score: m.home.total(),
                        away_score: m.away.total(),
                        finish: progress.finish,
                    }
                })
            })
            .take(standing.season_played as usize)
            .collect();
        season.reverse();
        let table = self
            .records
            .division_table(standing.division, self.rank_pool(conn));
        let rank = match table.iter().position(|(p, _)| *p == profile) {
            Some(i) => i as u32 + 1,
            // An unplaced player has earned nothing yet, so sits below
            // everyone placed in the start division.
            None => table.len() as u32 + 1,
        };
        let report = DivisionReport {
            view,
            profile,
            name: if profile == ProfileId(0) {
                String::new()
            } else {
                self.current_name(profile)
            },
            standing,
            rules: self.records.division_rules(),
            stats,
            season,
            rank,
        };
        Outcome::send(conn, Message::Division(Box::new(report)))
    }
}

impl Records {
    /// Lay this profile's record over a copy of it.
    ///
    /// `games` and `disconnects` are the fixed-binary era's two counters of
    /// the same things; each keeps the larger of what the profile arrived
    /// with and what the record says, so a count an identity provider
    /// supplied is never lowered by a record that started later. `points`
    /// follows the same rule with the league points
    /// ([`crate::records::PlayerStats::points`]).
    ///
    /// `rating` is replaced once the player has a rated match and left as it
    /// arrived before then. A fixed-binary profile record shows zero for a new
    /// player (observed, a captured PES6 server), which is what an untouched
    /// profile carries; the key-value readers show
    /// [`crate::standings::START_RATING`] for the same player through
    /// [`crate::records::PlayerStats::current_rating`].
    pub fn overlay(&self, profile: &mut Profile) {
        let stats = self.stats(profile.id);
        profile.stats = stats;
        profile.games = profile
            .games
            .max(stats.played.min(u32::from(u16::MAX)) as u16);
        profile.disconnects = profile
            .disconnects
            .max(stats.disconnects.min(u32::from(u16::MAX)) as u16);
        profile.points = profile.points.max(stats.points());
        profile.play_seconds = profile.play_seconds.max(stats.play_seconds);
        if stats.rating != 0 {
            profile.rating = stats.rating.min(u32::from(u16::MAX)) as u16;
        }
    }
}
