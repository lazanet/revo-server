//! Group management from the web panel.
//!
//! A PES 6 client offers a group only joining and leaving (observed on every
//! screen), so handover, kick, disband and answering applicants have no
//! in-game entry point. The panel acts through the same [`crate::groups`]
//! operations the packets use, and tells online members with the same
//! messages and events, so the in-game view and the stored state follow a
//! panel action exactly as they follow a client's.

use super::*;

/// What the panel asks of one group. `by` on the command is the acting
/// account; `None` is an operator, who is not bound by the leader rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelGroupAction {
    /// Apply to join the group. The actor is the applicant.
    Apply,
    /// Withdraw the actor's own application.
    CancelApplication,
    /// Leave the group the actor is in.
    Leave,
    /// Leader: make a member the leader. Direct, with no offer to accept,
    /// because the offer's only answer screen is not in the client (chosen).
    Handover { target: UserId },
    /// Leader or operator: remove a member.
    Kick { target: UserId },
    /// Leader or operator: close the group.
    Disband,
    /// Leader: answer an applicant.
    Decide { applicant: UserId, accept: bool },
    /// Operator: set the group's name.
    Rename { name: String },
}

/// One account in a group, as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupBoardMember {
    pub user: UserId,
    pub profile: Option<ProfileId>,
    pub name: String,
    pub role: GroupRole,
    pub online: bool,
}

/// One group as the panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupBoardRow {
    /// `Title::as_str` of the leader's title; empty when not known.
    pub title: String,
    pub id: GroupId,
    pub name: String,
    pub leader: UserId,
    pub comment: String,
    pub members: Vec<GroupBoardMember>,
    pub applicants: Vec<GroupBoardMember>,
}

/// Every group, and the title each known account plays, for the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupBoard {
    pub groups: Vec<GroupBoardRow>,
    pub titles: HashMap<UserId, String>,
}

impl World {
    pub fn group_board(&self) -> GroupBoard {
        let member = |user: UserId, role: GroupRole| {
            let (profile, name) = match self.directory.get(&user) {
                Some((p, n)) => (Some(*p), n.as_str().to_string()),
                None => (None, format!("Account {}", user.get())),
            };
            GroupBoardMember {
                user,
                profile,
                name,
                role,
                online: !self.conns_for_account(user).is_empty(),
            }
        };
        let groups = self
            .groups
            .all()
            .map(|g| GroupBoardRow {
                title: self
                    .account_titles
                    .get(&g.leader)
                    .cloned()
                    .unwrap_or_default(),
                id: g.id,
                name: g.name.clone(),
                leader: g.leader,
                comment: g.comment.clone(),
                members: self
                    .groups
                    .members(g.id)
                    .into_iter()
                    .map(|(u, r)| member(u, r))
                    .collect(),
                applicants: self
                    .groups
                    .applicants(g.id)
                    .into_iter()
                    .map(|u| member(u, GroupRole::Applicant))
                    .collect(),
            })
            .collect();
        GroupBoard {
            groups,
            titles: self.account_titles.clone(),
        }
    }

    /// Tell everyone who was in a group that it is gone.
    fn empty_lists_for(&self, users: Vec<UserId>, mut outcome: Outcome) -> Outcome {
        for user in users {
            for c in self.conns_for_account(user) {
                outcome = outcome.with_send(c, Message::GroupMemberList(Vec::new()));
            }
        }
        outcome
    }

