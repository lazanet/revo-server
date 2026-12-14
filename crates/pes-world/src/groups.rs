//! Groups, which the game calls clubs.
//!
//! All of this is inferred. The recorded session has no group surface, so every
//! one of the twenty-two requests gets its default answer; the capture in
//! `corpus/seam/` is therefore only a check on reply ids, and it agrees on
//! every one.
//!
//! # The role byte is the whole design
//!
//! A per-player byte goes in the group-member record. The four places it is
//! written make it a role enum rather than a flag (inferred):
//!
//! - creating a group sets 3
//! - accepting an invitation, and being accepted as an applicant, set 1
//! - the permission toggle swaps 1 and 2
//! - applying to a group sets 4
//!
//! And the abandoned richer encoder carries a comment saying what a client did
//! with each value on screen: 0 broke the list, 1 could not invite, 2 could
//! invite, 3 could invite and sorted first. Those two readings agree. See
//! [`GroupRole`].
//!
//! # Membership is account-scoped
//!
//! Like friends, for the same reasons and with the same expansion at render
//! time. See `crate::social` and `docs/community-services.md` section 4.

use std::collections::{BTreeMap, HashMap};

use crate::ids::{GroupId, UserId};

/// Seats a new group has.
///
/// **Chosen, not observed.** Seats are per group (inferred) and no default is
/// known. The wire
/// carries occupancy and capacity as one byte each, which is the only real
/// constraint. Sixteen is a plausible club, and it is per-group state rather
/// than a constant so a deployment can change it without a protocol question.
pub const DEFAULT_GROUP_SLOTS: u8 = 16;

/// Longest group name, matching the field the wire carries it in.
pub const MAX_GROUP_NAME_LEN: usize = 48;

/// What a player is to a group.
///
/// The values are the recorded session's, and they are on the wire, so this is an enum
/// over a byte rather than a set of booleans. Zero is not a safe default:
/// a member rendered with zero stops the client loading the list (inferred), which is exactly what a first implementation would have written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupRole {
    /// Not in a group. Never appears in a member list.
    None,
    /// A member who cannot invite others.
    Member,
    /// A member who can invite others.
    Recruiter,
    /// The leader. Sorts first in the client's list.
    Leader,
    /// Has asked to join and is waiting on the leader.
    Applicant,
}

impl GroupRole {
    pub const fn code(self) -> u8 {
        match self {
            GroupRole::None => 0,
            GroupRole::Member => 1,
            GroupRole::Recruiter => 2,
            GroupRole::Leader => 3,
            GroupRole::Applicant => 4,
        }
    }

    pub const fn from_code(code: u8) -> Self {
        match code {
            1 => GroupRole::Member,
            2 => GroupRole::Recruiter,
            3 => GroupRole::Leader,
            4 => GroupRole::Applicant,
            _ => GroupRole::None,
        }
    }

    /// Whether this role counts towards the group's occupancy.
    ///
    /// An applicant does not (inferred: members and applicants are counted
    /// apart), so somebody waiting on the leader is not holding a seat.
    pub const fn is_member(self) -> bool {
        matches!(
            self,
            GroupRole::Member | GroupRole::Recruiter | GroupRole::Leader
        )
    }

    pub const fn may_invite(self) -> bool {
        matches!(self, GroupRole::Recruiter | GroupRole::Leader)
    }

    pub const fn is_leader(self) -> bool {
        matches!(self, GroupRole::Leader)
    }
}

/// Why a group operation could not be carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupError {
    NoSuchGroup,
    /// The player is already in a group. One at a time.
    AlreadyInGroup,
    NotInGroup,
    /// The operation needs the leader and this player is not.
    NotLeader,
    /// The player may not invite others.
    NotPermitted,
    GroupFull,
    NameTaken,
    NameTooLong,
    /// No application or invitation is outstanding to answer or withdraw.
    NoSuchRequest,
    /// One is already outstanding.
    RequestPending,
    /// That player is banned from this group.
    Banned,
    /// A leader cannot leave a group that still has other members.
    ///
    /// Without this check a group can lose its leader, which leaves it with
    /// nobody who can accept applicants, kick, or disband it. Hand it over
    /// or disband it.
    LeaderMustHandOver,
    Self_,
}

/// A group's mutable state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: GroupId,
    pub name: String,
    pub leader: UserId,
    /// Seats, including the leader. Per group (inferred).
    pub slots: u8,
    /// Free text the leader sets with `0x50f2`.
    pub comment: String,
    /// Whether the group is taking applications, and what it says about itself.
    ///
    /// A byte rather than a boolean, and what values beyond zero mean is not
    /// established, so it is carried rather than modelled.
    pub recruiting: u8,
    pub recruit_comment: String,
    // Standings. Only `matches` is written: a match concluded in the group's
    // own lobby counts one (see `Groups::count_match`). The rest stay zero
    // because both players of such a match belong to the same group, so a
    // per-group win, draw or loss has no meaning, and no group-versus-group
    // match is known. They are here because the info record has fields for
    // them, so leaving them out would mean the record could not be rendered.
    pub position: i32,
    pub points: i32,
    pub matches: u16,
    pub victories: u16,
    pub defeats: u16,
    pub draws: u16,
    pub level: i32,
    /// Accounts refused entry.
    pub banned: Vec<UserId>,
}

impl Group {
    /// A group as storage holds it, for [`Groups::restore`]: everything not
    /// stored starts where a new group does.
    pub fn restored(id: GroupId, name: String, leader: UserId) -> Self {
        Self::new(id, name, leader)
    }

    fn new(id: GroupId, name: String, leader: UserId) -> Self {
        Self {
            id,
            name,
            leader,
            slots: DEFAULT_GROUP_SLOTS,
            comment: String::new(),
            recruiting: 0,
            recruit_comment: String::new(),
            position: 0,
            points: 0,
            matches: 0,
            victories: 0,
            defeats: 0,
            draws: 0,
            level: 0,
            banned: Vec::new(),
        }
    }
}

