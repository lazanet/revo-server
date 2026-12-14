//! Groups named by their leader, and requests that wait for an answer.
//!
//! PES 2021 calls a group a clan. It names one by its owner's player id and
//! never by a group id, and it lists applications and invitations for the
//! other side to answer whenever they next look, including after
//! reconnecting. The group model is the one the other titles use
//! ([`crate::groups`]); what is here resolves a leader to a group, keeps
//! invitations that survive a disconnect, and answers the richer reads those
//! screens make. Every change is evented, so a projector can store it and a
//! restart can seed it back.

use super::{group_reject, name_scope_shared, World};
use crate::command::{
    Event, GroupRequestRef, GroupSelect, GroupView, Message, Operation, Outcome, Reject,
    RequestDirection,
};
use crate::groups::{GroupError, GroupRequestKind, GroupRole};
use crate::ids::{ConnId, GroupId, ProfileId, UserId};
use crate::model::{GroupRecord, GroupRequestRow};

impl World {
    /// The account behind a profile, connected or not.
    ///
    /// A clan screen names players who are offline as a matter of course -
    /// an applicant waiting on the leader, a friend being invited - so this
    /// falls back to the directory of every profile seen on this shard.
    pub(super) fn user_of_profile_anywhere(&self, profile: ProfileId) -> Option<UserId> {
        self.account_of_profile(profile).or_else(|| {
            self.directory
                .iter()
                .find(|(_, (p, _))| *p == profile)
                .map(|(u, _)| *u)
        })
    }

    /// The group a player leads, by the player's profile.
    pub(crate) fn group_led_by_profile(&self, leader: ProfileId) -> Option<GroupId> {
        self.user_of_profile_anywhere(leader)
            .and_then(|u| self.groups.led_by(u))
    }

    /// Every group a player of `title` (`Title::as_str`) could see, as a
    /// view describes it: for seeding a title's own picture of the groups at
    /// start-up, before any player has asked for one. A group whose leader's
    /// title is unknown is included, as the views include it.
    pub fn group_records_of_title(&self, title: &str) -> Vec<GroupRecord> {
        let mut ids: Vec<GroupId> = self.groups.all().map(|g| g.id).collect();
        ids.sort_unstable_by_key(|g| g.0);
        ids.into_iter()
            .filter(|g| !self.group_of_other_title(*g, title))
            .filter_map(|g| self.group_record(g))
            .collect()
    }

    fn group_record(&self, group: GroupId) -> Option<GroupRecord> {
        let g = self.groups.get(group)?.clone();
        let leader = self.group_member_row(g.leader, GroupRole::Leader);
        let members = self.member_rows(group);
        let online = self
            .groups
            .members(group)
            .into_iter()
            .filter(|(u, _)| !self.conns_for_account(*u).is_empty())
            .filter_map(|(u, _)| self.directory.get(&u).map(|(p, _)| *p))
            .collect();
        let mut stats = crate::records::PlayerStats::default();
        for m in &members {
            stats.add_member(&self.records.stats(m.profile));
        }
        Some(GroupRecord {
            group: g,
            leader,
            members,
            online,
            stats,
        })
    }

    fn request_row(
        &self,
        kind: GroupRequestKind,
        other: UserId,
        group: GroupId,
        at: i64,
    ) -> Option<GroupRequestRow> {
        let (profile, name) = self.directory.get(&other)?;
        Some(GroupRequestRow {
            kind,
            profile: *profile,
            name: name.clone(),
            group,
            group_name: self
                .groups
                .get(group)
                .map(|g| g.name.clone())
                .unwrap_or_default(),
            at,
        })
    }

    /// [`World::group_details_event`] with the name as well, for a change
    /// that can rename the group.
    pub(super) fn group_settings_event(&self, group: GroupId) -> Event {
        let mut event = self.group_details_event(group);
        if let Event::GroupDetailsChanged { name, .. } = &mut event {
            *name = self.groups.get(group).map(|g| g.name.clone());
        }
        event
    }

