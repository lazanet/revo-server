//! Short mail between players.
//!
//! One store for every mail, each with a copy per end: the recipient's inbox
//! and the sender's sent folder. PES 2013 lists and deletes the two separately
//! (`CMD_GET_SHORTMAILLIST` and `CMD_DEL_SHORTMAIL` for what arrived,
//! `CMD_GET_SENDSHORTMAILLIST` and `CMD_DEL_SENDSHORTMAIL` for what went out), so
//! deleting one copy leaves the other, and a mail is dropped once neither end
//! holds it.

use crate::ids::{MailId, ProfileId};
use crate::model::{Mail, MailFolder};

/// Mails one inbox may hold.
///
/// **Chosen.** Nothing read from any client names a limit; a bound is kept so
/// one player cannot grow another's inbox without end.
pub const MAX_INBOX: usize = 100;

/// Mails one sent folder keeps. **Chosen**, like [`MAX_INBOX`]; a sender whose
/// folder is full loses its oldest copy rather than being refused, because
/// the recipient's copy is the one that matters and sending is the action the
/// player asked for.
pub const MAX_SENT: usize = 100;

#[derive(Debug, Clone)]
struct Stored {
    mail: Mail,
    in_inbox: bool,
    in_sent: bool,
}

#[derive(Debug, Default)]
pub struct Mailbox {
    mails: Vec<Stored>,
    next_id: i32,
}

impl Mailbox {
    pub fn new() -> Self {
        Self {
            mails: Vec::new(),
            next_id: 1,
        }
    }

    /// Seed from stored state: each mail with whether its recipient and its
    /// sender still hold a copy.
    pub fn restore(&mut self, mails: impl IntoIterator<Item = (Mail, bool, bool)>) {
        for (mail, in_inbox, in_sent) in mails {
            self.next_id = self.next_id.max(mail.id.get().saturating_add(1));
            if in_inbox || in_sent {
                self.mails.push(Stored {
                    mail,
                    in_inbox,
                    in_sent,
                });
            }
        }
        self.mails.sort_by_key(|s| s.mail.id);
    }

    pub fn inbox_len(&self, profile: ProfileId) -> usize {
        self.mails
            .iter()
            .filter(|s| s.in_inbox && s.mail.to == profile)
            .count()
    }

    pub fn sent_len(&self, profile: ProfileId) -> usize {
        self.mails
            .iter()
            .filter(|s| s.in_sent && s.mail.from == profile)
            .count()
    }

    /// The oldest mail `profile` holds in `folder`, by id, which is the order
    /// mails were stored in.
    pub fn oldest(&self, folder: MailFolder, profile: ProfileId) -> Option<MailId> {
        self.mails
            .iter()
            .filter(|s| Self::holds(s, folder, profile))
            .map(|s| s.mail.id)
            .min()
    }

    /// Store a new mail and hand back its id. The id in `mail` is replaced.
    pub fn store(&mut self, mut mail: Mail) -> MailId {
        let id = MailId(self.next_id.max(1));
        self.next_id = id.get().saturating_add(1);
        mail.id = id;
        self.mails.push(Stored {
            mail,
            in_inbox: true,
            in_sent: true,
        });
        id
    }

    fn holds(stored: &Stored, folder: MailFolder, profile: ProfileId) -> bool {
        match folder {
            MailFolder::Inbox => stored.in_inbox && stored.mail.to == profile,
            MailFolder::Sent => stored.in_sent && stored.mail.from == profile,
        }
    }

    /// One folder, newest first.
    pub fn list(&self, folder: MailFolder, profile: ProfileId) -> Vec<Mail> {
        let mut out: Vec<Mail> = self
            .mails
            .iter()
            .filter(|s| Self::holds(s, folder, profile))
            .map(|s| s.mail.clone())
            .collect();
        out.sort_by(|a, b| b.sent_at.cmp(&a.sent_at).then(b.id.cmp(&a.id)));
        out
    }

    pub fn get(&self, folder: MailFolder, profile: ProfileId, id: MailId) -> Option<&Mail> {
        self.mails
            .iter()
            .find(|s| s.mail.id == id && Self::holds(s, folder, profile))
            .map(|s| &s.mail)
    }

    /// Mark the recipient's copy read. `Some(true)` when that changed it,
    /// `Some(false)` when it was read already, `None` when `profile` holds no
    /// such mail in its inbox.
    pub fn mark_read(&mut self, profile: ProfileId, id: MailId) -> Option<bool> {
        let stored = self
            .mails
            .iter_mut()
            .find(|s| s.mail.id == id && Self::holds(s, MailFolder::Inbox, profile))?;
        let changed = !stored.mail.read;
        stored.mail.read = true;
        Some(changed)
    }

    /// Remove one end's copy. `false` when that end holds no such mail.
    pub fn delete(&mut self, folder: MailFolder, profile: ProfileId, id: MailId) -> bool {
        let Some(at) = self
            .mails
            .iter()
            .position(|s| s.mail.id == id && Self::holds(s, folder, profile))
        else {
            return false;
        };
        let stored = &mut self.mails[at];
        match folder {
            MailFolder::Inbox => stored.in_inbox = false,
            MailFolder::Sent => stored.in_sent = false,
        }
        if !stored.in_inbox && !stored.in_sent {
            self.mails.remove(at);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Name;

    fn mail(from: i32, to: i32, at: u64) -> Mail {
        Mail {
            id: MailId(0),
            from: ProfileId(from),
            from_name: Name::new("from"),
            to: ProfileId(to),
            to_name: Name::new("to"),
            subject: "s".into(),
            body: "b".into(),
            sent_at: at,
            read: false,
        }
    }

    #[test]
    fn each_end_sees_its_own_folder() {
        let mut m = Mailbox::new();
        let id = m.store(mail(1, 2, 10));
        assert_eq!(m.list(MailFolder::Inbox, ProfileId(2))[0].id, id);
        assert_eq!(m.list(MailFolder::Sent, ProfileId(1))[0].id, id);
        assert!(m.list(MailFolder::Inbox, ProfileId(1)).is_empty());
        assert!(
            m.get(MailFolder::Inbox, ProfileId(1), id).is_none(),
            "the sender cannot read it as received"
        );
    }

    #[test]
    fn deleting_one_copy_leaves_the_other() {
        let mut m = Mailbox::new();
        let id = m.store(mail(1, 2, 10));
        assert!(m.delete(MailFolder::Inbox, ProfileId(2), id));
        assert!(m.list(MailFolder::Inbox, ProfileId(2)).is_empty());
        assert_eq!(m.list(MailFolder::Sent, ProfileId(1)).len(), 1);
        assert!(
            !m.delete(MailFolder::Inbox, ProfileId(2), id),
            "already gone"
        );
        assert!(m.delete(MailFolder::Sent, ProfileId(1), id));
        assert_eq!(m.mails.len(), 0, "dropped once neither end holds it");
    }

    #[test]
    fn newest_first_and_ids_continue_after_a_restore() {
        let mut m = Mailbox::new();
        let mut old = mail(1, 2, 5);
        old.id = MailId(7);
        m.restore([(old, true, false)]);
        let id = m.store(mail(3, 2, 9));
        assert_eq!(id, MailId(8));
        let inbox = m.list(MailFolder::Inbox, ProfileId(2));
        assert_eq!(
            inbox.iter().map(|x| x.id).collect::<Vec<_>>(),
            vec![MailId(8), MailId(7)]
        );
        assert!(
            m.list(MailFolder::Sent, ProfileId(1)).is_empty(),
            "restored as deleted by its sender"
        );
    }
}
