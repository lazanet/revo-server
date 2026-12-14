//! A challenge one connected member makes to another in the same group, or to
//! a rival group, to play a match in a room the challenger has opened.
//!
//! This is the model PES 2011 and PES 2012 community matches need (READ from
//! both clients, 2026-10-19; the commands are in
//! `pes-era-keyvalue/src/pes2011_commu_challenge.rs`). The World knows
//! nothing of leagues or fixtures: the title's layer resolves who is being
//! challenged and what the numbers mean, and hands the World opaque numbers
//! it keeps with the challenge and gives back.
//!
//! # The flow
//!
//! - The challenger opens a room, then applies. The apply is *held*: the
//!   challenger's request stays outstanding until the challenge is settled
//!   (answered, declined, timed out, or its target is gone).
//! - A member challenge is pushed to the one member named. A versus
//!   challenge is open to every member of any other group, who find it by
//!   listing.
//! - The target answers yes or no, which settles the challenge, tells the
//!   challenger, and acknowledges the answerer. A yes means the answerer
//!   joins the challenger's room; the room is the existing room machinery's.
//! - The challenger may cancel while it is open; the target is told it was
//!   withdrawn.
//! - A challenge also ends when its hold runs out (the World's tick settles
//!   it) and when either side disconnects.
//!
//! Nothing here outlives the process: a challenge ends with its players'
//! connections, as co-op groups do.

use crate::ids::{ConnId, GroupId, ProfileId};

/// The longest a challenge is held, in seconds. CHOSEN: PES 2012 sends 500
/// (match) and 300 (versus) as `recv_timeout` and PES 2011 sends none; a
/// request is never held longer than this whatever it asks.
pub const HOLD_MAX_SECS: u32 = 300;

/// How long a challenge is held when the request names no time. CHOSEN.
pub const HOLD_DEFAULT_SECS: u32 = 120;

/// How long an accepted league match stays on its two players' lists when
/// neither leaves the room nor disconnects. CHOSEN: longer than a match takes
/// to set up, and by then the fixture is played and drops off the list anyway.
pub const MADE_HOLD_SECS: u32 = 600;

/// Which of the two kinds of challenge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// To one named member of the challenger's own group: a league fixture.
    Match,
    /// To any member of any other group: a community versus match.
    Versus,
}

/// Who may answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// This member, who must be in the challenger's group.
    Member(ProfileId),
    /// Any member of another group playing the same title.
    Rivals,
}

/// What the challenger asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub kind: Kind,
    /// The challenger's group.
    pub group: GroupId,
    pub target: Target,
    /// The league the fixture belongs to; kept and returned, not read.
    pub scope: i64,
    /// What the client calls the challenge: a fixture id for [`Kind::Match`],
    /// 0 for [`Kind::Versus`], whose id the World assigns.
    pub token: i64,
    /// The challenger's room, kept and returned, not read.
    pub room: i64,
    /// The team the challenger plays, versus only; kept and returned.
    pub team: i64,
    /// How long to hold it, in seconds; 0 for the default.
    pub hold_secs: u32,
}

/// One open challenge as the players concerned see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// The World's number for it; a versus challenge is answered by it.
    pub id: u32,
    pub kind: Kind,
    pub group: GroupId,
    /// The challenger's group's name, for a versus list that shows it.
    pub group_name: String,
    pub scope: i64,
    pub token: i64,
    pub room: i64,
    pub team: i64,
    pub from: ProfileId,
    /// The member challenged, for [`Kind::Match`].
    pub to: Option<ProfileId>,
}

/// Why a request was refused outright.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The sender has no profile or is not a member of the group named.
    NoGroup,
    /// The member challenged is not in the group.
    NotMember,
    /// The member challenged is not connected.
    TargetAbsent,
    /// The member challenged is in a match.
    TargetInGame,
    /// Either side already has a challenge open.
    Busy,
    /// No such challenge is open (never was, or already settled): an answer
    /// to a challenge its challenger has since cancelled lands here.
    Gone,
    /// The sender has no challenge of its own open to cancel.
    NotChallenger,
    /// The title's layer could not resolve what the request names, so the
    /// World never saw a challenge: the fixture does not exist.
    NoSuchMatch,
    /// As above: the sender is in no league.
    NoLeague,
    /// As above: the sender has no part in the fixture.
    NotInLeague,
}

/// How an open challenge ended without a yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ending {
    Declined,
    TimedOut,
    Cancelled,
    ChallengerLeft,
    TargetLeft,
}

/// Which request a refusal answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Apply,
    Reply,
    Cancel,
    List,
}

/// What a request asks of the World.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Apply(Call),
    /// Answer a challenge: by its fixture id for [`Kind::Match`] (`id` is the
    /// token), by the World's number for [`Kind::Versus`].
    Reply {
        kind: Kind,
        id: i64,
        accept: bool,
    },
    /// Withdraw the sender's own challenge. `token` is the fixture a
    /// [`Kind::Match`] cancel names; a versus cancel names nothing.
    Cancel {
        kind: Kind,
        token: Option<i64>,
    },
    /// List the challenges concerning the sender, and keep sending the list
    /// as it changes.
    List {
        kind: Kind,
    },
    /// Answer `op` with a refusal the title's layer already decided, so the
    /// reply takes the same path as every other and stays in order with them.
    Refuse {
        op: Op,
        kind: Kind,
        why: Refusal,
    },
}

