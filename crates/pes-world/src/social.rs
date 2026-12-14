//! Friends and blocking.
//!
//! # Edges are between accounts, not profiles
//!
//! Edges between **profiles** would mean friending somebody is friending one
//! of their three save slots and not seeing them
//! online under the other two. This stores edges between accounts and expands
//! them to profiles when rendering, because a player friended a person rather
//! than a save slot, and because it is the only mapping that makes sense against
//! a forum, where a buddy is a member and members have no save slots.
//!
//! The wire format does not care: `0x4582` carries profile ids, so the expansion
//! happens at render time, where every other domain-to-wire difference already
//! lives. See `docs/community-services.md` section 4.
//!
//! One consequence, accepted deliberately: friending any of a player's profiles
//! friends the person. Somebody who wants to be anonymous on a second profile
//! cannot be, here.
//!
//! # Friends and blocks are one list on the wire
//!
//! The friends list returns both kinds with the block flag in the record
//! (inferred). That is why they share a
//! structure here rather than being two independent sets: the wire response has
//! to be able to say which is which, and the caps are counted separately.

use std::collections::{BTreeSet, HashMap};

use crate::ids::UserId;
use crate::model::RejectList;

/// Friends one account may hold.
///
/// Fifty (inferred), enforced before an accept rather than at the request, which is why a request can be made and then
/// refused.
pub const MAX_FRIENDS: usize = 50;

/// Blocked players one account may hold.
///
/// Twenty (inferred). Counted separately from friends even though both share
/// one list on the wire.
pub const MAX_BLOCKS: usize = 20;

/// Players one account may follow.
///
/// **Chosen.** PES 2021's follow list has a lock flag per entry
/// (`CMD_LOCK_FOLLOW_USER`, `is_locked` in `CMD_GET_FOLLOW_LIST`), which
/// suggests a bounded list, but nothing read from the client gives the bound.
pub const MAX_FOLLOWS: usize = 100;

/// Players one account may refuse to be matched with.
///
/// **Chosen**, for the same reason as [`MAX_FOLLOWS`]: PES 2013's
/// `CMD_GET_MATCHREJECTLIST` and PES 2021's `CMD_GET_COOP_REJECT_LIST` both
/// carry a count, and neither client names a limit.
pub const MAX_MATCH_REJECTS: usize = 100;

/// Why a social operation could not be carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocialError {
    /// The initiator's list is at its cap.
    OwnListFull,
    /// The other party's list is at its cap.
    TheirListFull,
    AlreadyFriends,
    NotFriends,
    AlreadyBlocked,
    NotBlocked,
    /// A player cannot friend or block themselves.
    Self_,
    /// No request is outstanding to answer or cancel.
    NoSuchRequest,
    /// A request between these two is already outstanding.
    RequestPending,
    /// The follow is not there to lock or unlock.
    NotFollowing,
}

/// The friend and block graph for one shard.
///
/// Undirected friendship, directed blocking. Friendship is stored as two
/// directed edges rather than as a canonical pair, because every read is "who
/// are my friends" and the two-edge form answers it without a scan. The
/// invariant that both edges exist is enforced here and asserted in tests.
#[derive(Debug, Default)]
pub struct SocialGraph {
    friends: HashMap<UserId, BTreeSet<UserId>>,
    blocks: HashMap<UserId, BTreeSet<UserId>>,
    /// Outstanding friend requests, from and to.
    ///
    /// A list rather than a map because it is short by construction: a request
    /// is answered or cancelled within one screen's interaction, and both ends
    /// are cleared when either disconnects.
    pending: Vec<(UserId, UserId)>,
    /// Who each account follows, with whether that follow is locked.
    ///
    /// Directed, unlike friendship: PES 2021 follows without asking and the
    /// followed player is not told. The lock is a flag the client sets and reads
    /// back (`CMD_LOCK_FOLLOW_USER`); what the game does with it is its own
    /// business, and this keeps it.
    follows: HashMap<UserId, std::collections::BTreeMap<UserId, bool>>,
    /// The reverse of `follows`, so a follower count is a lookup. PES 2021 shows
    /// one on every player's card (`follower` in `CMD_GET_PLAYERINFO`).
    followers: HashMap<UserId, BTreeSet<UserId>>,
    /// Players each account refuses, per list. Directed, like a block, and
    /// separate from blocks: PES 2013 has both a blacklist and
    /// `CMD_SET_MATCHREJECTPID`, and the client keeps them apart. See
    /// [`RejectList`].
    rejects: HashMap<(UserId, RejectList), BTreeSet<UserId>>,
}