    /// Never refused. An unknown player, an unknown leader or a search that
    /// matches nothing is an empty answer, which is what a screen showing a
    /// list wants, and it keeps every reply routable by its view alone.
    pub(super) fn on_describe_groups(
        &mut self,
        conn: ConnId,
        select: GroupSelect,
        view: GroupView,
    ) -> Outcome {
        let me = self.account_of(conn);
        let mut offset = 0;
        let (ids, total): (Vec<GroupId>, usize) = match select {
            GroupSelect::LedBy(leaders) => {
                let ids: Vec<_> = leaders
                    .iter()
                    .filter_map(|p| self.group_led_by_profile(*p))
                    .collect();
                let n = ids.len();
                (ids, n)
            }
            GroupSelect::Ids(ids) => {
                let ids: Vec<_> = ids
                    .into_iter()
                    .filter(|g| self.groups.get(*g).is_some())
                    .collect();
                let n = ids.len();
                (ids, n)
            }
            GroupSelect::Own => {
                let ids: Vec<_> = me
                    .and_then(|u| self.groups.group_of(u))
                    .into_iter()
                    .collect();
                let n = ids.len();
                (ids, n)
            }
            GroupSelect::Search {
                name,
                recruiting_only,
                joined_only,
                offset: from,
                limit,
            } => {
                offset = from;
                let needle = name.to_uppercase();
                let mine = me.and_then(|u| self.groups.group_of(u));
                let mut found: Vec<_> = self
                    .groups
                    .all()
                    .filter(|g| needle.is_empty() || g.name.to_uppercase().contains(&needle))
                    .filter(|g| !recruiting_only || g.recruiting != 0)
                    .filter(|g| !joined_only || Some(g.id) == mine)
                    .map(|g| (g.name.clone(), g.id))
                    .collect();
                found.sort();
                let n = found.len();
                (
                    found
                        .into_iter()
                        .skip(from)
                        .take(limit)
                        .map(|(_, id)| id)
                        .collect(),
                    n,
                )
            }
        };
        let title = self
            .sessions
            .get(&conn)
            .map(|s| s.title.as_str().to_string());
        let before = ids.len();
        let ids: Vec<GroupId> = match &title {
            Some(t) => ids
                .into_iter()
                .filter(|g| !self.group_of_other_title(*g, t))
                .collect(),
            None => ids,
        };
        let total = total - (before - ids.len()).min(total);
        let groups = ids
            .into_iter()
            .filter_map(|g| self.group_record(g))
            .collect();
        Outcome::send(
            conn,
            Message::GroupRecords {
                view,
                groups,
                total,
                offset,
            },
        )
    }

    /// Never refused, for the same reason as [`Self::on_describe_groups`].
    /// Players are looked up among every profile seen on this shard, since a
    /// card is shown for players who need not be connected.
    pub(super) fn on_describe_group_of(
        &mut self,
        conn: ConnId,
        profiles: Vec<ProfileId>,
    ) -> Outcome {
        let mine = self.account_of(conn).and_then(|u| self.groups.group_of(u));
        let mut found = None;
        let mut groupless = None;
        for p in &profiles {
            match self
                .user_of_profile_anywhere(*p)
                .and_then(|u| self.groups.group_of(u))
            {
                Some(g) if Some(g) == mine => {}
                Some(g) => {
                    found = Some((*p, g));
                    break;
                }
                None => {
                    groupless.get_or_insert(*p);
                }
            }
        }
        let (profile, group) = match found {
            Some((p, g)) => (Some(p), self.group_record(g).map(Box::new)),
            None => (groupless, None),
        };
        let name = profile
            .and_then(|profile| self.directory.values().find(|(p, _)| *p == profile))
            .map(|(_, n)| n.clone())
            .unwrap_or_default();
        Outcome::send(
            conn,
            Message::GroupCard {
                profile,
                name,
                group,
            },
        )
    }