/// Every group on one shard, and who belongs to which.
#[derive(Debug, Default)]
pub struct Groups {
    groups: BTreeMap<GroupId, Group>,
    /// Role of each account, including applicants.
    ///
    /// One entry per account, because a player is in at most one group. That is
    /// the inferred model too.
    roles: HashMap<UserId, (GroupId, GroupRole)>,
    next_id: i32,
    /// Outstanding invitations: group, inviter, invitee.
    invites: Vec<(GroupId, UserId, UserId)>,
    /// Outstanding offers of leadership: group, current leader, candidate.
    leader_offers: Vec<(GroupId, UserId, UserId)>,
    /// Invitations that wait for an answer however long it takes. See
    /// [`StandingInvite`].
    standing: Vec<StandingInvite>,
    /// When each outstanding application was made, where the caller said.
    applied_at: HashMap<UserId, i64>,
}

/// The two kinds of request between a player and a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupRequestKind {
    /// The player asked to join; the leader answers.
    Application,
    /// The group asked the player; the player answers.
    Invitation,
}

/// An invitation that waits until it is answered or withdrawn.
///
/// The fixed-binary era's invitation ([`Groups::invite`]) is live interface on
/// two screens and ends with either connection. PES 2021 lists invitations for
/// the invitee to answer later, so this kind is stored state, like an
/// application, and is evented so it survives a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingInvite {
    pub group: GroupId,
    pub by: UserId,
    pub to: UserId,
    /// Seconds since the Unix epoch, as the caller supplied it.
    pub at: i64,
}

/// What accepting a standing invitation also ended.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Joined {
    /// Other groups' invitations to the same player, now moot: a player is in
    /// one group at a time.
    pub closed_invites: Vec<GroupId>,
    /// The player's own application elsewhere, for the same reason.
    pub dropped_application: Option<GroupId>,
}

