//! Follows, match rejects, the public profile, player cards, mail, and the
//! friend list with its outstanding requests.
//!
//! A child of `world` so it reaches the World's own state; kept apart because
//! none of it touches rooms or lobbies.

use super::{SocialAuthority, World};
use crate::command::{Event, Message, Operation, Outcome, Reject};
use crate::ids::{ConnId, MailId, ProfileId, UserId};
use crate::model::{
    FollowEntry, InboxMessage, Mail, MailFolder, Name, PlayerCard, PublicProfile, RejectList,
    SocialEntry,
};
use crate::social::SocialError;

/// The longest subject and body of a mail from the server (chosen).
pub const ADMIN_MAIL_SUBJECT_LEN: usize = 64;
pub const ADMIN_MAIL_BODY_LEN: usize = 512;

impl World {
    /// Seed what each profile shows others, from stored state.
    pub fn restore_public_profiles(
        &mut self,
        profiles: impl IntoIterator<Item = (ProfileId, PublicProfile)>,
    ) {
        self.public_profiles.extend(profiles);
    }

    /// Seed short mail from stored state: each mail with whether its recipient
    /// and its sender still hold a copy. See [`crate::mail::Mailbox::restore`].
    pub fn restore_mail(&mut self, mails: impl IntoIterator<Item = (Mail, bool, bool)>) {
        self.mailbox.restore(mails);
    }

    /// What a profile shows others, if it ever set anything.
    pub fn public_profile(&self, profile: ProfileId) -> Option<&PublicProfile> {
        self.public_profiles.get(&profile)
    }

    /// A profile's account and name, from a connected session or, failing that,
    /// from the directory of profiles this shard has seen.
    ///
    /// Wider than `account_of_profile`, which sees connected players only:
    /// following, refusing and mailing all work on somebody who is not on.
    fn resolve_profile(&self, profile: ProfileId) -> Option<(UserId, Name)> {
        self.sessions
            .values()
            .flat_map(|s| s.profiles.iter())
            .find(|p| p.id == profile)
            .map(|p| (p.user, p.name.clone()))
            .or_else(|| {
                self.directory
                    .iter()
                    .find(|(_, (p, _))| *p == profile)
                    .map(|(u, (_, n))| (*u, n.clone()))
            })
    }

    /// The profile and name an account is listed under, if this shard knows it.
    fn listed(&self, user: UserId) -> Option<(ProfileId, Name)> {
        self.directory.get(&user).cloned()
    }

    fn entry_for(&self, user: UserId, blocked: bool) -> Option<SocialEntry> {
        let (profile, name) = self.listed(user)?;
        Some(SocialEntry {
            profile,
            name,
            blocked,
            online: !self.conns_for_account(user).is_empty(),
            location: self.friend_location(user),
        })
    }

    /// Sorted by name, then id, as every other list here is: the graph is
    /// hash-backed and would otherwise reorder on every request.
    fn sorted(mut entries: Vec<SocialEntry>) -> Vec<SocialEntry> {
        entries.sort_by(|a, b| {
            a.name
                .as_str()
                .cmp(b.name.as_str())
                .then(a.profile.cmp(&b.profile))
        });
        entries
    }

    fn mutable_social(&self, conn: ConnId, operation: Operation) -> Result<UserId, Outcome> {
        if self.social_authority == SocialAuthority::ReadOnly {
            return Err(Outcome::reject(conn, operation, Reject::ManagedExternally));
        }
        self.account_of(conn)
            .ok_or_else(|| Outcome::reject(conn, operation, Reject::NotAuthenticated))
    }

    /// Every named profile's account, or the refusal for the first one nobody
    /// here knows. All or nothing, so a batch is never half applied.
    fn resolve_all(
        &self,
        conn: ConnId,
        operation: Operation,
        me: UserId,
        profiles: &[ProfileId],
    ) -> Result<Vec<UserId>, Outcome> {
        let mut out = Vec::with_capacity(profiles.len());
        for profile in profiles {
            let Some((user, _)) = self.resolve_profile(*profile) else {
                return Err(Outcome::reject(conn, operation, Reject::PlayerNotHere));
            };
            if user == me {
                return Err(Outcome::reject(conn, operation, Reject::CannotTargetSelf));
            }
            if !out.contains(&user) {
                out.push(user);
            }
        }
        Ok(out)
    }

