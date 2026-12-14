//! Lag-out arbitration by PIN, the [`LagPolicy::Pin`] room rule.
//!
//! A player whose client reports a lag-out (`0x437b`) during a match is sent
//! a four-digit code on the private channel and has a minute to type
//! `!verify NNNN` in the room's chat. When the minute is up: both sides or
//! neither verified, the match is not counted; one side verified, it wins
//! 3-0 and the other is charged the disconnect. An unverified player who
//! drops out of the room in that minute counts as the other side verifying.
//! The wording of every line is chosen to match what players of these
//! servers already know (inferred).

use super::*;

/// Seconds a lagged match waits for its codes.
pub const PIN_WINDOW_SECS: i64 = 60;

/// What a lag-out during a match does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LagPolicy {
    /// The player stops taking part; the match ends under the room's usual
    /// rules (the default).
    #[default]
    Default,
    /// The codes described in the module doc.
    Pin,
}

/// A lagged match waiting for its codes.
#[derive(Debug, Clone, Default)]
pub(super) struct LagCheck {
    started: i64,
    /// Each player sent a code: the code and whether it has been typed back.
    pins: Vec<(ProfileId, u16, bool)>,
    /// Sides whose player dropped out unverified in the window; the other
    /// side counts as verified.
    dropped: Vec<Side>,
}

impl World {
    /// A four-digit code, from the clock and the profile (chosen: no
    /// randomness source is kept in the World).
    fn pin_for(&self, profile: ProfileId) -> u16 {
        let mut x =
            (self.now as u64) ^ (u64::from(profile.get() as u32) << 17) ^ 0x9e37_79b9_7f4a_7c15;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        1000 + (x % 9000) as u16
    }

    /// A lag-out under [`LagPolicy::Pin`]: the sender, if it is playing the
    /// match and has no code yet, is sent one. `None` when the policy does not
    /// apply, so the caller takes the usual path.
    pub(super) fn lag_out_pin(
        &mut self,
        conn: ConnId,
        lobby: LobbyId,
        room: RoomId,
    ) -> Option<Outcome> {
        if self.room_rules.lag_policy != LagPolicy::Pin {
            return None;
        }
        let me = self.profile_of(conn)?.id;
        let now = self.now;
        let pin = self.pin_for(me);
        let r = self.lobby_mut(lobby)?.room_mut(room)?;
        if r.match_state.phase != MatchPhase::Playing || r.match_state.side_of(me).is_none() {
            return None;
        }
        let check = r.lag_check.get_or_insert_with(|| LagCheck {
            started: now,
            ..LagCheck::default()
        });
        if check.pins.iter().any(|(p, _, _)| *p == me) {
            return Some(Outcome::send(conn, Message::LagOutAcknowledged));
        }
        check.pins.push((me, pin, false));
        let texts = &self.texts;
        Some(
            Outcome::send(conn, Message::LagOutAcknowledged)
                .merged(Self::system_line(conn, texts.pin_lagged.clone()))
                .merged(Self::system_line(
                    conn,
                    crate::texts::fill(&texts.pin_code, &[("pin", &format!("{pin:04}"))]),
                ))
                .merged(Self::system_line(
                    conn,
                    crate::texts::fill(&texts.pin_validate, &[("pin", &format!("{pin:04}"))]),
                )),
        )
    }

    /// `!verify NNNN` in room chat, answered to the sender alone and never
    /// relayed. `None` for any other line.
    pub(super) fn verify_pin(&mut self, conn: ConnId, text: &str) -> Option<Outcome> {
        let rest = text.trim().strip_prefix("!verify")?;
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let typed = rest.trim();
        let me = self.profile_of(conn).map(|p| p.id);
        let (lobby, room) = self.room_of(conn)?;
        let texts = self.texts.clone();
        let reply = match self
            .lobby_mut(lobby)
            .and_then(|l| l.room_mut(room))
            .and_then(|r| r.lag_check.as_mut())
        {
            None => &texts.pin_not_checking,
            Some(check) => match check.pins.iter_mut().find(|(p, _, _)| Some(*p) == me) {
                None => &texts.pin_not_checking,
                Some((_, _, true)) => &texts.pin_already,
                Some((_, pin, verified)) => {
                    if typed.parse::<u16>().ok() == Some(*pin) {
                        *verified = true;
                        &texts.pin_correct
                    } else {
                        &texts.pin_incorrect
                    }
                }
            },
        };
        Some(Self::system_line(conn, reply.clone()))
    }

