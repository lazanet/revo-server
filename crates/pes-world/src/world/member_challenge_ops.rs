//! The World's side of [`crate::member_challenge`]: who may challenge whom,
//! and who is told what when a challenge opens, settles, is cancelled, runs
//! out, or loses a player.

use super::World;
use crate::command::{Message, Outcome};
use crate::ids::{ConnId, GroupId, ProfileId};
use crate::member_challenge::{
    Call, Ending, Kind, Notice, Op, Open, Refusal, Request, Target, View,
};

fn tell(conn: ConnId, notice: Notice) -> Outcome {
    Outcome::send(conn, Message::MemberChallenge(notice))
}

impl World {
    pub(super) fn on_member_challenge(&mut self, conn: ConnId, request: Request) -> Outcome {
        match request {
            Request::Apply(call) => self.challenge_apply(conn, call),
            Request::Reply { kind, id, accept } => self.challenge_reply(conn, kind, id, accept),
            Request::Cancel { kind, token } => self.challenge_cancel(conn, kind, token),
            Request::List { kind } => self.challenge_list(conn, kind),
            Request::Refuse { op, kind, why } => Self::challenge_refused(conn, op, kind, why),
        }
    }

    /// Every connection playing as `profile`.
    fn conns_of_profile(&self, profile: ProfileId) -> Vec<ConnId> {
        let mut conns: Vec<ConnId> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.active_profile().is_some_and(|p| p.id == profile))
            .map(|(c, _)| *c)
            .collect();
        conns.sort();
        conns
    }

    fn group_of_conn(&self, conn: ConnId) -> Option<GroupId> {
        self.groups.group_of(self.account_of(conn)?)
    }

    fn in_match(&self, conn: ConnId) -> bool {
        self.location_of(conn).is_some_and(|l| l.in_match)
    }

    fn challenge_refused(conn: ConnId, op: Op, kind: Kind, why: Refusal) -> Outcome {
        tell(conn, Notice::Refused { op, kind, why })
    }

    fn challenge_apply(&mut self, conn: ConnId, call: Call) -> Outcome {
        let refuse = |why| Self::challenge_refused(conn, Op::Apply, call.kind, why);
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return refuse(Refusal::NoGroup);
        };
        if self.group_of_conn(conn) != Some(call.group) {
            return refuse(Refusal::NoGroup);
        }
        if self.member_challenges.of_challenger(conn).is_some() || self.member_challenges.names(me)
        {
            return refuse(Refusal::Busy);
        }
        let mut incoming = Vec::new();
        if let Target::Member(them) = call.target {
            let present = self.conns_of_profile(them);
            if them == me {
                return refuse(Refusal::NotMember);
            }
            if present.is_empty() {
                return refuse(Refusal::TargetAbsent);
            }
            let in_group = present
                .iter()
                .any(|c| self.group_of_conn(*c) == Some(call.group));
            if !in_group {
                return refuse(Refusal::NotMember);
            }
            if present.iter().any(|c| self.in_match(*c)) {
                return refuse(Refusal::TargetInGame);
            }
            if self.member_challenges.names(them)
                || present
                    .iter()
                    .any(|c| self.member_challenges.of_challenger(*c).is_some())
            {
                return refuse(Refusal::Busy);
            }
            incoming = present;
        }
        let group_name = self
            .groups
            .get(call.group)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        let view = self
            .member_challenges
            .add(&call, group_name, me, conn, self.now);
        let mut outcome = Outcome::default();
        for c in incoming.iter().copied() {
            outcome = outcome
                .merged(tell(
                    c,
                    Notice::Waiting {
                        view: view.clone(),
                        players: [Some(me), view.to].into_iter().flatten().collect(),
                    },
                ))
                .merged(tell(c, Notice::Incoming(view.clone())));
        }
        let mut involved = vec![conn];
        involved.extend(incoming);
        outcome.merged(self.challenge_lists(view.kind, &involved))
    }

    fn challenge_reply(&mut self, conn: ConnId, kind: Kind, id: i64, accept: bool) -> Outcome {
        let refuse = |why| Self::challenge_refused(conn, Op::Reply, kind, why);
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return refuse(Refusal::Gone);
        };
        let Some(index) = self.member_challenges.answered_by(kind, id, me) else {
            return refuse(Refusal::Gone);
        };
        if kind == Kind::Versus {
            // A versus challenge is for the members of other groups, in the
            // same title, and not for its own challenger's side.
            let open = self.member_challenges.peek(index);
            let same_title = self.sessions.get(&open.challenger).map(|s| s.title)
                == self.sessions.get(&conn).map(|s| s.title);
            if !same_title
                || self
                    .group_of_conn(conn)
                    .is_none_or(|g| g == open.view.group)
            {
                return refuse(Refusal::NotMember);
            }
        }
        let open = self.member_challenges.take(index);
        let view = open.view.clone();
        let result = if accept {
            Ok(())
        } else {
            Err(Ending::Declined)
        };
        let mut outcome = tell(
            open.challenger,
            Notice::Settled {
                view: view.clone(),
                result,
            },
        )
        .merged(tell(
            conn,
            Notice::Replied {
                view: view.clone(),
                accepted: accept,
            },
        ));
        if accept && kind == Kind::Match {
            self.member_challenges
                .add_made(view.clone(), open.challenger, conn, self.now);
        }
        // Both sides wait for the two players to be named once more: PES 2012's
        // challenger leaves its waiting dialog only on a waiting notice naming
        // as many players as the fixture has, and otherwise gives up 60 s after
        // applying (READ, `0x94a640`; see `docs/pes2012-community-match-accept.md`).
        if accept {
            for c in [open.challenger, conn] {
                outcome = outcome.merged(tell(
                    c,
                    Notice::Waiting {
                        view: view.clone(),
                        players: vec![view.from, me],
                    },
                ));
            }
        }
        outcome.merged(self.challenge_lists(kind, &[open.challenger, conn]))
    }

    fn challenge_cancel(&mut self, conn: ConnId, kind: Kind, token: Option<i64>) -> Outcome {
        let refuse = || Self::challenge_refused(conn, Op::Cancel, kind, Refusal::NotChallenger);
        let Some(open) = self.member_challenges.of_challenger(conn) else {
            return refuse();
        };
        if open.view.kind != kind || token.is_some_and(|t| t != open.view.token) {
            return refuse();
        }
        let open = self
            .member_challenges
            .take_of_challenger(conn)
            .expect("found above");
        let mut outcome = tell(conn, Notice::Cancelled(open.view.clone()));
        let mut involved = vec![conn];
        if let Some(them) = open.view.to {
            for c in self.conns_of_profile(them) {
                outcome = outcome.merged(tell(
                    c,
                    Notice::Withdrawn {
                        view: open.view.clone(),
                        ending: Ending::Cancelled,
                    },
                ));
                involved.push(c);
            }
        }
        outcome.merged(self.challenge_lists(kind, &involved))
    }

    fn challenge_list(&mut self, conn: ConnId, kind: Kind) -> Outcome {
        self.member_challenges.watch(conn, kind);
        let views = self.challenge_listing(conn, kind);
        tell(conn, Notice::Listing { kind, views })
    }

    fn challenge_listing(&self, conn: ConnId, kind: Kind) -> Vec<View> {
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return Vec::new();
        };
        let title = self.sessions.get(&conn).map(|s| s.title);
        self.member_challenges
            .listing(kind, me, self.group_of_conn(conn), |challenger| {
                self.sessions.get(&challenger).map(|s| s.title) == title
            })
    }

    /// The lists that changed, pushed to the connections watching them. A
    /// match list concerns only the players in the challenge, so only
    /// `involved` watchers are sent it; a versus list concerns every watcher.
    fn challenge_lists(&self, kind: Kind, involved: &[ConnId]) -> Outcome {
        let mut outcome = Outcome::default();
        for watcher in self.member_challenges.watchers_of(kind) {
            if !self.sessions.contains_key(&watcher) {
                continue;
            }
            if kind == Kind::Match && !involved.contains(&watcher) {
                continue;
            }
            let views = self.challenge_listing(watcher, kind);
            outcome = outcome.merged(tell(watcher, Notice::Listing { kind, views }));
        }
        outcome
    }

    /// Settle every challenge whose hold is over.
    pub(super) fn settle_member_challenges(&mut self) -> Outcome {
        let mut outcome = Outcome::default();
        for open in self.member_challenges.take_expired(self.now) {
            outcome = outcome.merged(self.end_challenge(open, Ending::TimedOut));
        }
        for made in self.member_challenges.take_made_expired(self.now) {
            outcome = outcome
                .merged(self.challenge_lists(Kind::Match, &[made.challenger, made.answerer]));
        }
        outcome
    }

    /// `conn` left a room: an accepted match it was a side of is over.
    pub(super) fn drop_made_matches(&mut self, conn: ConnId) -> Outcome {
        let mut outcome = Outcome::default();
        for made in self.member_challenges.take_made_of(conn) {
            outcome = outcome
                .merged(self.challenge_lists(Kind::Match, &[made.challenger, made.answerer]));
        }
        outcome
    }

    /// A connection is leaving: its own challenge ends, and so does one that
    /// names a member nobody else is playing as.
    pub(super) fn drop_member_challenges(&mut self, conn: ConnId) -> Outcome {
        let mut outcome = Outcome::default();
        if let Some(open) = self.member_challenges.take_of_challenger(conn) {
            outcome = outcome.merged(self.end_challenge(open, Ending::ChallengerLeft));
        }
        if let Some(me) = self.profile_of(conn).map(|p| p.id) {
            if self.conns_of_profile(me).iter().all(|c| *c == conn) {
                for open in self.member_challenges.take_naming(me) {
                    outcome = outcome.merged(self.end_challenge(open, Ending::TargetLeft));
                }
            }
        }
        outcome = outcome.merged(self.drop_made_matches(conn));
        self.member_challenges.forget(conn);
        outcome
    }

    /// Tell both sides a challenge taken out of the book is over.
    fn end_challenge(&self, open: Open, ending: Ending) -> Outcome {
        let mut outcome = Outcome::default();
        let mut involved = Vec::new();
        if ending != Ending::ChallengerLeft && self.sessions.contains_key(&open.challenger) {
            outcome = outcome.merged(tell(
                open.challenger,
                Notice::Settled {
                    view: open.view.clone(),
                    result: Err(ending),
                },
            ));
            involved.push(open.challenger);
        }
        if ending != Ending::TargetLeft {
            if let Some(them) = open.view.to {
                for c in self.conns_of_profile(them) {
                    outcome = outcome.merged(tell(
                        c,
                        Notice::Withdrawn {
                            view: open.view.clone(),
                            ending,
                        },
                    ));
                    involved.push(c);
                }
            }
        }
        outcome.merged(self.challenge_lists(open.view.kind, &involved))
    }
}