    // --- Friends with their requests ---

    pub(super) fn on_list_social(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ListSocial, Reject::NotAuthenticated);
        };
        let friends = self
            .friend_entries(me)
            .into_iter()
            .filter(|e| !e.blocked)
            .collect();
        let (mut sent, mut received) = (Vec::new(), Vec::new());
        for (from, to) in self.social.requests() {
            if from == me {
                sent.extend(self.entry_for(to, false));
            } else if to == me {
                received.extend(self.entry_for(from, false));
            }
        }
        Outcome::send(
            conn,
            Message::SocialOverview {
                friends,
                sent: Self::sorted(sent),
                received: Self::sorted(received),
            },
        )
    }

    // --- Follows ---

    pub(super) fn on_update_follows(
        &mut self,
        conn: ConnId,
        follow: Vec<ProfileId>,
        unfollow: Vec<ProfileId>,
    ) -> Outcome {
        let op = Operation::UpdateFollows;
        let me = match self.mutable_social(conn, op) {
            Ok(me) => me,
            Err(refusal) => return refusal,
        };
        let (follow, unfollow) = match (
            self.resolve_all(conn, op, me, &follow),
            self.resolve_all(conn, op, me, &unfollow),
        ) {
            (Ok(f), Ok(u)) => (f, u),
            (Err(refusal), _) | (_, Err(refusal)) => return refusal,
        };
        // Checked before anything changes, so a refusal leaves the list as it was.
        let leaving = unfollow
            .iter()
            .filter(|u| self.social.is_following(me, **u))
            .count();
        let arriving = follow
            .iter()
            .filter(|u| !self.social.is_following(me, **u) && !unfollow.contains(u))
            .count();
        if self.social.follow_count(me) - leaving + arriving > crate::social::MAX_FOLLOWS {
            return Outcome::reject(conn, op, Reject::FollowListFull);
        }
        let mut outcome = Outcome::send(conn, Message::FollowsUpdated);
        for target in unfollow {
            if self.social.unfollow(me, target) {
                outcome = outcome.with_event(Event::PlayerUnfollowed { by: me, target });
            }
        }
        for target in follow {
            match self.social.follow(me, target) {
                Ok(true) => outcome = outcome.with_event(Event::PlayerFollowed { by: me, target }),
                Ok(false) => {}
                // Ruled out above; kept exhaustive so a new error is not
                // swallowed as success.
                Err(e) => return Outcome::reject(conn, op, follow_reject(e)),
            }
        }
        outcome
    }

    pub(super) fn on_lock_follow(
        &mut self,
        conn: ConnId,
        profile: ProfileId,
        locked: bool,
    ) -> Outcome {
        let op = Operation::LockFollow;
        let me = match self.mutable_social(conn, op) {
            Ok(me) => me,
            Err(refusal) => return refusal,
        };
        let target = self
            .social
            .following(me)
            .map(|(u, _)| u)
            .find(|u| self.directory.get(u).is_some_and(|(p, _)| *p == profile))
            .or_else(|| self.resolve_profile(profile).map(|(u, _)| u));
        let Some(target) = target else {
            return Outcome::reject(conn, op, Reject::NotFollowing);
        };
        match self.social.lock_follow(me, target, locked) {
            Ok(true) => {
                Outcome::send(conn, Message::FollowLocked).with_event(Event::FollowLockChanged {
                    by: me,
                    target,
                    locked,
                })
            }
            Ok(false) => Outcome::send(conn, Message::FollowLocked),
            Err(e) => Outcome::reject(conn, op, follow_reject(e)),
        }
    }

    pub(super) fn on_list_follows(&mut self, conn: ConnId) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            return Outcome::reject(conn, Operation::ListFollows, Reject::NotAuthenticated);
        };
        let mut entries: Vec<FollowEntry> = self
            .social
            .following(me)
            .filter_map(|(user, locked)| {
                let (profile, name) = self.listed(user)?;
                Some(FollowEntry {
                    profile,
                    name,
                    locked,
                    online: !self.conns_for_account(user).is_empty(),
                })
            })
            .collect();
        entries.sort_by(|a, b| {
            a.name
                .as_str()
                .cmp(b.name.as_str())
                .then(a.profile.cmp(&b.profile))
        });
        Outcome::send(conn, Message::FollowList(entries))
    }

    // --- Match rejects ---

    fn reject_entries(&self, me: UserId, list: RejectList) -> Vec<SocialEntry> {
        Self::sorted(
            self.social
                .rejected_by(me, list)
                .filter_map(|u| self.entry_for(u, false))
                .collect(),
        )
    }

    pub(super) fn on_update_match_rejects(
        &mut self,
        conn: ConnId,
        list: RejectList,
        reject: Vec<ProfileId>,
        accept: Vec<ProfileId>,
    ) -> Outcome {
        let op = match list {
            RejectList::Match => Operation::UpdateMatchRejects,
            RejectList::Coop => Operation::UpdateCoopRejects,
        };
        let me = match self.mutable_social(conn, op) {
            Ok(me) => me,
            Err(refusal) => return refusal,
        };
        let (reject, accept) = match (
            self.resolve_all(conn, op, me, &reject),
            self.resolve_all(conn, op, me, &accept),
        ) {
            (Ok(r), Ok(a)) => (r, a),
            (Err(refusal), _) | (_, Err(refusal)) => return refusal,
        };
        let held = self.social.rejected_by(me, list).count();
        let leaving = accept
            .iter()
            .filter(|u| self.social.has_rejected(me, **u, list))
            .count();
        let arriving = reject
            .iter()
            .filter(|u| !self.social.has_rejected(me, **u, list) && !accept.contains(u))
            .count();
        if held - leaving + arriving > crate::social::MAX_MATCH_REJECTS {
            return Outcome::reject(conn, op, Reject::RejectListFull);
        }
        let mut events = Vec::new();
        for target in accept {
            if self.social.unreject(me, target, list) {
                events.push(Event::MatchRejectRemoved {
                    by: me,
                    target,
                    list,
                });
            }
        }
        for target in reject {
            match self.social.reject(me, target, list) {
                Ok(true) => events.push(Event::MatchRejectAdded {
                    by: me,
                    target,
                    list,
                }),
                Ok(false) => {}
                Err(SocialError::OwnListFull) => {
                    return Outcome::reject(conn, op, Reject::RejectListFull)
                }
                Err(e) => return Outcome::reject(conn, op, follow_reject(e)),
            }
        }
        let entries = self.reject_entries(me, list);
        let mut outcome = Outcome::send(conn, Message::MatchRejectsUpdated { list, entries });
        outcome.events = events;
        outcome
    }

    pub(super) fn on_list_match_rejects(&mut self, conn: ConnId, list: RejectList) -> Outcome {
        let Some(me) = self.account_of(conn) else {
            let op = match list {
                RejectList::Match => Operation::ListMatchRejects,
                RejectList::Coop => Operation::ListCoopRejects,
            };
            return Outcome::reject(conn, op, Reject::NotAuthenticated);
        };
        Outcome::send(
            conn,
            Message::MatchRejectList {
                list,
                entries: self.reject_entries(me, list),
            },
        )
    }

    // --- The public profile and the player card ---

    pub(super) fn on_set_public_profile(&mut self, conn: ConnId, public: PublicProfile) -> Outcome {
        let Some(profile) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, Operation::SetPublicProfile, Reject::NoProfileSelected);
        };
        let event = Event::PublicProfileChanged {
            profile,
            favourite_team: public.favourite_team.clone(),
            favourite_player: public.favourite_player.clone(),
            intro: public.intro.clone(),
        };
        self.public_profiles.insert(profile, public);
        Outcome::send(conn, Message::PublicProfileSet).with_event(event)
    }

    /// `ProfileId(0)` is the requester's own active profile, the way
    /// `GetProfileDetail` reads it.
    pub(super) fn on_get_player_card(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        match self.player_card(conn, profile, Operation::GetPlayerCard) {
            Ok(card) => Outcome::send(conn, Message::PlayerCard(Box::new(card))),
            Err(refused) => refused,
        }
    }

    /// The same card for the co-op profile screen. Its co-op numbers are in
    /// the card's statistics (`crate::records`, "Co-op matches").
    pub(super) fn on_get_coop_profile(&mut self, conn: ConnId, profile: ProfileId) -> Outcome {
        match self.player_card(conn, profile, Operation::GetCoopProfile) {
            Ok(card) => Outcome::send(conn, Message::CoopProfile(Box::new(card))),
            Err(refused) => refused,
        }
    }

    fn player_card(
        &mut self,
        conn: ConnId,
        profile: ProfileId,
        op: Operation,
    ) -> Result<PlayerCard, Outcome> {
        let Some(me) = self.account_of(conn) else {
            return Err(Outcome::reject(conn, op, Reject::NotAuthenticated));
        };
        let profile = if profile == ProfileId(0) {
            match self.profile_of(conn) {
                Some(p) => p.id,
                None => return Err(Outcome::reject(conn, op, Reject::NoProfileSelected)),
            }
        } else {
            profile
        };
        let Some((user, name)) = self.resolve_profile(profile) else {
            return Err(Outcome::reject(conn, op, Reject::PlayerNotHere));
        };
        let card = PlayerCard {
            profile,
            name,
            public: self
                .public_profiles
                .get(&profile)
                .cloned()
                .unwrap_or_default(),
            following: self.social.is_following(me, user),
            followers: self.social.follower_count(user) as u32,
            online: !self.conns_for_account(user).is_empty(),
            stats: self.records.stats(profile),
        };
        Ok(card)
    }

    // --- Mail ---

    /// The connections playing as `profile` right now.
    fn conns_playing(&self, profile: ProfileId) -> Vec<ConnId> {
        let mut conns: Vec<ConnId> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.active == Some(profile))
            .map(|(c, _)| *c)
            .collect();
        conns.sort();
        conns
    }

    pub(super) fn inbox_messages(&self, conn: ConnId) -> Vec<InboxMessage> {
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return Vec::new();
        };
        self.mailbox
            .list(MailFolder::Inbox, me)
            .into_iter()
            .map(|m| InboxMessage {
                from: m.from,
                from_name: m.from_name,
                subject: m.subject,
                body: m.body,
                sent_at: m.sent_at,
                read: false,
            })
            .collect()
    }

    pub(super) fn on_send_mail(
        &mut self,
        conn: ConnId,
        to: ProfileId,
        subject: String,
        body: String,
        sent_at: u64,
    ) -> Outcome {
        let op = Operation::SendMail;
        let Some((from, from_name)) = self.profile_of(conn).map(|p| (p.id, p.name.clone())) else {
            return Outcome::reject(conn, op, Reject::NoProfileSelected);
        };
        let Some((_, to_name)) = self.resolve_profile(to) else {
            return Outcome::reject(conn, op, Reject::PlayerNotHere);
        };
        if to == from {
            return Outcome::reject(conn, op, Reject::CannotTargetSelf);
        }
        if self.mailbox.inbox_len(to) >= crate::mail::MAX_INBOX {
            return Outcome::reject(conn, op, Reject::MailboxFull);
        }
        let mut mail = Mail {
            id: MailId(0),
            from,
            from_name,
            to,
            to_name,
            subject,
            body,
            sent_at,
            read: false,
        };
        // Room for the sender's copy first, so the folder never holds more
        // than its limit and storage is told of every copy dropped.
        let mut dropped = Vec::new();
        while self.mailbox.sent_len(from) >= crate::mail::MAX_SENT {
            let Some(oldest) = self.mailbox.oldest(MailFolder::Sent, from) else {
                break;
            };
            self.mailbox.delete(MailFolder::Sent, from, oldest);
            dropped.push(Event::MailDeleted {
                mail: oldest,
                folder: MailFolder::Sent,
            });
        }
        mail.id = self.mailbox.store(mail.clone());
        let event = Event::MailSent {
            mail: mail.id,
            from,
            to,
            subject: mail.subject.clone(),
            body: mail.body.clone(),
            sent_at,
        };
        let mut outcome = Outcome::send(conn, Message::MailSent { mail: mail.id });
        outcome.events.extend(dropped);
        outcome = outcome.with_event(event);
        // Delivered now to whoever is playing as the recipient, and otherwise
        // kept for the next time they list their inbox.
        let recipients = self.conns_playing(to);
        outcome = outcome.with_broadcast(recipients, Message::MailReceived(Box::new(mail)));
        outcome
    }

    /// Mail from the server itself to the profile of this name (case
    /// ignored), with no sender: subject cut at 64 bytes, body at 512
    /// (chosen). A name nobody plays under sends nothing.
    pub(super) fn on_admin_send_mail(
        &mut self,
        to: &str,
        subject: String,
        body: String,
        sent_at: u64,
    ) -> Outcome {
        let key = super::name_key(to);
        let found = self
            .sessions
            .values()
            .flat_map(|s| s.profiles.iter())
            .chain(self.account_profiles.values().flatten())
            .find(|p| super::name_key(p.name.as_str()) == key)
            .map(|p| (p.id, p.name.clone()))
            .or_else(|| {
                self.directory
                    .values()
                    .find(|(_, n)| super::name_key(n.as_str()) == key)
                    .map(|(p, n)| (*p, n.clone()))
            });
        let Some((to, to_name)) = found else {
            return Outcome::default();
        };
        if self.mailbox.inbox_len(to) >= crate::mail::MAX_INBOX {
            return Outcome::default();
        }
        let mut mail = Mail {
            id: MailId(0),
            from: ProfileId(0),
            from_name: Name::new(""),
            to,
            to_name,
            subject: super::capped(subject, ADMIN_MAIL_SUBJECT_LEN),
            body: super::capped(body, ADMIN_MAIL_BODY_LEN),
            sent_at,
            read: false,
        };
        mail.id = self.mailbox.store(mail.clone());
        let event = Event::MailSent {
            mail: mail.id,
            from: mail.from,
            to,
            subject: mail.subject.clone(),
            body: mail.body.clone(),
            sent_at,
        };
        let recipients = self.conns_playing(to);
        Outcome::default()
            .with_event(event)
            .with_broadcast(recipients, Message::MailReceived(Box::new(mail)))
    }

    pub(super) fn on_list_mail(&mut self, conn: ConnId, folder: MailFolder) -> Outcome {
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            let op = match folder {
                MailFolder::Inbox => Operation::ListMail,
                MailFolder::Sent => Operation::ListSentMail,
            };
            return Outcome::reject(conn, op, Reject::NoProfileSelected);
        };
        Outcome::send(
            conn,
            Message::MailList {
                folder,
                mails: self.mailbox.list(folder, me),
            },
        )
    }

    pub(super) fn on_read_mail(
        &mut self,
        conn: ConnId,
        folder: MailFolder,
        mail: MailId,
    ) -> Outcome {
        let op = match folder {
            MailFolder::Inbox => Operation::ReadMail,
            MailFolder::Sent => Operation::ReadSentMail,
        };
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, op, Reject::NoProfileSelected);
        };
        // Reading a received mail marks it read; the sender's copy is the
        // same mail, so a sent folder shows the same state.
        let newly_read = match folder {
            MailFolder::Inbox => self.mailbox.mark_read(me, mail) == Some(true),
            MailFolder::Sent => false,
        };
        match self.mailbox.get(folder, me, mail) {
            Some(m) => {
                let outcome = Outcome::send(
                    conn,
                    Message::MailDetail {
                        folder,
                        mail: Box::new(m.clone()),
                    },
                );
                if newly_read {
                    outcome.with_event(Event::MailRead { mail })
                } else {
                    outcome
                }
            }
            None => Outcome::reject(conn, op, Reject::NoSuchMail),
        }
    }

    pub(super) fn on_delete_mail(
        &mut self,
        conn: ConnId,
        folder: MailFolder,
        mail: MailId,
    ) -> Outcome {
        let op = match folder {
            MailFolder::Inbox => Operation::DeleteMail,
            MailFolder::Sent => Operation::DeleteSentMail,
        };
        let Some(me) = self.profile_of(conn).map(|p| p.id) else {
            return Outcome::reject(conn, op, Reject::NoProfileSelected);
        };
        if !self.mailbox.delete(folder, me, mail) {
            return Outcome::reject(conn, op, Reject::NoSuchMail);
        }
        Outcome::send(conn, Message::MailDeleted { folder })
            .with_event(Event::MailDeleted { mail, folder })
    }
}

fn follow_reject(e: SocialError) -> Reject {
    match e {
        SocialError::OwnListFull | SocialError::TheirListFull => Reject::FollowListFull,
        SocialError::Self_ => Reject::CannotTargetSelf,
        SocialError::NotFollowing => Reject::NotFollowing,
        other => super::social_reject(other),
    }
}
