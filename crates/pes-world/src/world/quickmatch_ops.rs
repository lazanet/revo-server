//! Recording a paired fixed-binary quick match.
//!
//! A PES6 quick match is played by two clients that are never in a room: the
//! pairing reserves both of them a seat in a room the World opened for the
//! search ([`World::take_quick_match_seat`]), and `0x6031` tells each client
//! its opponent. This module gives that match an identity so the reports the
//! two clients make while playing it have somewhere to go, and records the
//! result the way a room match is recorded.
//!
//! OBSERVED, from the client (the PES6 dump, `0xb6fa10`-`0xb6fcb0` for the
//! senders, `0xa55a00`-`0xa63a15` for their callers, `0xb6dd00` for the result
//! parser): each quick match report is the same body as a room match report
//! with a different id. The client holds both senders and picks by a mode
//! number (`0xa521b0() == 5` is the quick match path). So the reports map onto
//! the room match's commands and the result table is the room match's `0x4384`
//! table on `0x60d1`.
//!
//! READ (2026-10-02): only the client in participant slot 0 reports goals and
//! match states, and a goal's side byte is 0 for slot 0's side whichever
//! client scored. The goal handler `0xa64250` counts the byte into its own
//! and its opponent's tally the opposite way round on the two clients, and
//! sends only where the client's slot index (`0x3a8d3b8`) equals the reporter
//! index, which `0xa622c0` sets to 0. See `docs/pes5-pes6-parity.md`.
//!
//! CHOSEN: the first seat holder is home. The seat byte of `0x6031` puts the
//! first seat holder in the first match slot (READ, `0xa7f020`), which is
//! slot 0, the reporter, so a goal byte of 0 is that player's.

use super::World;
use crate::command::{Event, Message, Outcome, QuickMatchReport};
use crate::ids::{ConnId, LobbyId, ProfileId, RoomId};
use crate::model::{MatchPhase, MatchState, Period, Side};

impl World {
    /// The room a paired quick match is played in, for a connection holding a
    /// seat in it. `None` before a pairing and after the seat is released.
    pub(super) fn quick_match_room(&self, conn: ConnId) -> Option<(LobbyId, RoomId)> {
        let s = self.sessions.get(&conn)?;
        let (lobby, room) = (s.lobby?, s.quick_match?);
        let r = self.lobby(lobby)?.room(room)?;
        (r.paired && r.reserved.contains(&conn)).then_some((lobby, room))
    }