/// What the World tells a connection about challenges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Refused {
        op: Op,
        kind: Kind,
        why: Refusal,
    },
    /// To the member challenged: someone has challenged you.
    Incoming(View),
    /// To the challenger: the held apply is settled. `Ok` is a yes.
    Settled {
        view: View,
        result: Result<(), Ending>,
    },
    /// To the challenger: your cancel took effect.
    Cancelled(View),
    /// To the answerer: your answer took effect.
    Replied {
        view: View,
        accepted: bool,
    },
    /// To the member challenged: the challenge is gone before it was answered.
    Withdrawn {
        view: View,
        ending: Ending,
    },
    /// The players in a challenge, sent before [`Notice::Incoming`] to the
    /// member challenged and to both sides of a versus match once it is made.
    Waiting {
        view: View,
        players: Vec<ProfileId>,
    },
    /// The challenges concerning the receiver, sent when asked and again when
    /// they change.
    Listing {
        kind: Kind,
        views: Vec<View>,
    },
}

/// One challenge the World holds.
#[derive(Debug, Clone)]
pub(crate) struct Open {
    pub view: View,
    pub challenger: ConnId,
    pub deadline: i64,
}

/// A league match its target accepted, kept on both players' lists until
/// the match is under way. PES 2012's answerer re-checks its playable list
/// after accepting and abandons the room ("Match has been Cancelled.") once
/// the fixture is gone or no longer marked as received (READ, scene
/// `0x68d530` via `0x54bcc0`; see `docs/pes2012-community-match-accept.md`).
#[derive(Debug, Clone)]
pub(crate) struct Made {
    pub view: View,
    pub challenger: ConnId,
    pub answerer: ConnId,
    pub deadline: i64,
}

/// Every open challenge, and who is watching the lists.
#[derive(Debug, Default)]
pub(crate) struct Book {
    open: Vec<Open>,
    made: Vec<Made>,
    next: u32,
    watchers: Vec<(ConnId, Kind)>,
}

impl Book {
    pub fn add(
        &mut self,
        call: &Call,
        group_name: String,
        from: ProfileId,
        challenger: ConnId,
        now: i64,
    ) -> View {
        self.next += 1;
        let hold = if call.hold_secs == 0 {
            HOLD_DEFAULT_SECS
        } else {
            call.hold_secs.min(HOLD_MAX_SECS)
        };
        let view = View {
            id: self.next,
            kind: call.kind,
            group: call.group,
            group_name,
            scope: call.scope,
            token: call.token,
            room: call.room,
            team: call.team,
            from,
            to: match call.target {
                Target::Member(p) => Some(p),
                Target::Rivals => None,
            },
        };
        self.open.push(Open {
            view: view.clone(),
            challenger,
            deadline: now + i64::from(hold),
        });
        view
    }

    pub fn of_challenger(&self, conn: ConnId) -> Option<&Open> {
        self.open.iter().find(|o| o.challenger == conn)
    }

    /// Whether `profile` is a party to an open challenge as the member named.
    pub fn names(&self, profile: ProfileId) -> bool {
        self.open.iter().any(|o| o.view.to == Some(profile))
    }

    /// The open challenge a reply answers.
    pub fn answered_by(&self, kind: Kind, id: i64, profile: ProfileId) -> Option<usize> {
        self.open.iter().position(|o| match kind {
            Kind::Match => {
                o.view.kind == Kind::Match && o.view.token == id && o.view.to == Some(profile)
            }
            Kind::Versus => o.view.kind == Kind::Versus && i64::from(o.view.id) == id,
        })
    }

    pub fn peek(&self, index: usize) -> &Open {
        &self.open[index]
    }

    pub fn take(&mut self, index: usize) -> Open {
        self.open.remove(index)
    }

    pub fn take_of_challenger(&mut self, conn: ConnId) -> Option<Open> {
        let i = self.open.iter().position(|o| o.challenger == conn)?;
        Some(self.open.remove(i))
    }

    /// Every open challenge whose hold is over.
    pub fn take_expired(&mut self, now: i64) -> Vec<Open> {
        let (gone, kept): (Vec<Open>, Vec<Open>) =
            self.open.drain(..).partition(|o| o.deadline <= now);
        self.open = kept;
        gone
    }

    /// Every open challenge a member named, for when that member leaves.
    pub fn take_naming(&mut self, profile: ProfileId) -> Vec<Open> {
        let (gone, kept): (Vec<Open>, Vec<Open>) = self
            .open
            .drain(..)
            .partition(|o| o.view.to == Some(profile));
        self.open = kept;
        gone
    }

    pub fn add_made(&mut self, view: View, challenger: ConnId, answerer: ConnId, now: i64) {
        self.made.push(Made {
            view,
            challenger,
            answerer,
            deadline: now + i64::from(MADE_HOLD_SECS),
        });
    }