    /// Never refused, for the same reason as [`Self::on_describe_groups`].
    pub(super) fn on_list_group_requests(
        &mut self,
        conn: ConnId,
        direction: RequestDirection,
    ) -> Outcome {
        let mut rows = Vec::new();
        if let Some(me) = self.account_of(conn) {
            match direction {
                RequestDirection::Incoming => {
                    if let Some(group) = self.groups.led_by(me) {
                        for applicant in self.groups.applicants(group) {
                            let at = self
                                .groups
                                .application_of(applicant)
                                .map_or(0, |(_, at)| at);
                            rows.extend(self.request_row(
                                GroupRequestKind::Application,
                                applicant,
                                group,
                                at,
                            ));
                        }
                    }
                    let offers: Vec<_> = self
                        .groups
                        .offers_to(me)
                        .into_iter()
                        .map(|s| (s.group, s.at))
                        .collect();
                    for (group, at) in offers {
                        let Some(leader) = self.groups.get(group).map(|g| g.leader) else {
                            continue;
                        };
                        rows.extend(self.request_row(
                            GroupRequestKind::Invitation,
                            leader,
                            group,
                            at,
                        ));
                    }
                }
                RequestDirection::Outgoing => {
                    if let Some((group, at)) = self.groups.application_of(me) {
                        if let Some(leader) = self.groups.get(group).map(|g| g.leader) {
                            rows.extend(self.request_row(
                                GroupRequestKind::Application,
                                leader,
                                group,
                                at,
                            ));
                        }
                    }
                    if let Some((group, role)) = self.groups.role_of(me) {
                        if role.may_invite() {
                            let offers: Vec<_> = self
                                .groups
                                .offers_from(group)
                                .into_iter()
                                .map(|s| (s.to, s.at))
                                .collect();
                            for (to, at) in offers {
                                rows.extend(self.request_row(
                                    GroupRequestKind::Invitation,
                                    to,
                                    group,
                                    at,
                                ));
                            }
                        }
                    }
                }
            }
        }
        Outcome::send(
            conn,
            Message::GroupRequests {
                direction,
                requests: rows,
            },
        )
    }