    /// A panel action. A refusal is a no-op: the panel checks first and
    /// answers its own page, and the World's rules are the final word.
    pub(super) fn on_panel_group(
        &mut self,
        by: Option<UserId>,
        group: GroupId,
        action: PanelGroupAction,
    ) -> Outcome {
        let none = Outcome::default();
        // The leader the group's rules act as: the operator acts as the
        // group's leader for kick and disband.
        let leader = self.groups.get(group).map(|g| g.leader);
        let acting = by.or(leader);
        // A player's leader powers are over their own group only.
        let own = by.is_none_or(|u| self.groups.group_of(u) == Some(group));
        if !own
            && !matches!(
                action,
                PanelGroupAction::Apply | PanelGroupAction::CancelApplication
            )
        {
            return none;
        }
        match action {
            PanelGroupAction::Apply => {
                let Some(me) = by else { return none };
                if self
                    .account_titles
                    .get(&me)
                    .is_some_and(|t| self.group_of_other_title(group, t))
                {
                    return none;
                }
                match self.groups.apply(me, group) {
                    Ok(()) => none.with_event(Event::GroupApplied {
                        group,
                        user: me,
                        at: 0,
                    }),
                    Err(_) => none,
                }
            }
            PanelGroupAction::CancelApplication => {
                let Some(me) = by else { return none };
                match self.groups.cancel_application(me) {
                    Ok(group) => none.with_event(Event::GroupApplicationClosed { group, user: me }),
                    Err(_) => none,
                }
            }
            PanelGroupAction::Leave => {
                let Some(me) = by else { return none };
                match self.groups.leave(me) {
                    Ok(group) => {
                        let mut outcome = none.with_event(Event::GroupLeft { group, user: me });
                        if self.groups.get(group).is_none() {
                            outcome = outcome.with_event(Event::GroupDisbanded { group, by: me });
                        }
                        let outcome = self.push_member_list(group, outcome);
                        self.empty_lists_for(vec![me], outcome)
                    }
                    Err(_) => none,
                }
            }
            PanelGroupAction::Handover { target } => {
                let Some(me) = by else { return none };
                if self.groups.offer_leadership(me, target).is_err() {
                    return none;
                }
                match self.groups.respond_to_leadership(target, true) {
                    Ok((group, from)) => {
                        let outcome = none
                            .with_event(Event::GroupRoleChanged {
                                group,
                                user: target,
                                role: GroupRole::Leader.code(),
                            })
                            .with_event(Event::GroupRoleChanged {
                                group,
                                user: from,
                                role: GroupRole::Recruiter.code(),
                            });
                        self.push_member_list(group, outcome)
                    }
                    Err(_) => none,
                }
            }
            PanelGroupAction::Kick { target } => {
                let Some(acting) = acting else { return none };
                match self.groups.kick(acting, target) {
                    Ok(group) => {
                        let outcome = none.with_event(Event::GroupKicked {
                            group,
                            user: target,
                            by: acting,
                        });
                        let outcome = self.push_member_list(group, outcome);
                        self.empty_lists_for(vec![target], outcome)
                    }
                    Err(_) => none,
                }
            }
            PanelGroupAction::Disband => {
                let Some(acting) = acting else { return none };
                match self.groups.disband(acting) {
                    Ok((group, affected)) => {
                        let outcome = none.with_event(Event::GroupDisbanded { group, by: acting });
                        self.empty_lists_for(affected, outcome)
                    }
                    Err(_) => none,
                }
            }
            PanelGroupAction::Decide { applicant, accept } => {
                let Some(acting) = acting else { return none };
                match self.settle_application(acting, applicant, accept) {
                    Ok(events) => {
                        let joined = events.iter().find_map(|e| match e {
                            Event::GroupJoined { group, .. } => Some(*group),
                            _ => None,
                        });
                        let mut outcome = events.into_iter().fold(none, Outcome::with_event);
                        if let Some(group) = joined {
                            outcome = self.push_member_list(group, outcome);
                        }
                        outcome
                    }
                    Err(_) => none,
                }
            }
            PanelGroupAction::Rename { name } => {
                // Acts as the group's leader, the one who may rename it.
                let Some(leader) = leader else { return none };
                let title = self.account_titles.get(&leader).cloned();
                let titles = &self.account_titles;
                match self
                    .groups
                    .set_settings_in(leader, Some(name), None, None, |g| {
                        name_scope_shared(titles.get(&g.leader), title.as_ref())
                    }) {
                    Ok(group) => none.with_event(self.group_settings_event(group)),
                    Err(_) => none,
                }
            }
        }
    }
}