    /// Give the pairing a match to record, once, from the two seats in the
    /// order they were taken. Nothing when there is not a full pairing or a
    /// match already exists.
    fn begin_quick_match(&mut self, lobby: LobbyId, room: RoomId) -> Vec<Event> {
        let (home, away) = {
            let Some(r) = self.lobby(lobby).and_then(|l| l.room(room)) else {
                return Vec::new();
            };
            // A seat that has already gone back to the menu (`exits`) ends
            // the pairing: a report after that starts nothing new.
            if r.match_id.is_some()
                || r.match_state.phase != MatchPhase::Idle
                || r.reserved.len() != 2
                || !r.exits.is_empty()
            {
                return Vec::new();
            }
            let profiles: Vec<ProfileId> = r
                .reserved
                .iter()
                .filter_map(|c| {
                    self.sessions
                        .get(c)
                        .and_then(|s| s.active_profile())
                        .map(|p| p.id)
                })
                .collect();
            let [home, away] = profiles[..] else {
                return Vec::new();
            };
            (home, away)
        };
        let match_id = crate::ids::MatchId(self.next_match_id);
        self.next_match_id += 1;
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            r.match_id = Some(match_id);
            r.match_state = MatchState {
                phase: MatchPhase::TeamSelect,
                home: Some(home),
                away: Some(away),
                ..MatchState::default()
            };
            r.ready.clear();
            r.exits.clear();
            r.last_result.clear();
        }
        vec![Event::MatchStarted {
            match_id,
            room,
            home,
            away,
        }]
    }

    /// Which side a seat holder plays: the first seat is home.
    fn quick_match_side(&self, lobby: LobbyId, room: RoomId, conn: ConnId) -> Option<Side> {
        let r = self.lobby(lobby)?.room(room)?;
        match r.reserved.iter().position(|c| *c == conn)? {
            0 => Some(Side::Home),
            _ => Some(Side::Away),
        }
    }

    /// One report from a quick match client. Always answered: an unpaired
    /// connection, or a report that changes nothing, still gets its
    /// acknowledgement, because a client that sent a report waits for it.
    pub(super) fn on_report_quick_match(
        &mut self,
        conn: ConnId,
        report: QuickMatchReport,
    ) -> Outcome {
        let ack = Outcome::send(conn, Message::QuickMatchReported(report));
        // Leaving is not a report on a match, so it must not open one: a
        // pairing nobody has reported on yet has no match record to end.
        match report {
            QuickMatchReport::Exit => return ack.merged(self.release_quick_match(conn)),
            QuickMatchReport::SetupLeft => return ack.merged(self.abandon_quick_match_setup(conn)),
            _ => {}
        }
        let Some((lobby, room)) = self.quick_match_room(conn) else {
            return ack;
        };
        let events = self.begin_quick_match(lobby, room);
        let Some(side) = self.quick_match_side(lobby, room, conn) else {
            return ack;
        };
        let now = self.now;
        let mut outcome = ack;
        outcome.events.extend(events);

        let mut finish = false;
        let mut abandon = false;
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return outcome;
        };
        match report {
            QuickMatchReport::TeamSelected { team } => {
                if r.match_state.phase == MatchPhase::TeamSelect {
                    match side {
                        Side::Home => r.match_state.home_team = Some(team),
                        Side::Away => r.match_state.away_team = Some(team),
                    }
                }
            }
            QuickMatchReport::TeamsSelected { home, away } => {
                if r.match_state.phase == MatchPhase::TeamSelect {
                    r.match_state.home_team = Some(home);
                    r.match_state.away_team = Some(away);
                }
            }
            QuickMatchReport::Ready { state } => {
                r.ready.retain(|c| *c != conn);
                if state == READY {
                    r.ready.push(conn);
                }
                // Both players ready after team selection is the kickoff. The
                // observed match sent a ready from each, 30 seconds after the
                // teams, and nothing else marks the start: no state report was
                // sent in it.
                let everyone_ready = r.reserved.iter().all(|c| r.ready.contains(c));
                if r.match_state.phase == MatchPhase::TeamSelect && everyone_ready {
                    r.match_state.phase = MatchPhase::Playing;
                    r.kicked_off_at = now;
                }
            }
            QuickMatchReport::State { playing, state } => {
                // State 0 is "not started" and neither starts nor ends a match.
                if state != 0 {
                    if playing && r.match_state.phase == MatchPhase::TeamSelect {
                        r.match_state.phase = MatchPhase::Playing;
                        r.kicked_off_at = now;
                    }
                    finish = !playing && r.match_state.phase == MatchPhase::Playing;
                    r.match_state.state = state;
                }
            }
            QuickMatchReport::Goal { side: scored } => {
                if r.match_state.phase == MatchPhase::Playing {
                    let period = r.match_state.current_period();
                    match scored {
                        Side::Home => r.match_state.home_goals.add(period),
                        Side::Away => r.match_state.away_goals.add(period),
                    }
                }
            }
            QuickMatchReport::ShootoutGoal { side: scored } => {
                if r.match_state.phase == MatchPhase::Playing {
                    match scored {
                        Side::Home => r.match_state.home_goals.add(Period::Penalties),
                        Side::Away => r.match_state.away_goals.add(Period::Penalties),
                    }
                }
            }
            QuickMatchReport::GoalBy {
                side: scored,
                player,
                own_goal,
            } => {
                if r.match_state.phase == MatchPhase::Playing {
                    let m = &mut r.match_state;
                    let period = m.current_period();
                    match scored {
                        Side::Home => m.home_goals.add(period),
                        Side::Away => m.away_goals.add(period),
                    }
                    m.goals_scored.push(crate::model::GoalScored {
                        side: scored,
                        period,
                        clock: m.clock,
                        player,
                        own_goal,
                    });
                }
            }
            QuickMatchReport::SetupLeft | QuickMatchReport::Exit => {
                unreachable!("answered before the match is looked up")
            }
            QuickMatchReport::LinkLost => {
                // As a room's lag-out. Before kickoff the setup cannot finish,
                // so the pairing goes back to waiting for its match; during
                // play the reporter is marked as having left abnormally, and
                // the match is neither scored nor charged to anyone here. Who
                // dropped is told by a closed connection (`release_quick_match`),
                // not by this report: the one observed sender was the player
                // who stayed.
                if r.match_state.phase == MatchPhase::Playing {
                    r.exits.retain(|(c, _)| *c != conn);
                    r.exits.push((conn, true));
                } else if r.match_state.phase == MatchPhase::TeamSelect {
                    // The setup cannot finish without the link, and the
                    // other player is told so; see
                    // [`World::abandon_quick_match_setup`].
                    abandon = true;
                }
            }
        }
        // The ready byte to the other player, as a room's goes to the rest of
        // the room (`0x4371`): READ, the PES6 client's `0x6072` parser
        // (`0xb6f8e0`) reads a u32 profile id and a u8 and writes the byte
        // into that participant's slot (`+0x8ec`), the same body `0x4371`
        // carries.
        if let QuickMatchReport::Ready { state } = report {
            if let Some(profile) = self.sessions.get(&conn).and_then(|s| s.active) {
                let others = self.quick_match_others(lobby, room, conn);
                outcome = outcome.with_broadcast(
                    others,
                    Message::QuickMatchReadyChanged {
                        profile,
                        code: state,
                    },
                );
            }
        }
        if finish {
            if let Some((events, _)) = self.finish_match(lobby, room, None) {
                outcome.events.extend(events);
            }
        }
        if abandon {
            outcome = outcome.merged(self.abandon_quick_match_setup(conn));
        }
        outcome
    }

    /// A quick match client is back at its menu and asks what the match did
    /// to its player. The first to ask closes the match out, as a room's first
    /// return does; both are answered with the same table. Once both have
    /// asked, both seats are released and the search room goes.
    pub(super) fn on_end_quick_match(&mut self, conn: ConnId) -> Outcome {
        let empty = Message::QuickMatchEnded {
            participants: Vec::new(),
            lines: Vec::new(),
        };
        let Some((lobby, room)) = self.quick_match_room(conn) else {
            return Outcome::send(conn, empty);
        };
        let mut events = self.begin_quick_match(lobby, room);
        let mut left_behind = Vec::new();

        let (phase, abnormal_both) = {
            let Some(r) = self.lobby(lobby).and_then(|l| l.room(room)) else {
                return Outcome::send(conn, empty);
            };
            (
                r.match_state.phase,
                r.exits.iter().filter(|(_, abnormal)| *abnormal).count() >= 2,
            )
        };
        match phase {
            // Both players lost each other: a match both left abnormally is
            // disregarded (inferred), so nothing is recorded.
            MatchPhase::Playing if abnormal_both => {
                if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                    r.match_state.phase = MatchPhase::Finished;
                    r.match_id = None;
                }
            }
            MatchPhase::Playing => {
                if let Some((e, _)) = self.finish_match(lobby, room, None) {
                    events.extend(e);
                }
            }
            // Coming back from a pre-match screen abandons the setup;
            // recording it would store a 0-0 nobody played. The other player
            // is still on those screens and is told.
            MatchPhase::TeamSelect => {
                let abandoned = self.abandon_quick_match_setup(conn);
                events.extend(abandoned.events);
                left_behind = abandoned.effects;
            }
            _ => {}
        }

        let (participants, lines, everyone_done, seats) = {
            let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
                return Outcome::send(conn, empty);
            };
            r.exits.retain(|(c, _)| *c != conn);
            // The marker for "has asked" is a normal exit; abnormal ones
            // belong to link reports and were cleared with the line above.
            r.exits.push((conn, false));
            let participants: Vec<ProfileId> = r
                .match_state
                .home
                .into_iter()
                .chain(r.match_state.away)
                .collect();
            let done = r
                .reserved
                .iter()
                .all(|c| r.exits.iter().any(|(e, _)| e == c));
            (
                participants,
                r.last_result.clone(),
                done,
                r.reserved.clone(),
            )
        };
        let mut outcome = Outcome::send(
            conn,
            Message::QuickMatchEnded {
                participants,
                lines,
            },
        );
        outcome.effects.extend(left_behind);
        outcome.events.extend(events);
        if everyone_done {
            for seat in seats {
                outcome = outcome.merged(self.release_quick_match(seat));
            }
        }
        outcome
    }

    /// `conn` leaves a paired quick match still in its pre-match screens: the
    /// setup is dropped and every other seat holder that has not itself gone
    /// back to the menu is sent [`Message::QuickMatchOpponentLeft`]. Nothing
    /// once kickoff has happened (a walkout is the room rules' business) or
    /// when there is no setup to leave, so a second departure by the same
    /// player tells nobody twice.
    ///
    /// READ, from the PES6 client: the room match tells the player who stayed
    /// with `0x437e` and the quick match with a server `0x60c0`; both reach the
    /// handler at `0xa5883d`, which on the quick match's pre-match screens
    /// (`0x3be6e00` one of `0x1c`, `0x1f`, `0x20`, `0x24`, `0x25`, or `0x26`
    /// and `0x27` at step 8 or 9) sends `0x60c2` and leaves the setup
    /// (`0xa64fe0`). Which of those screens "Kit selection" is was not read;
    /// that it is one of them is inferred.
    pub(super) fn abandon_quick_match_setup(&mut self, conn: ConnId) -> Outcome {
        let Some((lobby, room)) = self.quick_match_room(conn) else {
            return Outcome::default();
        };
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::default();
        };
        if r.match_state.phase != MatchPhase::TeamSelect {
            return Outcome::default();
        }
        let (home, away) = (r.match_state.home, r.match_state.away);
        let had_match = r.match_id.is_some();
        r.match_state = MatchState::default();
        r.match_id = None;
        r.ready.clear();
        let others: Vec<ConnId> = r
            .reserved
            .iter()
            .copied()
            .filter(|c| *c != conn && !r.exits.iter().any(|(e, _)| e == c))
            .collect();
        let mut outcome = Outcome::default();
        if had_match {
            outcome
                .events
                .extend(self.ended_early(room, home, away, false));
        }
        if others.is_empty() {
            return outcome;
        }
        outcome.with_broadcast(others, Message::QuickMatchOpponentLeft)
    }

    /// The match settings a quick match client sends, acknowledged and relayed
    /// to the other player, as a room relays `0x4350` to its occupants. The
    /// settings are part of the setup, so they begin the match record as the
    /// first report does. An unpaired sender is still acknowledged.
    /// [`Command::RelayQuickMatch`]: the record to the other player, the
    /// status to the sender.
    pub(super) fn on_relay_quick_match(
        &mut self,
        conn: ConnId,
        kind: crate::command::QuickMatchRelay,
        body: Vec<u8>,
    ) -> Outcome {
        let ack = Outcome::send(conn, Message::QuickMatchRelayTaken { kind });
        let Some((lobby, room)) = self.quick_match_room(conn) else {
            return ack;
        };
        let others = self.quick_match_others(lobby, room, conn);
        ack.with_broadcast(others, Message::QuickMatchRelayed { kind, body })
    }

    fn quick_match_others(&self, lobby: LobbyId, room: RoomId, conn: ConnId) -> Vec<ConnId> {
        self.lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.reserved.iter().copied().filter(|c| *c != conn).collect())
            .unwrap_or_default()
    }

    pub(super) fn on_relay_quick_match_settings(
        &mut self,
        conn: ConnId,
        settings: Vec<u8>,
    ) -> Outcome {
        let ack = Outcome::send(conn, Message::QuickMatchSettingsTaken);
        let Some((lobby, room)) = self.quick_match_room(conn) else {
            return ack;
        };
        let events = self.begin_quick_match(lobby, room);
        let others: Vec<ConnId> = self
            .lobby(lobby)
            .and_then(|l| l.room(room))
            .map(|r| r.reserved.iter().copied().filter(|c| *c != conn).collect())
            .unwrap_or_default();
        let mut outcome = ack.with_broadcast(others, Message::QuickMatchSettings(settings));
        outcome.events.extend(events);
        outcome
    }
}

/// The ready byte that means ready (`0x6070`'s body, as `0x436f`'s: the room
/// path's table is 0, 1, 3 and 4, and 1 is the one it counts as ready).
const READY: u8 = 1;