impl Groups {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            ..Self::default()
        }
    }

    /// Seed from stored state at start-up, before any connection is accepted.
    pub fn restore(
        &mut self,
        groups: impl IntoIterator<Item = Group>,
        members: impl IntoIterator<Item = (UserId, GroupId, GroupRole)>,
    ) {
        for g in groups {
            self.next_id = self.next_id.max(g.id.get().saturating_add(1));
            self.groups.insert(g.id, g);
        }
        for (user, group, role) in members {
            self.roles.insert(user, (group, role));
        }
    }

    /// Never hand out an id at or below `highest`.
    ///
    /// For ids storage holds that [`Self::restore`] does not bring back: a
    /// disbanded group keeps its stored row, so a new group given its id would
    /// be written over it.
    pub fn reserve_through(&mut self, highest: GroupId) {
        self.next_id = self.next_id.max(highest.get().saturating_add(1));
    }

    /// Count one more match played in the group's lobby and return the new
    /// total, or `None` for a group that does not exist. Saturates rather
    /// than wrapping the 16-bit field.
    pub fn count_match(&mut self, id: GroupId) -> Option<u16> {
        let g = self.groups.get_mut(&id)?;
        g.matches = g.matches.saturating_add(1);
        Some(g.matches)
    }

    pub fn get(&self, id: GroupId) -> Option<&Group> {
        self.groups.get(&id)
    }

    pub fn count(&self) -> usize {
        self.groups.len()
    }

    /// The group and role of an account, if it has one.
    pub fn role_of(&self, user: UserId) -> Option<(GroupId, GroupRole)> {
        self.roles.get(&user).copied()
    }

    /// The group an account belongs to as a member, ignoring an application.
    ///
    /// An applicant has a group id but is not in the group, and every leader
    /// operation has to tell the difference.
    pub fn group_of(&self, user: UserId) -> Option<GroupId> {
        match self.roles.get(&user) {
            Some((g, r)) if r.is_member() => Some(*g),
            _ => None,
        }
    }

    /// Members of a group, leaders first then by account, applicants excluded.
    ///
    /// Ordered rather than left to a hash map, because the client shows this as
    /// a list (inferred). Leader first matches what role 3 does on screen.
    pub fn members(&self, group: GroupId) -> Vec<(UserId, GroupRole)> {
        let mut out: Vec<(UserId, GroupRole)> = self
            .roles
            .iter()
            .filter(|(_, (g, r))| *g == group && r.is_member())
            .map(|(u, (_, r))| (*u, *r))
            .collect();
        out.sort_by_key(|(u, r)| (std::cmp::Reverse(r.code()), *u));
        out
    }

    pub fn applicants(&self, group: GroupId) -> Vec<UserId> {
        let mut out: Vec<UserId> = self
            .roles
            .iter()
            .filter(|(_, (g, r))| *g == group && *r == GroupRole::Applicant)
            .map(|(u, _)| *u)
            .collect();
        out.sort();
        out
    }

    pub fn member_count(&self, group: GroupId) -> usize {
        self.roles
            .values()
            .filter(|(g, r)| *g == group && r.is_member())
            .count()
    }

    fn is_full(&self, group: GroupId) -> bool {
        let Some(g) = self.groups.get(&group) else {
            return true;
        };
        self.member_count(group) >= g.slots as usize
    }

    /// Groups whose name matches, by the same rule player search uses.
    pub fn search(&self, name: &str, exact: bool) -> Vec<&Group> {
        if name.is_empty() {
            return Vec::new();
        }
        let needle = name.to_uppercase();
        let mut out: Vec<&Group> = self
            .groups
            .values()
            .filter(|g| {
                let hay = g.name.to_uppercase();
                if exact {
                    hay == needle
                } else {
                    hay.contains(&needle)
                }
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        out
    }

    pub fn name_taken(&self, name: &str) -> bool {
        let name = name.to_uppercase();
        self.groups.values().any(|g| g.name.to_uppercase() == name)
    }

    pub fn create(&mut self, leader: UserId, name: String) -> Result<GroupId, GroupError> {
        self.create_in(leader, name, |_| true)
    }

    /// [`Groups::create`] where a name is taken only by a group `shares_names`
    /// accepts. Titles keep their own clans, so the same name in two titles is
    /// two clans.
    pub fn create_in(
        &mut self,
        leader: UserId,
        name: String,
        shares_names: impl Fn(&Group) -> bool,
    ) -> Result<GroupId, GroupError> {
        if self
            .roles
            .get(&leader)
            .is_some_and(|(_, r)| *r != GroupRole::None)
        {
            return Err(GroupError::AlreadyInGroup);
        }
        if name.is_empty() || name.len() > MAX_GROUP_NAME_LEN {
            return Err(GroupError::NameTooLong);
        }
        let upper = name.to_uppercase();
        if self
            .groups
            .values()
            .any(|g| shares_names(g) && g.name.to_uppercase() == upper)
        {
            return Err(GroupError::NameTaken);
        }
        let id = GroupId(self.next_id);
        self.next_id += 1;
        self.groups.insert(id, Group::new(id, name, leader));
        // The creator is the leader, role 3 (inferred).
        self.roles.insert(leader, (id, GroupRole::Leader));
        Ok(id)
    }

    /// Ask to join. The leader decides later.
    pub fn apply(&mut self, user: UserId, group: GroupId) -> Result<(), GroupError> {
        let Some(g) = self.groups.get(&group) else {
            return Err(GroupError::NoSuchGroup);
        };
        if g.banned.contains(&user) {
            return Err(GroupError::Banned);
        }
        match self.roles.get(&user) {
            Some((_, GroupRole::Applicant)) => return Err(GroupError::RequestPending),
            Some((_, r)) if r.is_member() => return Err(GroupError::AlreadyInGroup),
            _ => {}
        }
        if self.is_full(group) {
            return Err(GroupError::GroupFull);
        }
        self.roles.insert(user, (group, GroupRole::Applicant));
        Ok(())
    }

    /// Withdraw an application.
    pub fn cancel_application(&mut self, user: UserId) -> Result<GroupId, GroupError> {
        match self.roles.get(&user) {
            Some((g, GroupRole::Applicant)) => {
                let g = *g;
                self.roles.remove(&user);
                self.applied_at.remove(&user);
                Ok(g)
            }
            _ => Err(GroupError::NoSuchRequest),
        }
    }

    /// A leader's answer to an applicant.
    pub fn decide_applicant(
        &mut self,
        leader: UserId,
        applicant: UserId,
        accept: bool,
    ) -> Result<GroupId, GroupError> {
        let group = self.leading(leader)?;
        match self.roles.get(&applicant) {
            Some((g, GroupRole::Applicant)) if *g == group => {}
            _ => return Err(GroupError::NoSuchRequest),
        }
        if !accept {
            self.roles.remove(&applicant);
            self.applied_at.remove(&applicant);
            return Ok(group);
        }
        if self.is_full(group) {
            return Err(GroupError::GroupFull);
        }
        self.applied_at.remove(&applicant);
        // Accepted applicants join as plain members: 1, not 2 (inferred), so a
        // new member cannot invite until the leader says so.
        self.roles.insert(applicant, (group, GroupRole::Member));
        Ok(group)
    }

    /// Offer somebody a place. Only a leader or a recruiter may.
    pub fn invite(&mut self, by: UserId, target: UserId) -> Result<GroupId, GroupError> {
        if by == target {
            return Err(GroupError::Self_);
        }
        let Some((group, role)) = self.role_of(by) else {
            return Err(GroupError::NotInGroup);
        };
        if !role.may_invite() {
            return Err(GroupError::NotPermitted);
        }
        if self
            .groups
            .get(&group)
            .is_some_and(|g| g.banned.contains(&target))
        {
            return Err(GroupError::Banned);
        }
        if self.roles.get(&target).is_some_and(|(_, r)| r.is_member()) {
            return Err(GroupError::AlreadyInGroup);
        }
        if self.invites.iter().any(|(_, _, t)| *t == target) {
            return Err(GroupError::RequestPending);
        }
        if self.is_full(group) {
            return Err(GroupError::GroupFull);
        }
        self.invites.push((group, by, target));
        Ok(group)
    }

    /// Answer an invitation. Returns the group and who sent it.
    pub fn respond_to_invite(
        &mut self,
        user: UserId,
        accept: bool,
    ) -> Result<(GroupId, UserId), GroupError> {
        let idx = self
            .invites
            .iter()
            .position(|(_, _, t)| *t == user)
            .ok_or(GroupError::NoSuchRequest)?;
        let (group, from, _) = self.invites[idx];
        if !accept {
            self.invites.remove(idx);
            return Ok((group, from));
        }
        // Checked again on acceptance, not only on the offer: the group may have
        // filled up in between, and acceptance has the reply packets to say so.
        if self.is_full(group) {
            return Err(GroupError::GroupFull);
        }
        if self.roles.get(&user).is_some_and(|(_, r)| r.is_member()) {
            return Err(GroupError::AlreadyInGroup);
        }
        self.invites.remove(idx);
        self.roles.insert(user, (group, GroupRole::Member));
        Ok((group, from))
    }

    /// Withdraw an invitation. Returns who it was to.
    pub fn cancel_invite(&mut self, by: UserId) -> Result<UserId, GroupError> {
        let idx = self
            .invites
            .iter()
            .position(|(_, f, _)| *f == by)
            .ok_or(GroupError::NoSuchRequest)?;
        Ok(self.invites.remove(idx).2)
    }

    pub fn pending_invite_for(&self, user: UserId) -> Option<(GroupId, UserId)> {
        self.invites
            .iter()
            .find(|(_, _, t)| *t == user)
            .map(|(g, f, _)| (*g, *f))
    }

    /// Remove a member. A leader kicks; anybody may remove themselves.
    pub fn kick(&mut self, by: UserId, target: UserId) -> Result<GroupId, GroupError> {
        let group = self.leading(by)?;
        if by == target {
            return Err(GroupError::Self_);
        }
        match self.roles.get(&target) {
            Some((g, r)) if *g == group && r.is_member() => {}
            _ => return Err(GroupError::NotInGroup),
        }
        self.roles.remove(&target);
        Ok(group)
    }

    /// Leave a group.
    ///
    /// A leader may not walk out of a group that still has other members: it
    /// would be left with nobody who can accept applicants, kick or disband it.
    pub fn leave(&mut self, user: UserId) -> Result<GroupId, GroupError> {
        let Some((group, role)) = self.role_of(user) else {
            return Err(GroupError::NotInGroup);
        };
        if !role.is_member() {
            return Err(GroupError::NotInGroup);
        }
        if role.is_leader() && self.member_count(group) > 1 {
            return Err(GroupError::LeaderMustHandOver);
        }
        self.roles.remove(&user);
        // A group whose last member walks out is gone, along with anybody still
        // waiting to be let into it.
        if self.member_count(group) == 0 {
            self.groups.remove(&group);
            self.roles.retain(|_, (g, _)| *g != group);
            self.invites.retain(|(g, _, _)| *g != group);
            self.leader_offers.retain(|(g, _, _)| *g != group);
            self.forget_group_requests(group);
        }
        Ok(group)
    }

    /// Disband a group. Leader only. Returns everyone who was in it.
    pub fn disband(&mut self, by: UserId) -> Result<(GroupId, Vec<UserId>), GroupError> {
        let group = self.leading(by)?;
        let affected: Vec<UserId> = self
            .roles
            .iter()
            .filter(|(_, (g, _))| *g == group)
            .map(|(u, _)| *u)
            .collect();
        self.groups.remove(&group);
        self.roles.retain(|_, (g, _)| *g != group);
        self.invites.retain(|(g, _, _)| *g != group);
        self.leader_offers.retain(|(g, _, _)| *g != group);
        self.forget_group_requests(group);
        Ok((group, affected))
    }

    /// Swap a member between "can invite" and "cannot". Leader only.
    ///
    /// A toggle rather than a set, because that is what the request carries: it
    /// names a player and nothing else, so the current value decides the new
    /// one (inferred).
    pub fn toggle_invite_permission(
        &mut self,
        by: UserId,
        target: UserId,
    ) -> Result<(GroupId, GroupRole), GroupError> {
        let group = self.leading(by)?;
        let role = match self.roles.get(&target) {
            Some((g, r)) if *g == group && r.is_member() => *r,
            _ => return Err(GroupError::NotInGroup),
        };
        // The leader's own role is not part of the toggle. Swapping it would
        // demote the group's only leader by accident.
        let next = match role {
            GroupRole::Member => GroupRole::Recruiter,
            GroupRole::Recruiter => GroupRole::Member,
            _ => return Err(GroupError::NotPermitted),
        };
        self.roles.insert(target, (group, next));
        Ok((group, next))
    }

    /// Offer leadership to a member.
    pub fn offer_leadership(&mut self, by: UserId, target: UserId) -> Result<GroupId, GroupError> {
        let group = self.leading(by)?;
        if by == target {
            return Err(GroupError::Self_);
        }
        match self.roles.get(&target) {
            Some((g, r)) if *g == group && r.is_member() => {}
            _ => return Err(GroupError::NotInGroup),
        }
        if self.leader_offers.iter().any(|(g, _, _)| *g == group) {
            return Err(GroupError::RequestPending);
        }
        self.leader_offers.push((group, by, target));
        Ok(group)
    }

    /// Answer an offer of leadership. Returns the group and the old leader.
    pub fn respond_to_leadership(
        &mut self,
        user: UserId,
        accept: bool,
    ) -> Result<(GroupId, UserId), GroupError> {
        let idx = self
            .leader_offers
            .iter()
            .position(|(_, _, t)| *t == user)
            .ok_or(GroupError::NoSuchRequest)?;
        let (group, from, _) = self.leader_offers.remove(idx);
        if !accept {
            return Ok((group, from));
        }
        // The old leader steps down to a recruiter rather than to a plain
        // member: 2, not 1 (inferred).
        self.roles.insert(from, (group, GroupRole::Recruiter));
        self.roles.insert(user, (group, GroupRole::Leader));
        if let Some(g) = self.groups.get_mut(&group) {
            g.leader = user;
        }
        Ok((group, from))
    }

    /// The leader withdraws the offer of leadership they made. Returns the group
    /// and the candidate it was made to.
    pub fn cancel_leadership_offer(&mut self, by: UserId) -> Result<(GroupId, UserId), GroupError> {
        let group = self.leading(by)?;
        let idx = self
            .leader_offers
            .iter()
            .position(|(g, f, _)| *g == group && *f == by)
            .ok_or(GroupError::NoSuchRequest)?;
        let (group, _, target) = self.leader_offers.remove(idx);
        Ok((group, target))
    }

    /// Ban a player from the group: they lose any place or application in it and
    /// can neither apply nor be invited again until unbanned.
    pub fn ban(&mut self, by: UserId, target: UserId) -> Result<GroupId, GroupError> {
        let group = self.leading(by)?;
        if by == target {
            return Err(GroupError::Self_);
        }
        let g = self.groups.get_mut(&group).expect("checked");
        if g.banned.contains(&target) {
            return Err(GroupError::Banned);
        }
        g.banned.push(target);
        if matches!(self.roles.get(&target), Some((tg, _)) if *tg == group) {
            self.roles.remove(&target);
        }
        self.invites
            .retain(|(ig, _, t)| !(*ig == group && *t == target));
        self.leader_offers
            .retain(|(og, _, t)| !(*og == group && *t == target));
        Ok(group)
    }

    /// Lift a ban. Fails with `NoSuchRequest` for a player who is not banned.
    pub fn unban(&mut self, by: UserId, target: UserId) -> Result<GroupId, GroupError> {
        let group = self.leading(by)?;
        let g = self.groups.get_mut(&group).expect("checked");
        let before = g.banned.len();
        g.banned.retain(|u| *u != target);
        if g.banned.len() == before {
            return Err(GroupError::NoSuchRequest);
        }
        Ok(group)
    }

    /// The accounts banned from a group, oldest ban first.
    pub fn banned(&self, group: GroupId) -> Vec<UserId> {
        self.groups
            .get(&group)
            .map(|g| g.banned.clone())
            .unwrap_or_default()
    }

    pub fn pending_leadership_for(&self, user: UserId) -> Option<(GroupId, UserId)> {
        self.leader_offers
            .iter()
            .find(|(_, _, t)| *t == user)
            .map(|(g, f, _)| (*g, *f))
    }

    pub fn set_comment(&mut self, by: UserId, comment: String) -> Result<GroupId, GroupError> {
        let group = self.leading(by)?;
        self.groups.get_mut(&group).expect("checked").comment = comment;
        Ok(group)
    }

    pub fn set_recruiting(
        &mut self,
        by: UserId,
        recruiting: u8,
        comment: String,
    ) -> Result<GroupId, GroupError> {
        let group = self.leading(by)?;
        let g = self.groups.get_mut(&group).expect("checked");
        g.recruiting = recruiting;
        g.recruit_comment = comment;
        Ok(group)
    }

    /// Drop every request this account is either end of.
    ///
    /// Called on disconnect, like the friend equivalent. An invitation is live
    /// interface on both screens. An application is not: it is stored state the
    /// leader answers later, so it survives.
    pub fn forget_requests(&mut self, user: UserId) -> Vec<UserId> {
        let mut told = Vec::new();
        self.invites.retain(|(_, f, t)| {
            if *f == user || *t == user {
                told.push(if *f == user { *t } else { *f });
                false
            } else {
                true
            }
        });
        self.leader_offers.retain(|(_, f, t)| {
            if *f == user || *t == user {
                told.push(if *f == user { *t } else { *f });
                false
            } else {
                true
            }
        });
        told
    }

    /// The group this account leads, or a refusal.
    fn leading(&self, user: UserId) -> Result<GroupId, GroupError> {
        match self.roles.get(&user) {
            Some((g, GroupRole::Leader)) => Ok(*g),
            Some((_, r)) if r.is_member() => Err(GroupError::NotLeader),
            _ => Err(GroupError::NotInGroup),
        }
    }
}

/// Groups named by their leader, standing invitations, and dated applications.
///
/// What PES 2021's clans need beyond the model above. Kept apart so the
/// fixed-binary era's live invitations keep their own rules: those end with a
/// connection, these wait.
impl Groups {
    /// Every group, in id order.
    pub fn all(&self) -> impl Iterator<Item = &Group> {
        self.groups.values()
    }

    /// The group this account leads.
    pub fn led_by(&self, user: UserId) -> Option<GroupId> {
        self.leading(user).ok()
    }

    /// [`Self::apply`], remembering when.
    pub fn apply_at(&mut self, user: UserId, group: GroupId, at: i64) -> Result<(), GroupError> {
        self.apply(user, group)?;
        self.applied_at.insert(user, at);
        Ok(())
    }

    /// The group this account is waiting to be let into, and since when (0 if
    /// the application was made without a time).
    pub fn application_of(&self, user: UserId) -> Option<(GroupId, i64)> {
        match self.roles.get(&user) {
            Some((g, GroupRole::Applicant)) => {
                Some((*g, self.applied_at.get(&user).copied().unwrap_or(0)))
            }
            _ => None,
        }
    }

    /// Invite somebody to the sender's group, to be answered whenever.
    ///
    /// The same permissions as [`Self::invite`]. Several groups may invite the
    /// same player at once; one group may not invite them twice.
    pub fn offer_place(&mut self, by: UserId, to: UserId, at: i64) -> Result<GroupId, GroupError> {
        if by == to {
            return Err(GroupError::Self_);
        }
        let group = match self.role_of(by) {
            Some((g, r)) if r.may_invite() => g,
            Some((_, r)) if r.is_member() => return Err(GroupError::NotPermitted),
            _ => return Err(GroupError::NotInGroup),
        };
        if self
            .groups
            .get(&group)
            .is_some_and(|g| g.banned.contains(&to))
        {
            return Err(GroupError::Banned);
        }
        if self.roles.get(&to).is_some_and(|(_, r)| r.is_member()) {
            return Err(GroupError::AlreadyInGroup);
        }
        if self.standing.iter().any(|s| s.group == group && s.to == to) {
            return Err(GroupError::RequestPending);
        }
        if self.is_full(group) {
            return Err(GroupError::GroupFull);
        }
        self.standing.push(StandingInvite { group, by, to, at });
        Ok(group)
    }

    /// Withdraw the invitation the sender's group made to `to`.
    pub fn withdraw_offer(&mut self, by: UserId, to: UserId) -> Result<GroupId, GroupError> {
        let group = match self.role_of(by) {
            Some((g, r)) if r.may_invite() => g,
            Some((_, r)) if r.is_member() => return Err(GroupError::NotPermitted),
            _ => return Err(GroupError::NotInGroup),
        };
        let idx = self
            .standing
            .iter()
            .position(|s| s.group == group && s.to == to)
            .ok_or(GroupError::NoSuchRequest)?;
        self.standing.remove(idx);
        Ok(group)
    }

    /// Answer `group`'s invitation to `user`.
    ///
    /// Accepting makes them a plain member (inferred), and ends whatever else they were waiting on,
    /// since a player is in one group at a time.
    pub fn answer_offer(
        &mut self,
        user: UserId,
        group: GroupId,
        accept: bool,
    ) -> Result<Joined, GroupError> {
        let idx = self
            .standing
            .iter()
            .position(|s| s.group == group && s.to == user)
            .ok_or(GroupError::NoSuchRequest)?;
        if !accept {
            self.standing.remove(idx);
            return Ok(Joined::default());
        }
        if self.roles.get(&user).is_some_and(|(_, r)| r.is_member()) {
            return Err(GroupError::AlreadyInGroup);
        }
        if self.is_full(group) {
            return Err(GroupError::GroupFull);
        }
        let mut joined = Joined::default();
        if let Some((applied, GroupRole::Applicant)) = self.roles.get(&user).copied() {
            joined.dropped_application = Some(applied);
            self.applied_at.remove(&user);
        }
        joined.closed_invites = self.close_offers_to(user);
        joined.closed_invites.retain(|g| *g != group);
        self.roles.insert(user, (group, GroupRole::Member));
        Ok(joined)
    }

    /// Enter a group with nobody approving, as a plain member. Ends whatever
    /// else the player was waiting on, as [`Self::answer_offer`] does.
    pub fn join(&mut self, user: UserId, group: GroupId) -> Result<Joined, GroupError> {
        let Some(g) = self.groups.get(&group) else {
            return Err(GroupError::NoSuchGroup);
        };
        if g.banned.contains(&user) {
            return Err(GroupError::Banned);
        }
        if self.roles.get(&user).is_some_and(|(_, r)| r.is_member()) {
            return Err(GroupError::AlreadyInGroup);
        }
        if self.is_full(group) {
            return Err(GroupError::GroupFull);
        }
        let mut joined = Joined::default();
        if let Some((applied, GroupRole::Applicant)) = self.roles.get(&user).copied() {
            joined.dropped_application = Some(applied);
            self.applied_at.remove(&user);
        }
        joined.closed_invites = self.close_offers_to(user);
        self.roles.insert(user, (group, GroupRole::Member));
        Ok(joined)
    }

    /// Every standing invitation to this account, oldest first.
    pub fn offers_to(&self, user: UserId) -> Vec<&StandingInvite> {
        self.standing.iter().filter(|s| s.to == user).collect()
    }

    /// Every standing invitation this group has made, oldest first.
    pub fn offers_from(&self, group: GroupId) -> Vec<&StandingInvite> {
        self.standing.iter().filter(|s| s.group == group).collect()
    }

    /// End every standing invitation to this account, returning whose they
    /// were. For a player who has just joined a group some other way.
    pub fn close_offers_to(&mut self, user: UserId) -> Vec<GroupId> {
        let mut closed = Vec::new();
        self.standing.retain(|s| {
            if s.to == user {
                closed.push(s.group);
                false
            } else {
                true
            }
        });
        closed
    }

    /// Change what the leader may change. `None` leaves a setting alone.
    pub fn set_settings(
        &mut self,
        by: UserId,
        name: Option<String>,
        recruiting: Option<u8>,
        comment: Option<String>,
    ) -> Result<GroupId, GroupError> {
        self.set_settings_in(by, name, recruiting, comment, |_| true)
    }

    /// [`Groups::set_settings`] where a new name clashes only with a group
    /// `shares_names` accepts, as in [`Groups::create_in`].
    pub fn set_settings_in(
        &mut self,
        by: UserId,
        name: Option<String>,
        recruiting: Option<u8>,
        comment: Option<String>,
        shares_names: impl Fn(&Group) -> bool,
    ) -> Result<GroupId, GroupError> {
        let group = self.leading(by)?;
        if let Some(name) = &name {
            if name.is_empty() || name.len() > MAX_GROUP_NAME_LEN {
                return Err(GroupError::NameTooLong);
            }
            let upper = name.to_uppercase();
            if self
                .groups
                .values()
                .any(|g| g.id != group && shares_names(g) && g.name.to_uppercase() == upper)
            {
                return Err(GroupError::NameTaken);
            }
        }
        let g = self
            .groups
            .get_mut(&group)
            .expect("a leader's group exists");
        if let Some(name) = name {
            g.name = name;
        }
        if let Some(recruiting) = recruiting {
            g.recruiting = recruiting;
        }
        if let Some(comment) = comment {
            g.comment = comment;
        }
        Ok(group)
    }

    /// Seed standing invitations and applications from stored state, after
    /// [`Self::restore`].
    pub fn restore_requests(
        &mut self,
        standing: impl IntoIterator<Item = StandingInvite>,
        applications: impl IntoIterator<Item = (UserId, GroupId, i64)>,
    ) {
        self.standing.extend(standing);
        for (user, group, at) in applications {
            self.roles.insert(user, (group, GroupRole::Applicant));
            self.applied_at.insert(user, at);
        }
    }

    /// Drop what was waiting on a group that has just gone.
    fn forget_group_requests(&mut self, group: GroupId) {
        self.standing.retain(|s| s.group != group);
        let roles = &self.roles;
        self.applied_at
            .retain(|u, _| matches!(roles.get(u), Some((_, GroupRole::Applicant))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: UserId = UserId(1);
    const B: UserId = UserId(2);
    const C: UserId = UserId(3);

    fn with_group() -> (Groups, GroupId) {
        let mut g = Groups::new();
        let id = g.create(A, "Playmakers".into()).expect("created");
        (g, id)
    }

    #[test]
    fn the_role_codes_are_the_inferred_ones() {
        // Inferred: creation writes 3, accepting an invitation and an applicant
        // both write 1, the permission toggle swaps 1 and 2, and applying
        // writes 4.
        for (role, code) in [
            (GroupRole::None, 0u8),
            (GroupRole::Member, 1),
            (GroupRole::Recruiter, 2),
            (GroupRole::Leader, 3),
            (GroupRole::Applicant, 4),
        ] {
            assert_eq!(role.code(), code);
            assert_eq!(GroupRole::from_code(code), role);
        }
    }

    #[test]
    fn an_applicant_is_not_a_member() {
        // The distinction the whole model turns on: somebody waiting on the
        // leader is not holding a seat (inferred).
        assert!(!GroupRole::Applicant.is_member());
        assert!(GroupRole::Member.is_member());
        assert!(GroupRole::Leader.is_member());
    }

    #[test]
    fn creating_a_group_makes_the_creator_its_leader() {
        let (g, id) = with_group();
        assert_eq!(g.role_of(A), Some((id, GroupRole::Leader)));
        assert_eq!(g.members(id), vec![(A, GroupRole::Leader)]);
    }

    #[test]
    fn a_name_cannot_be_taken_twice() {
        let (mut g, _) = with_group();
        assert_eq!(g.create(B, "playmakers".into()), Err(GroupError::NameTaken));
        assert!(g.create(B, "Other".into()).is_ok());
    }

    #[test]
    fn a_name_is_taken_only_inside_the_scope_the_caller_names() {
        let (mut g, _) = with_group();
        // B's title has no clan of A's, so the name is free for B.
        assert!(g.create_in(B, "playmakers".into(), |_| false).is_ok());
        // C shares a scope with A and B, so the name is taken.
        assert_eq!(
            g.create_in(C, "Playmakers".into(), |_| true),
            Err(GroupError::NameTaken)
        );
        // A rename follows the same scope.
        assert!(g
            .set_settings_in(B, Some("PLAYMAKERS".into()), None, None, |_| false)
            .is_ok());
        assert_eq!(
            g.set_settings_in(B, Some("PLAYMAKERS".into()), None, None, |_| true),
            Err(GroupError::NameTaken)
        );
    }

    #[test]
    fn nobody_is_in_two_groups() {
        let (mut g, _) = with_group();
        assert_eq!(g.create(A, "Other".into()), Err(GroupError::AlreadyInGroup));
    }

    #[test]
    fn an_application_waits_for_the_leader_and_holds_no_seat() {
        let (mut g, id) = with_group();
        g.apply(B, id).expect("applied");
        assert_eq!(g.applicants(id), vec![B]);
        assert_eq!(g.member_count(id), 1, "the applicant is not a member yet");
        assert_eq!(g.group_of(B), None);

        g.decide_applicant(A, B, true).expect("accepted");
        assert_eq!(g.role_of(B), Some((id, GroupRole::Member)));
        assert!(g.applicants(id).is_empty());
        assert_eq!(g.member_count(id), 2);
    }

    #[test]
    fn an_accepted_applicant_cannot_invite_until_told_otherwise() {
        // Role 1, not 2 (inferred).
        let (mut g, id) = with_group();
        g.apply(B, id).unwrap();
        g.decide_applicant(A, B, true).unwrap();
        assert!(!GroupRole::Member.may_invite());
        assert_eq!(g.invite(B, C), Err(GroupError::NotPermitted));
    }

    #[test]
    fn the_permission_toggle_swaps_the_two_member_roles_and_nothing_else() {
        let (mut g, id) = with_group();
        g.apply(B, id).unwrap();
        g.decide_applicant(A, B, true).unwrap();

        assert_eq!(
            g.toggle_invite_permission(A, B),
            Ok((id, GroupRole::Recruiter))
        );
        assert!(g.invite(B, C).is_ok());
        assert_eq!(
            g.toggle_invite_permission(A, B),
            Ok((id, GroupRole::Member))
        );
        // Toggling the leader would demote the group's only leader by accident.
        assert_eq!(
            g.toggle_invite_permission(A, A),
            Err(GroupError::NotPermitted)
        );
    }

    #[test]
    fn declining_an_applicant_removes_them_without_joining() {
        let (mut g, id) = with_group();
        g.apply(B, id).unwrap();
        g.decide_applicant(A, B, false).expect("declined");
        assert!(g.applicants(id).is_empty());
        assert_eq!(g.role_of(B), None);
    }

    #[test]
    fn only_a_leader_answers_applicants() {
        let (mut g, id) = with_group();
        g.apply(B, id).unwrap();
        g.decide_applicant(A, B, true).unwrap();
        g.apply(C, id).unwrap();
        assert_eq!(g.decide_applicant(B, C, true), Err(GroupError::NotLeader));
    }

    #[test]
    fn an_invitation_is_answered_by_its_target() {
        let (mut g, id) = with_group();
        g.invite(A, B).expect("invited");
        assert_eq!(g.pending_invite_for(B), Some((id, A)));
        assert_eq!(g.respond_to_invite(B, true), Ok((id, A)));
        assert_eq!(g.role_of(B), Some((id, GroupRole::Member)));
    }

    #[test]
    fn a_declined_invitation_leaves_no_trace() {
        let (mut g, id) = with_group();
        g.invite(A, B).unwrap();
        assert_eq!(g.respond_to_invite(B, false), Ok((id, A)));
        assert_eq!(g.role_of(B), None);
        assert_eq!(g.respond_to_invite(B, true), Err(GroupError::NoSuchRequest));
    }

    #[test]
    fn an_invitation_can_be_withdrawn() {
        let (mut g, _) = with_group();
        g.invite(A, B).unwrap();
        assert_eq!(g.cancel_invite(A), Ok(B));
        assert_eq!(g.respond_to_invite(B, true), Err(GroupError::NoSuchRequest));
    }

    #[test]
    fn a_full_group_is_checked_again_when_the_invitation_is_answered() {
        // It can fill up in between, and accepting is where the reply packets
        // can say so.
        let mut g = Groups::new();
        let id = g.create(A, "Small".into()).unwrap();
        g.groups.get_mut(&id).unwrap().slots = 2;
        g.invite(A, B).unwrap();
        g.invite(A, C).unwrap();
        assert!(g.respond_to_invite(B, true).is_ok());
        assert_eq!(g.respond_to_invite(C, true), Err(GroupError::GroupFull));
    }

    #[test]
    fn a_leader_can_withdraw_an_offer_of_leadership() {
        let (mut g, _) = with_group();
        g.invite(A, B).unwrap();
        g.respond_to_invite(B, true).unwrap();
        g.offer_leadership(A, B).unwrap();
        assert_eq!(g.cancel_leadership_offer(B), Err(GroupError::NotLeader));
        let (_, target) = g.cancel_leadership_offer(A).unwrap();
        assert_eq!(target, B);
        assert_eq!(g.pending_leadership_for(B), None);
        assert_eq!(
            g.cancel_leadership_offer(A),
            Err(GroupError::NoSuchRequest),
            "nothing left to withdraw"
        );
        // The slot is free again for a new offer.
        assert!(g.offer_leadership(A, B).is_ok());
    }

    #[test]
    fn banning_removes_the_player_and_unbanning_lets_them_back() {
        let (mut g, id) = with_group();
        g.invite(A, B).unwrap();
        g.respond_to_invite(B, true).unwrap();
        assert_eq!(g.ban(A, A), Err(GroupError::Self_));
        assert_eq!(g.ban(B, A), Err(GroupError::NotLeader));
        assert_eq!(g.ban(A, B), Ok(id));
        assert_eq!(g.group_of(B), None, "a banned member is out of the group");
        assert_eq!(g.banned(id), vec![B]);
        assert_eq!(g.ban(A, B), Err(GroupError::Banned));
        assert_eq!(g.apply(B, id), Err(GroupError::Banned));
        assert_eq!(g.unban(B, B), Err(GroupError::NotInGroup));
        assert_eq!(g.unban(A, C), Err(GroupError::NoSuchRequest));
        assert_eq!(g.unban(A, B), Ok(id));
        assert!(g.banned(id).is_empty());
        assert!(g.apply(B, id).is_ok());
    }

    #[test]
    fn a_banned_player_cannot_apply_or_be_invited() {
        let (mut g, id) = with_group();
        g.groups.get_mut(&id).unwrap().banned.push(B);
        assert_eq!(g.apply(B, id), Err(GroupError::Banned));
        assert_eq!(g.invite(A, B), Err(GroupError::Banned));
    }

    #[test]
    fn a_leader_cannot_walk_out_on_a_group_that_still_has_members() {
        // Otherwise a group could lose its leader, which leaves nobody who can
        // accept applicants, kick, or disband it.
        let (mut g, id) = with_group();
        g.invite(A, B).unwrap();
        g.respond_to_invite(B, true).unwrap();
        assert_eq!(g.leave(A), Err(GroupError::LeaderMustHandOver));
        assert_eq!(g.member_count(id), 2);
    }

    #[test]
    fn the_last_member_leaving_closes_the_group() {
        let (mut g, id) = with_group();
        g.apply(B, id).unwrap();
        assert_eq!(g.leave(A), Ok(id));
        assert!(g.get(id).is_none());
        assert_eq!(
            g.role_of(B),
            None,
            "an applicant to a group that is gone is not waiting"
        );
    }

    #[test]
    fn handing_over_leaves_the_old_leader_able_to_invite() {
        // The outgoing leader becomes 2, not 1 (inferred).
        let (mut g, id) = with_group();
        g.invite(A, B).unwrap();
        g.respond_to_invite(B, true).unwrap();
        g.offer_leadership(A, B).expect("offered");
        assert_eq!(g.respond_to_leadership(B, true), Ok((id, A)));
        assert_eq!(g.role_of(B), Some((id, GroupRole::Leader)));
        assert_eq!(g.role_of(A), Some((id, GroupRole::Recruiter)));
        assert_eq!(g.get(id).unwrap().leader, B);
    }

    #[test]
    fn a_declined_handover_changes_nothing() {
        let (mut g, id) = with_group();
        g.invite(A, B).unwrap();
        g.respond_to_invite(B, true).unwrap();
        g.offer_leadership(A, B).unwrap();
        assert_eq!(g.respond_to_leadership(B, false), Ok((id, A)));
        assert_eq!(g.role_of(A), Some((id, GroupRole::Leader)));
        assert_eq!(g.role_of(B), Some((id, GroupRole::Member)));
    }

    #[test]
    fn leadership_is_only_offered_to_a_member() {
        let (mut g, _) = with_group();
        assert_eq!(g.offer_leadership(A, C), Err(GroupError::NotInGroup));
    }

    #[test]
    fn disbanding_takes_everyone_with_it_including_applicants() {
        let (mut g, id) = with_group();
        g.invite(A, B).unwrap();
        g.respond_to_invite(B, true).unwrap();
        g.apply(C, id).unwrap();

        let (gone, affected) = g.disband(A).expect("disbanded");
        assert_eq!(gone, id);
        assert_eq!(affected.len(), 3, "two members and one applicant");
        assert!(g.get(id).is_none());
        for u in [A, B, C] {
            assert_eq!(g.role_of(u), None);
        }
    }

    #[test]
    fn only_a_leader_disbands_or_kicks() {
        let (mut g, _) = with_group();
        g.invite(A, B).unwrap();
        g.respond_to_invite(B, true).unwrap();
        assert_eq!(g.disband(B), Err(GroupError::NotLeader));
        assert_eq!(g.kick(B, A), Err(GroupError::NotLeader));
        assert!(g.kick(A, B).is_ok());
    }

    #[test]
    fn a_leader_does_not_kick_themselves() {
        let (mut g, _) = with_group();
        assert_eq!(g.kick(A, A), Err(GroupError::Self_));
    }

    #[test]
    fn members_are_ordered_with_the_leader_first() {
        // Role 3 sorts first on screen (inferred), so the list is built that way
        // rather than left to a hash map's order.
        let (mut g, id) = with_group();
        for u in [B, C] {
            g.invite(A, u).unwrap();
            g.respond_to_invite(u, true).unwrap();
        }
        let members = g.members(id);
        assert_eq!(members[0], (A, GroupRole::Leader));
        assert_eq!(members.len(), 3);
    }

    #[test]
    fn search_matches_partially_and_exactly_and_is_case_insensitive() {
        let (mut g, _) = with_group();
        g.create(B, "Play Hard".into()).unwrap();
        assert_eq!(g.search("play", false).len(), 2);
        assert_eq!(g.search("PLAYMAKERS", true).len(), 1);
        assert!(
            g.search("", false).is_empty(),
            "an empty query matches nobody"
        );
    }

    #[test]
    fn disconnecting_drops_invitations_but_not_applications() {
        // An invitation is live interface on both screens. An application is
        // stored state the leader answers later.
        let (mut g, id) = with_group();
        g.apply(C, id).unwrap();
        g.invite(A, B).unwrap();

        let told = g.forget_requests(A);
        assert_eq!(told, vec![B]);
        assert_eq!(g.respond_to_invite(B, true), Err(GroupError::NoSuchRequest));
        assert_eq!(g.applicants(id), vec![C], "the application survives");
    }

    #[test]
    fn restoring_seeds_groups_and_roles_and_does_not_reuse_ids() {
        let mut g = Groups::new();
        let stored = Group::new(GroupId(42), "Stored".into(), A);
        g.restore([stored], [(A, GroupId(42), GroupRole::Leader)]);
        assert_eq!(g.role_of(A), Some((GroupId(42), GroupRole::Leader)));
        let fresh = g.create(B, "Fresh".into()).unwrap();
        assert!(
            fresh.get() > 42,
            "a new group cannot collide with a stored one"
        );
    }
}