    pub(super) fn on_apply_to_group_led_by(
        &mut self,
        conn: ConnId,
        leader: ProfileId,
        at: i64,
    ) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ApplyToGroup, Reject::NotAuthenticated);
        };
        let Some(group) = self.group_led_by_profile(leader) else {
            return Outcome::reject(conn, Operation::ApplyToGroup, Reject::NoSuchGroup);
        };
        match self.groups.apply_at(me, group, at) {
            Ok(()) => Outcome::send(conn, Message::GroupApplied).with_event(Event::GroupApplied {
                group,
                user: me,
                at,
            }),
            Err(e) => Outcome::reject(conn, Operation::ApplyToGroup, group_reject(e)),
        }
    }

    pub(super) fn on_offer_group_place(
        &mut self,
        conn: ConnId,
        profile: ProfileId,
        at: i64,
    ) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::OfferGroupPlace, Reject::NotAuthenticated);
        };
        let Some(target) = self.user_of_profile_anywhere(profile) else {
            return Outcome::reject(conn, Operation::OfferGroupPlace, Reject::PlayerNotHere);
        };
        match self.groups.offer_place(me, target, at) {
            Ok(group) => {
                Outcome::send(conn, Message::GroupPlaceOffered).with_event(Event::GroupInvited {
                    group,
                    by: me,
                    user: target,
                    at,
                })
            }
            Err(e) => Outcome::reject(conn, Operation::OfferGroupPlace, group_reject(e)),
        }
    }

    pub(super) fn on_withdraw_group_offer(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(
                conn,
                Operation::WithdrawGroupOffer,
                Reject::NotAuthenticated,
            );
        };
        let Some(target) = self.user_of_profile_anywhere(profile) else {
            return Outcome::reject(conn, Operation::WithdrawGroupOffer, Reject::NoSuchRequest);
        };
        match self.groups.withdraw_offer(me, target) {
            Ok(group) => Outcome::send(conn, Message::GroupOfferWithdrawn).with_event(
                Event::GroupInvitationClosed {
                    group,
                    user: target,
                },
            ),
            Err(e) => Outcome::reject(conn, Operation::WithdrawGroupOffer, group_reject(e)),
        }
    }

    pub(super) fn on_answer_group_offer(
        &mut self,
        conn: ConnId,
        leader: ProfileId,
        accept: bool,
    ) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::AnswerGroupOffer, Reject::NotAuthenticated);
        };
        let Some(group) = self.group_led_by_profile(leader) else {
            return Outcome::reject(conn, Operation::AnswerGroupOffer, Reject::NoSuchGroup);
        };
        match self.settle_offer(me, group, accept) {
            Ok(events) => {
                let outcome = Outcome::send(conn, Message::GroupOfferAnswered);
                self.with_group_events(outcome, events)
            }
            Err(e) => Outcome::reject(conn, Operation::AnswerGroupOffer, group_reject(e)),
        }
    }

    /// Answer each request in turn. Refused only when every one of them was,
    /// with the first one's reason: a batch that partly went through has
    /// changed things, and the entries that did not stay listed for the next
    /// look.
    pub(super) fn on_answer_group_requests(
        &mut self,
        conn: ConnId,
        requests: Vec<GroupRequestRef>,
        accept: bool,
    ) -> Outcome {
        let operation = if accept {
            Operation::AcceptGroupRequests
        } else {
            Operation::DeclineGroupRequests
        };
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, operation, Reject::NotAuthenticated);
        };
        let mut events = Vec::new();
        let mut first_error = None;
        let mut settled = 0usize;
        for request in &requests {
            let result = match request.kind {
                GroupRequestKind::Application => self
                    .account_for_group_profile(me, request.profile)
                    .or_else(|| self.user_of_profile_anywhere(request.profile))
                    .ok_or(GroupError::NoSuchRequest)
                    .and_then(|applicant| self.settle_application(me, applicant, accept)),
                GroupRequestKind::Invitation => self
                    .group_led_by_profile(request.profile)
                    .ok_or(GroupError::NoSuchGroup)
                    .and_then(|group| self.settle_offer(me, group, accept)),
            };
            match result {
                Ok(e) => {
                    settled += 1;
                    events.extend(e);
                }
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        if settled == 0 {
            if let Some(e) = first_error {
                return Outcome::reject(conn, operation, group_reject(e));
            }
        }
        let outcome = Outcome::send(conn, Message::GroupRequestsAnswered { accepted: accept });
        self.with_group_events(outcome, events)
    }

    /// Leave the group this player leads; its leader leaving ends it.
    pub(super) fn on_leave_group_led_by(&mut self, conn: ConnId, leader: ProfileId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::LeaveGroup, Reject::NotAuthenticated);
        };
        let Some(group) = self.group_led_by_profile(leader) else {
            return Outcome::reject(conn, Operation::LeaveGroup, Reject::NoSuchGroup);
        };
        if self.groups.group_of(me) != Some(group) {
            return Outcome::reject(conn, Operation::LeaveGroup, Reject::NotInGroup);
        }
        if self.groups.led_by(me) == Some(group) {
            self.on_disband_group(conn)
        } else {
            self.on_leave_group(conn)
        }
    }

    pub(super) fn on_set_group_settings(
        &mut self,
        conn: ConnId,
        name: Option<String>,
        recruiting: Option<u8>,
        comment: Option<String>,
    ) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::SetGroupSettings, Reject::NotAuthenticated);
        };
        let title = self.account_titles.get(&me).cloned();
        let titles = &self.account_titles;
        match self
            .groups
            .set_settings_in(me, name, recruiting, comment, |g| {
                name_scope_shared(titles.get(&g.leader), title.as_ref())
            }) {
            Ok(group) => Outcome::send(conn, Message::GroupSettingsChanged)
                .with_event(self.group_settings_event(group)),
            Err(e) => Outcome::reject(conn, Operation::SetGroupSettings, group_reject(e)),
        }
    }

    /// Create a group and set its description, both evented. Done as one
    /// command so a refused creation cannot change anything else: a separate
    /// comment update would land on whatever group the player already leads.
    pub(super) fn on_found_group(
        &mut self,
        conn: ConnId,
        name: String,
        comment: String,
    ) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::CreateGroup, Reject::NotAuthenticated);
        };
        let title = self.account_titles.get(&me).cloned();
        let titles = &self.account_titles;
        match self.groups.create_in(me, name.clone(), |g| {
            name_scope_shared(titles.get(&g.leader), title.as_ref())
        }) {
            Ok(group) => {
                let mut outcome = Outcome::send(conn, Message::GroupCreated { group }).with_event(
                    Event::GroupCreated {
                        group,
                        by: me,
                        name,
                    },
                );
                if !comment.is_empty()
                    && self
                        .groups
                        .set_settings(me, None, None, Some(comment))
                        .is_ok()
                {
                    outcome = outcome.with_event(self.group_details_event(group));
                }
                outcome
            }
            Err(e) => Outcome::reject(conn, Operation::CreateGroup, group_reject(e)),
        }
    }

    pub(super) fn on_join_group(&mut self, conn: ConnId, group: GroupId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::JoinGroup, Reject::NotAuthenticated);
        };
        match self.groups.join(me, group) {
            Ok(joined) => {
                let mut events: Vec<Event> = joined
                    .closed_invites
                    .into_iter()
                    .map(|g| Event::GroupInvitationClosed { group: g, user: me })
                    .collect();
                if let Some(applied) = joined.dropped_application {
                    events.push(Event::GroupApplicationClosed {
                        group: applied,
                        user: me,
                    });
                }
                events.push(Event::GroupJoined { group, user: me });
                let outcome = Outcome::send(conn, Message::GroupEntered { group });
                self.with_group_events(outcome, events)
            }
            Err(e) => Outcome::reject(conn, Operation::JoinGroup, group_reject(e)),
        }
    }

    /// A leader's answer to one applicant, and every event it causes.
    pub(super) fn settle_application(
        &mut self,
        leader: UserId,
        applicant: UserId,
        accept: bool,
    ) -> Result<Vec<Event>, GroupError> {
        let group = self.groups.decide_applicant(leader, applicant, accept)?;
        let mut events = vec![Event::GroupApplicationClosed {
            group,
            user: applicant,
        }];
        if accept {
            events.push(Event::GroupJoined {
                group,
                user: applicant,
            });
            for other in self.groups.close_offers_to(applicant) {
                events.push(Event::GroupInvitationClosed {
                    group: other,
                    user: applicant,
                });
            }
        }
        Ok(events)
    }

    /// A player's answer to one standing invitation, and every event it causes.
    fn settle_offer(
        &mut self,
        user: UserId,
        group: GroupId,
        accept: bool,
    ) -> Result<Vec<Event>, GroupError> {
        let joined = self.groups.answer_offer(user, group, accept)?;
        let mut events = vec![Event::GroupInvitationClosed { group, user }];
        if accept {
            for other in joined.closed_invites {
                events.push(Event::GroupInvitationClosed { group: other, user });
            }
            if let Some(applied) = joined.dropped_application {
                events.push(Event::GroupApplicationClosed {
                    group: applied,
                    user,
                });
            }
            events.push(Event::GroupJoined { group, user });
        }
        Ok(events)
    }

    /// Attach events, and push a fresh member list to every group someone
    /// joined, as every other membership change does.
    fn with_group_events(&self, outcome: Outcome, events: Vec<Event>) -> Outcome {
        let joined: Vec<GroupId> = events
            .iter()
            .filter_map(|e| match e {
                Event::GroupJoined { group, .. } => Some(*group),
                _ => None,
            })
            .collect();
        let mut outcome = events.into_iter().fold(outcome, Outcome::with_event);
        for group in joined {
            outcome = self.push_member_list(group, outcome);
        }
        outcome
    }
}