impl SocialGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Seed from stored state at start-up, before any connection is accepted.
    ///
    /// Takes both directions as stored rather than inferring the reverse, so a
    /// half-written edge in storage shows up as a half-edge here instead of
    /// being silently repaired into something the projector never wrote.
    pub fn restore(
        &mut self,
        friends: impl IntoIterator<Item = (UserId, UserId)>,
        blocks: impl IntoIterator<Item = (UserId, UserId)>,
    ) {
        for (a, b) in friends {
            self.friends.entry(a).or_default().insert(b);
        }
        for (by, target) in blocks {
            self.blocks.entry(by).or_default().insert(target);
        }
    }

    pub fn friends_of(&self, user: UserId) -> impl Iterator<Item = UserId> + '_ {
        self.friends.get(&user).into_iter().flatten().copied()
    }

    pub fn blocked_by(&self, user: UserId) -> impl Iterator<Item = UserId> + '_ {
        self.blocks.get(&user).into_iter().flatten().copied()
    }

    pub fn are_friends(&self, a: UserId, b: UserId) -> bool {
        self.friends.get(&a).is_some_and(|s| s.contains(&b))
    }

    pub fn has_blocked(&self, by: UserId, target: UserId) -> bool {
        self.blocks.get(&by).is_some_and(|s| s.contains(&target))
    }

    pub fn friend_count(&self, user: UserId) -> usize {
        self.friends.get(&user).map_or(0, |s| s.len())
    }

    pub fn block_count(&self, user: UserId) -> usize {
        self.blocks.get(&user).map_or(0, |s| s.len())
    }

    /// Whether a request from `from` to `to` is outstanding.
    pub fn is_pending(&self, from: UserId, to: UserId) -> bool {
        self.pending.contains(&(from, to))
    }

    /// Who, if anyone, has an outstanding request to `to`.
    ///
    /// The client answers a request without naming who it came from, so the
    /// server has to remember. The recorded session keeps it on the connection; keeping
    /// it on the account means a second connection for the same player can still
    /// answer it.
    pub fn requester_for(&self, to: UserId) -> Option<UserId> {
        self.pending.iter().find(|(_, t)| *t == to).map(|(f, _)| *f)
    }

    /// Who this account has an outstanding request to.
    pub fn recipient_of(&self, from: UserId) -> Option<UserId> {
        self.pending
            .iter()
            .find(|(f, _)| *f == from)
            .map(|(_, t)| *t)
    }

    /// Record a friend request.
    ///
    /// The cap is deliberately **not** checked here. It is checked when the
    /// request is answered, not when it is made (inferred), and answering is
    /// where the reply packets can say whose list is full. Checking early would refuse
    /// on a different packet than the recorded session does.
    pub fn request(&mut self, from: UserId, to: UserId) -> Result<(), SocialError> {
        if from == to {
            return Err(SocialError::Self_);
        }
        if self.are_friends(from, to) {
            return Err(SocialError::AlreadyFriends);
        }
        if self.is_pending(from, to) || self.is_pending(to, from) {
            return Err(SocialError::RequestPending);
        }
        self.pending.push((from, to));
        Ok(())
    }

    /// Every account with a request outstanding to `to`, oldest first.
    pub fn requesters_for(&self, to: UserId) -> impl Iterator<Item = UserId> + '_ {
        self.pending
            .iter()
            .filter(move |(_, t)| *t == to)
            .map(|(f, _)| *f)
    }

    /// Accept the request outstanding to `to`, creating both edges.
    ///
    /// Returns who made the request, so the caller can answer them too. With
    /// several outstanding it is the oldest; [`Self::accept_from`] names one.
    pub fn accept(&mut self, to: UserId) -> Result<UserId, SocialError> {
        let from = self.requester_for(to).ok_or(SocialError::NoSuchRequest)?;
        self.accept_from(to, from)
    }

    /// Accept the request `from` made to `to`, leaving any others standing.
    pub fn accept_from(&mut self, to: UserId, from: UserId) -> Result<UserId, SocialError> {
        if !self.is_pending(from, to) {
            return Err(SocialError::NoSuchRequest);
        }
        // Whose list is full decides which of two error codes the recorded session
        // sends, so they are distinguished rather than collapsed.
        if self.friend_count(to) >= MAX_FRIENDS {
            self.clear_request(from, to);
            return Err(SocialError::OwnListFull);
        }
        if self.friend_count(from) >= MAX_FRIENDS {
            self.clear_request(from, to);
            return Err(SocialError::TheirListFull);
        }
        self.clear_request(from, to);
        self.friends.entry(to).or_default().insert(from);
        self.friends.entry(from).or_default().insert(to);
        Ok(from)
    }

    /// Decline the request outstanding to `to`. Returns who made it.
    pub fn decline(&mut self, to: UserId) -> Result<UserId, SocialError> {
        let from = self.requester_for(to).ok_or(SocialError::NoSuchRequest)?;
        self.decline_from(to, from)
    }

    /// Decline the request `from` made to `to`, leaving any others standing.
    pub fn decline_from(&mut self, to: UserId, from: UserId) -> Result<UserId, SocialError> {
        if !self.is_pending(from, to) {
            return Err(SocialError::NoSuchRequest);
        }
        self.clear_request(from, to);
        Ok(from)
    }

    /// Withdraw the request `from` made. Returns who it was addressed to.
    pub fn cancel(&mut self, from: UserId) -> Result<UserId, SocialError> {
        let to = self.recipient_of(from).ok_or(SocialError::NoSuchRequest)?;
        self.clear_request(from, to);
        Ok(to)
    }

    /// Remove a friendship, both directions.
    pub fn unfriend(&mut self, a: UserId, b: UserId) -> Result<(), SocialError> {
        if !self.are_friends(a, b) {
            return Err(SocialError::NotFriends);
        }
        self.friends.entry(a).or_default().remove(&b);
        self.friends.entry(b).or_default().remove(&a);
        Ok(())
    }

    /// Block a player. Directed: the target is not told and can still see them.
    ///
    /// Blocking someone you are friends with also unfriends them, because one
    /// list row with a flag cannot hold both states for one pair.
    pub fn block(&mut self, by: UserId, target: UserId) -> Result<bool, SocialError> {
        if by == target {
            return Err(SocialError::Self_);
        }
        if self.has_blocked(by, target) {
            return Err(SocialError::AlreadyBlocked);
        }
        if self.block_count(by) >= MAX_BLOCKS {
            return Err(SocialError::OwnListFull);
        }
        let was_friend = self.are_friends(by, target);
        if was_friend {
            self.unfriend(by, target).expect("checked");
        }
        self.blocks.entry(by).or_default().insert(target);
        Ok(was_friend)
    }

    pub fn unblock(&mut self, by: UserId, target: UserId) -> Result<(), SocialError> {
        if !self.has_blocked(by, target) {
            return Err(SocialError::NotBlocked);
        }
        self.blocks.entry(by).or_default().remove(&target);
        Ok(())
    }

    /// Drop every request this account is either end of.
    ///
    /// Called on disconnect. An invitation is live interface on both screens, so
    /// one outliving its connection would leave the other side able to accept a
    /// friendship with somebody who is gone.
    pub fn forget_requests(&mut self, user: UserId) -> Vec<(UserId, UserId)> {
        let (dropped, kept): (Vec<_>, Vec<_>) = self
            .pending
            .iter()
            .partition(|(f, t)| *f == user || *t == user);
        self.pending = kept;
        dropped
    }

    fn clear_request(&mut self, from: UserId, to: UserId) {
        self.pending.retain(|p| *p != (from, to));
    }

    /// Every outstanding request, as (from, to).
    pub fn requests(&self) -> impl Iterator<Item = (UserId, UserId)> + '_ {
        self.pending.iter().copied()
    }

    // --- Follows ---

    /// Seed follows from stored state, as (follower, followed, locked).
    pub fn restore_follows(&mut self, follows: impl IntoIterator<Item = (UserId, UserId, bool)>) {
        for (by, target, locked) in follows {
            self.follows.entry(by).or_default().insert(target, locked);
            self.followers.entry(target).or_default().insert(by);
        }
    }

    pub fn is_following(&self, by: UserId, target: UserId) -> bool {
        self.follows
            .get(&by)
            .is_some_and(|m| m.contains_key(&target))
    }

    /// Who this account follows, with each follow's lock flag, in id order.
    pub fn following(&self, by: UserId) -> impl Iterator<Item = (UserId, bool)> + '_ {
        self.follows
            .get(&by)
            .into_iter()
            .flatten()
            .map(|(u, l)| (*u, *l))
    }

    pub fn follow_count(&self, by: UserId) -> usize {
        self.follows.get(&by).map_or(0, |m| m.len())
    }

    pub fn follower_count(&self, target: UserId) -> usize {
        self.followers.get(&target).map_or(0, |s| s.len())
    }

    /// Follow a player. `Ok(false)` when already following, which is not an
    /// error: a client re-sending its list should not be refused for it.
    pub fn follow(&mut self, by: UserId, target: UserId) -> Result<bool, SocialError> {
        if by == target {
            return Err(SocialError::Self_);
        }
        if self.is_following(by, target) {
            return Ok(false);
        }
        if self.follow_count(by) >= MAX_FOLLOWS {
            return Err(SocialError::OwnListFull);
        }
        self.follows.entry(by).or_default().insert(target, false);
        self.followers.entry(target).or_default().insert(by);
        Ok(true)
    }

    /// Stop following. `false` when there was nothing to remove.
    pub fn unfollow(&mut self, by: UserId, target: UserId) -> bool {
        let removed = self
            .follows
            .get_mut(&by)
            .is_some_and(|m| m.remove(&target).is_some());
        if removed {
            if let Some(s) = self.followers.get_mut(&target) {
                s.remove(&by);
            }
        }
        removed
    }

    /// Set a follow's lock flag. `Ok(false)` when it already had that value.
    pub fn lock_follow(
        &mut self,
        by: UserId,
        target: UserId,
        locked: bool,
    ) -> Result<bool, SocialError> {
        let slot = self
            .follows
            .get_mut(&by)
            .and_then(|m| m.get_mut(&target))
            .ok_or(SocialError::NotFollowing)?;
        let changed = *slot != locked;
        *slot = locked;
        Ok(changed)
    }

    // --- Match rejects ---

    /// Seed refusals from stored state, as (by, target, list).
    pub fn restore_rejects(
        &mut self,
        rejects: impl IntoIterator<Item = (UserId, UserId, RejectList)>,
    ) {
        for (by, target, list) in rejects {
            self.rejects.entry((by, list)).or_default().insert(target);
        }
    }

    pub fn rejected_by(&self, by: UserId, list: RejectList) -> impl Iterator<Item = UserId> + '_ {
        self.rejects.get(&(by, list)).into_iter().flatten().copied()
    }

    pub fn has_rejected(&self, by: UserId, target: UserId, list: RejectList) -> bool {
        self.rejects
            .get(&(by, list))
            .is_some_and(|s| s.contains(&target))
    }

    /// Whether either of two players refuses the other on `list`. A pairing
    /// needs both to be willing, so one refusal is enough to keep them apart.
    pub fn rejects_either(&self, list: RejectList, a: UserId, b: UserId) -> bool {
        self.has_rejected(a, b, list) || self.has_rejected(b, a, list)
    }

    /// Refuse a player. `Ok(false)` when already refused.
    pub fn reject(
        &mut self,
        by: UserId,
        target: UserId,
        list: RejectList,
    ) -> Result<bool, SocialError> {
        if by == target {
            return Err(SocialError::Self_);
        }
        if self.has_rejected(by, target, list) {
            return Ok(false);
        }
        if self.rejects.get(&(by, list)).map_or(0, |s| s.len()) >= MAX_MATCH_REJECTS {
            return Err(SocialError::OwnListFull);
        }
        self.rejects.entry((by, list)).or_default().insert(target);
        Ok(true)
    }

    /// Withdraw a refusal. `false` when there was none.
    pub fn unreject(&mut self, by: UserId, target: UserId, list: RejectList) -> bool {
        self.rejects
            .get_mut(&(by, list))
            .is_some_and(|s| s.remove(&target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: UserId = UserId(1);
    const B: UserId = UserId(2);
    const C: UserId = UserId(3);

    #[test]
    fn accepting_creates_both_edges() {
        // The invariant the two-edge form exists to keep. One edge would mean a
        // friends list that shows somebody who does not see you.
        let mut g = SocialGraph::new();
        g.request(A, B).expect("requested");
        assert_eq!(g.accept(B), Ok(A));
        assert!(g.are_friends(A, B));
        assert!(g.are_friends(B, A));
    }

    #[test]
    fn unfriending_removes_both_edges() {
        let mut g = SocialGraph::new();
        g.request(A, B).unwrap();
        g.accept(B).unwrap();
        g.unfriend(A, B).expect("removed");
        assert!(!g.are_friends(A, B));
        assert!(!g.are_friends(B, A));
    }

    #[test]
    fn a_declined_request_leaves_no_trace() {
        let mut g = SocialGraph::new();
        g.request(A, B).unwrap();
        assert_eq!(g.decline(B), Ok(A));
        assert!(!g.are_friends(A, B));
        assert_eq!(g.decline(B), Err(SocialError::NoSuchRequest));
    }

    #[test]
    fn a_request_can_be_withdrawn_by_its_sender() {
        let mut g = SocialGraph::new();
        g.request(A, B).unwrap();
        assert_eq!(g.cancel(A), Ok(B));
        assert_eq!(g.accept(B), Err(SocialError::NoSuchRequest));
    }

    #[test]
    fn two_requests_between_the_same_pair_cannot_both_stand() {
        // In either direction. Two outstanding requests between one pair would
        // make "who asked" ambiguous, and the client answers without naming
        // anybody.
        let mut g = SocialGraph::new();
        g.request(A, B).unwrap();
        assert_eq!(g.request(A, B), Err(SocialError::RequestPending));
        assert_eq!(g.request(B, A), Err(SocialError::RequestPending));
    }

    #[test]
    fn nobody_friends_themselves() {
        let mut g = SocialGraph::new();
        assert_eq!(g.request(A, A), Err(SocialError::Self_));
        assert_eq!(g.block(A, A), Err(SocialError::Self_));
    }

    #[test]
    fn a_full_list_is_attributed_to_whichever_side_is_full() {
        // The recorded session sends a different code depending on whose list is full,
        // so collapsing them into one error would lose the distinction before it
        // reaches the renderer.
        let mut g = SocialGraph::new();
        for n in 100..(100 + MAX_FRIENDS as u32) {
            g.request(UserId(n), B).unwrap();
            g.accept(B).unwrap();
        }
        g.request(A, B).unwrap();
        assert_eq!(g.accept(B), Err(SocialError::OwnListFull));

        let mut g = SocialGraph::new();
        for n in 100..(100 + MAX_FRIENDS as u32) {
            g.request(UserId(n), A).unwrap();
            g.accept(A).unwrap();
        }
        g.request(A, B).unwrap();
        assert_eq!(g.accept(B), Err(SocialError::TheirListFull));
    }

    #[test]
    fn a_refused_request_is_cleared_rather_than_left_to_retry() {
        // Otherwise the pair is stuck: the request cannot be accepted and a new
        // one cannot be made because this one is still outstanding.
        let mut g = SocialGraph::new();
        for n in 100..(100 + MAX_FRIENDS as u32) {
            g.request(UserId(n), B).unwrap();
            g.accept(B).unwrap();
        }
        g.request(A, B).unwrap();
        assert!(g.accept(B).is_err());
        assert!(!g.is_pending(A, B));
        assert!(g.request(A, B).is_ok(), "the pair is not stuck");
    }

    #[test]
    fn blocking_is_directed() {
        let mut g = SocialGraph::new();
        g.block(A, B).expect("blocked");
        assert!(g.has_blocked(A, B));
        assert!(!g.has_blocked(B, A), "blocking is one way");
    }

    #[test]
    fn blocking_a_friend_unfriends_them() {
        // Friends and blocks share one list row with a flag, which cannot hold
        // both states for one pair. Leaving the friendship would produce a row
        // the wire cannot represent.
        let mut g = SocialGraph::new();
        g.request(A, B).unwrap();
        g.accept(B).unwrap();
        assert_eq!(g.block(A, B), Ok(true), "reports that a friendship went");
        assert!(!g.are_friends(A, B));
        assert!(!g.are_friends(B, A));
    }

    #[test]
    fn the_block_cap_is_separate_from_the_friend_cap() {
        let mut g = SocialGraph::new();
        for n in 100..(100 + MAX_BLOCKS as u32) {
            g.block(A, UserId(n)).unwrap();
        }
        assert_eq!(g.block(A, B), Err(SocialError::OwnListFull));
        assert_eq!(g.friend_count(A), 0);
        // Friends are unaffected by a full block list.
        g.request(A, B).unwrap();
        assert!(g.accept(B).is_ok());
    }

    #[test]
    fn unblocking_needs_a_block() {
        let mut g = SocialGraph::new();
        assert_eq!(g.unblock(A, B), Err(SocialError::NotBlocked));
        g.block(A, B).unwrap();
        assert_eq!(g.unblock(A, B), Ok(()));
    }

    #[test]
    fn disconnecting_drops_requests_at_both_ends() {
        let mut g = SocialGraph::new();
        g.request(A, B).unwrap();
        g.request(C, A).unwrap();
        let dropped = g.forget_requests(A);
        assert_eq!(dropped.len(), 2, "one sent and one received");
        assert!(g.requester_for(B).is_none());
        assert!(g.requester_for(A).is_none());
    }

    #[test]
    fn following_is_directed_and_counted_on_the_followed_side() {
        let mut g = SocialGraph::new();
        assert_eq!(g.follow(A, B), Ok(true));
        assert_eq!(g.follow(C, B), Ok(true));
        assert!(g.is_following(A, B));
        assert!(!g.is_following(B, A), "following is one way");
        assert_eq!(g.follower_count(B), 2);
        assert_eq!(g.follower_count(A), 0);
        assert_eq!(g.follow(A, B), Ok(false), "a repeat is not a change");
        assert!(g.unfollow(A, B));
        assert_eq!(g.follower_count(B), 1);
        assert!(!g.unfollow(A, B));
        assert_eq!(g.follow(A, A), Err(SocialError::Self_));
    }

    #[test]
    fn a_lock_needs_a_follow_and_survives_until_unfollowed() {
        let mut g = SocialGraph::new();
        assert_eq!(g.lock_follow(A, B, true), Err(SocialError::NotFollowing));
        g.follow(A, B).unwrap();
        assert_eq!(g.lock_follow(A, B, true), Ok(true));
        assert_eq!(g.lock_follow(A, B, true), Ok(false));
        assert_eq!(g.following(A).collect::<Vec<_>>(), vec![(B, true)]);
        g.unfollow(A, B);
        g.follow(A, B).unwrap();
        assert_eq!(
            g.following(A).collect::<Vec<_>>(),
            vec![(B, false)],
            "a new follow starts unlocked"
        );
    }

    #[test]
    fn the_follow_cap_refuses_rather_than_evicts() {
        let mut g = SocialGraph::new();
        for n in 100..(100 + MAX_FOLLOWS as u32) {
            g.follow(A, UserId(n)).unwrap();
        }
        assert_eq!(g.follow(A, B), Err(SocialError::OwnListFull));
        assert_eq!(g.follow_count(A), MAX_FOLLOWS);
    }

    #[test]
    fn a_match_reject_keeps_both_players_apart() {
        let mut g = SocialGraph::new();
        assert_eq!(g.reject(A, B, RejectList::Match), Ok(true));
        assert!(g.rejects_either(RejectList::Match, A, B));
        assert!(
            g.rejects_either(RejectList::Match, B, A),
            "one refusal is enough in either direction"
        );
        assert!(
            !g.rejects_either(RejectList::Coop, A, B),
            "the two lists are separate"
        );
        assert!(!g.has_blocked(A, B), "a match reject is not a block");
        assert!(g.unreject(A, B, RejectList::Match));
        assert!(!g.rejects_either(RejectList::Match, A, B));
    }

    #[test]
    fn restored_follows_and_rejects_read_back() {
        let mut g = SocialGraph::new();
        g.restore_follows([(A, B, true)]);
        g.restore_rejects([(A, C, RejectList::Coop)]);
        assert_eq!(g.following(A).collect::<Vec<_>>(), vec![(B, true)]);
        assert_eq!(g.follower_count(B), 1);
        assert!(g.has_rejected(A, C, RejectList::Coop));
    }

    #[test]
    fn restoring_takes_both_directions_as_stored() {
        // A half-edge in storage stays a half-edge here. Repairing it silently
        // would hide a projector bug behind a graph that looks consistent.
        let mut g = SocialGraph::new();
        g.restore([(A, B)], [(A, C)]);
        assert!(g.are_friends(A, B));
        assert!(!g.are_friends(B, A));
        assert!(g.has_blocked(A, C));
    }
}