    /// A player leaving a room whose lagged match is being checked: an
    /// unverified player counts as the other side verifying. Returns whether
    /// a check is running, so the caller does not end the match its own way.
    pub(super) fn lag_check_leave(&mut self, lobby: LobbyId, room: RoomId, by: ProfileId) -> bool {
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return false;
        };
        let side = r.match_state.side_of(by);
        let Some(check) = r.lag_check.as_mut() else {
            return false;
        };
        let verified = check.pins.iter().any(|(p, _, v)| *p == by && *v);
        if let (Some(side), false) = (side, verified) {
            check.dropped.push(side);
        }
        true
    }

    /// Settle every lagged match whose minute is up. Called on each tick.
    pub(super) fn settle_lag_checks(&mut self) -> Outcome {
        let now = self.now;
        let due: Vec<(LobbyId, RoomId)> = self
            .lobbies
            .iter()
            .flat_map(|l| {
                l.rooms
                    .iter()
                    .filter(|r| {
                        r.lag_check
                            .as_ref()
                            .is_some_and(|c| c.started + PIN_WINDOW_SECS <= now)
                    })
                    .map(move |r| (l.config.id, r.id))
            })
            .collect();
        let mut outcome = Outcome::default();
        for (lobby, room) in due {
            outcome = outcome.merged(self.settle_lag_check(lobby, room));
        }
        outcome
    }

    fn settle_lag_check(&mut self, lobby: LobbyId, room: RoomId) -> Outcome {
        let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) else {
            return Outcome::default();
        };
        let Some(check) = r.lag_check.take() else {
            return Outcome::default();
        };
        let m = r.match_state.clone();
        let verified = |side: Side| {
            let other_dropped = check.dropped.contains(&side.other());
            other_dropped
                || check
                    .pins
                    .iter()
                    .any(|(p, _, v)| *v && m.side_of(*p) == Some(side))
        };
        let (home_ok, away_ok) = (verified(Side::Home), verified(Side::Away));
        let occupants = self.room_occupants(lobby, room);
        let tell = |outcome: Outcome, conns: &[ConnId], text: &str| {
            conns.iter().fold(outcome, |o, c| {
                o.merged(Self::system_line(*c, text.to_string()))
            })
        };
        if home_ok == away_ok {
            if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
                r.match_state.phase = MatchPhase::Finished;
                r.match_id = None;
            }
            let text = if home_ok {
                self.texts.pin_every_team.clone()
            } else {
                self.texts.pin_no_team.clone()
            };
            return tell(self.match_update(lobby, room), &occupants, &text);
        }
        let winner = if home_ok { Side::Home } else { Side::Away };
        let loser = match winner {
            Side::Home => m.away,
            Side::Away => m.home,
        };
        if let Some(r) = self.lobby_mut(lobby).and_then(|l| l.room_mut(room)) {
            let (home, away) = if winner == Side::Home { (3, 0) } else { (0, 3) };
            r.match_state.home_goals = crate::model::PeriodGoals([home, 0, 0, 0, 0]);
            r.match_state.away_goals = crate::model::PeriodGoals([away, 0, 0, 0, 0]);
        }
        let mut outcome = self.match_update(lobby, room);
        if let Some((events, score)) = self.finish_match(lobby, room, loser) {
            outcome =
                outcome.with_broadcast(occupants.clone(), Message::MatchFinished { room, score });
            outcome.events.extend(events);
        }
        let on_side = |side: Side| -> Vec<ConnId> {
            occupants
                .iter()
                .copied()
                .filter(|c| {
                    self.profile_of(*c)
                        .is_some_and(|p| m.side_of(p.id) == Some(side))
                })
                .collect()
        };
        let outcome = tell(outcome, &on_side(winner), &self.texts.pin_won);
        tell(outcome, &on_side(winner.other()), &self.texts.pin_lost)
    }
}