    /// Every accepted match `conn` is a side of.
    pub fn take_made_of(&mut self, conn: ConnId) -> Vec<Made> {
        let (gone, kept): (Vec<Made>, Vec<Made>) = self
            .made
            .drain(..)
            .partition(|m| m.challenger == conn || m.answerer == conn);
        self.made = kept;
        gone
    }

    /// Every accepted match whose hold is over.
    pub fn take_made_expired(&mut self, now: i64) -> Vec<Made> {
        let (gone, kept): (Vec<Made>, Vec<Made>) =
            self.made.drain(..).partition(|m| m.deadline <= now);
        self.made = kept;
        gone
    }

    /// The challenges a list for `profile` in `group` shows. A match list
    /// shows the ones the player makes or is named in; a versus list shows
    /// the other groups' open challenges, those whose challenger `visible`
    /// admits (the same title).
    pub fn listing(
        &self,
        kind: Kind,
        profile: ProfileId,
        group: Option<GroupId>,
        visible: impl Fn(ConnId) -> bool,
    ) -> Vec<View> {
        let made = self
            .made
            .iter()
            .filter(|m| m.view.kind == Kind::Match && kind == Kind::Match)
            .filter(|m| visible(m.challenger))
            .filter(|m| m.view.from == profile || m.view.to == Some(profile))
            .map(|m| m.view.clone());
        self.open
            .iter()
            .filter(|o| o.view.kind == kind && visible(o.challenger))
            .filter(|o| match kind {
                Kind::Match => o.view.from == profile || o.view.to == Some(profile),
                Kind::Versus => Some(o.view.group) != group,
            })
            .map(|o| o.view.clone())
            .chain(made)
            .collect()
    }

    pub fn watch(&mut self, conn: ConnId, kind: Kind) {
        if !self.watchers.contains(&(conn, kind)) {
            self.watchers.push((conn, kind));
        }
    }

    pub fn watchers_of(&self, kind: Kind) -> Vec<ConnId> {
        self.watchers
            .iter()
            .filter(|(_, k)| *k == kind)
            .map(|(c, _)| *c)
            .collect()
    }

    pub fn forget(&mut self, conn: ConnId) {
        self.watchers.retain(|(c, _)| *c != conn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(kind: Kind, to: Option<i32>, token: i64) -> Call {
        Call {
            kind,
            group: GroupId(7),
            target: to.map_or(Target::Rivals, |p| Target::Member(ProfileId(p))),
            scope: 7001,
            token,
            room: 3,
            team: 0,
            hold_secs: 0,
        }
    }

    #[test]
    fn a_hold_is_bounded_and_defaults_when_unnamed() {
        let mut b = Book::default();
        b.add(
            &call(Kind::Match, Some(2), 1),
            String::new(),
            ProfileId(1),
            ConnId(1),
            100,
        );
        let mut long = call(Kind::Match, Some(3), 2);
        long.hold_secs = 9999;
        b.add(&long, String::new(), ProfileId(4), ConnId(4), 100);
        assert_eq!(b.open[0].deadline, 100 + i64::from(HOLD_DEFAULT_SECS));
        assert_eq!(b.open[1].deadline, 100 + i64::from(HOLD_MAX_SECS));
    }

    #[test]
    fn a_match_is_answered_by_its_fixture_and_a_versus_by_its_number() {
        let mut b = Book::default();
        b.add(
            &call(Kind::Match, Some(2), 305),
            String::new(),
            ProfileId(1),
            ConnId(1),
            0,
        );
        let v = b.add(
            &call(Kind::Versus, None, 0),
            String::new(),
            ProfileId(3),
            ConnId(3),
            0,
        );
        assert_eq!(b.answered_by(Kind::Match, 305, ProfileId(2)), Some(0));
        assert_eq!(b.answered_by(Kind::Match, 305, ProfileId(9)), None);
        assert_eq!(
            b.answered_by(Kind::Versus, i64::from(v.id), ProfileId(9)),
            Some(1)
        );
    }

    #[test]
    fn expiry_takes_only_what_is_due() {
        let mut b = Book::default();
        b.add(
            &call(Kind::Match, Some(2), 1),
            String::new(),
            ProfileId(1),
            ConnId(1),
            0,
        );
        let mut late = call(Kind::Match, Some(4), 2);
        late.hold_secs = 200;
        b.add(&late, String::new(), ProfileId(3), ConnId(3), 0);
        let gone = b.take_expired(HOLD_DEFAULT_SECS.into());
        assert_eq!(gone.len(), 1);
        assert_eq!(b.open.len(), 1);
    }

    #[test]
    fn a_versus_list_shows_other_groups_only() {
        let mut b = Book::default();
        b.add(
            &call(Kind::Versus, None, 0),
            String::new(),
            ProfileId(1),
            ConnId(1),
            0,
        );
        assert!(b
            .listing(Kind::Versus, ProfileId(2), Some(GroupId(7)), |_| true)
            .is_empty());
        assert_eq!(
            b.listing(Kind::Versus, ProfileId(2), Some(GroupId(8)), |_| true)
                .len(),
            1
        );
    }
}
