//! PES 2013's friend list with its requests, its match-reject list and its
//! short mail, routed to the World by [`crate::bridge`].
//!
//! # The friend list
//!
//! **Read from the client.** `CMD_GET_FRIENDLIST`'s reply is parsed by
//! `FUN_00597430` and `FUN_0054b000` (a dump of the running client): a
//! `friend_num` count, then per entry `flist[i].name` (text), `flist[i].pid`
//! (an unsigned number) and `flist[i].state`, which is looked up in the
//! client's enum table 0x20. That table, read out of the runtime dump
//! (pointers at `0x16908f8`, counts at `0x1501a58`), holds exactly `Friend`,
//! `SentReq` and `RecievedReq`, the last misspelled in the client itself. An
//! entry whose state is not one of the three is skipped, so a request travels
//! in the friend list with its direction as its state.
//!
//! `CMD_WATCH_FRIENDLIST` and `CMD_WATCH_FRIENDREQ` are watches the client
//! registers and never sends. Its handler (`FUN_005c5780`, with the check in
//! `FUN_005c54b0`) reads only `result` from a push: `NOERR` makes it send
//! `CMD_GET_FRIENDLIST` again, `ERR_CLIENT_CANTCONNECT` is ignored, and any
//! other error is fatal to the screen. So a change is announced by a bare
//! `NOERR` push, and the list itself comes back on the request that follows.
//! (That the check it makes first means "the reply carries an error" is
//! INFERRED from its other caller; the evidence is
//! `friendlist.c`.)
//!
//! # The match-reject list
//!
//! OBSERVED in `docs/pes2013-live-commands.md`: `CMD_SET_MATCHREJECTPID` sends
//! `pid` and `is_reject="YES"|"NO"` and reads `result`;
//! `CMD_GET_MATCHREJECTLIST` reads `reject_list_num` and
//! `reject_list=[{pid, pname}]`. The World's quick match honours it.
//!
//! `CMD_SET_PLAYERPROFILE` is not here: the menu answers it and keeps the
//! record, see `crate::player_profile`.
//!
//! # Short mail
//!
//! The PC client sends one mail command, `CMD_GET_SENDSHORTMAILLIST`, whose
//! reply is OBSERVED (`0x63a240`): `smail_num` and
//! `smlist=[{smail_id, to_pid, to_name, date, mes_subject}]`. The others -
//! sending, the inbox, reading one, deleting either copy, `CMD_WATCH_SHORTMAIL` -
//! are named only in its command tables and nothing builds them, so their
//! fields cannot be read from this client. They are answered from the World on
//! INFERRED names: the inbox mirrors the sent list with `from_` for `to_`
//! (`from_pid` and `from_name` are both in the client's image), and
//! a request names its mail by `smail_id` and its recipient by `to_pid`, both
//! spellings the client does use, with `mes_subject` and `mes_body` (the latter
//! is what `CMD_SEND_FRIENDREQ` sends its note in).

use pes_proto::KvMessage;
use pes_world::command::{FriendFailure, Message, Operation, Reject};
use pes_world::ids::wire_pid;
use pes_world::ids::MailId;
use pes_world::model::{Mail, MailFolder, RejectList, SocialEntry};
use pes_world::{Command, ConnId};

use crate::bridge::{named, pid};
use crate::envelope::{self, ResultCode};

/// The three states the client's enum table 0x20 holds, in its own spelling.
pub const FRIEND: &str = "Friend";
pub const SENT_REQUEST: &str = "SentReq";
pub const RECEIVED_REQUEST: &str = "RecievedReq";

/// Commands this module turns into World commands, for PES 2013 only.
const ROUTED: &[&str] = &[
    "CMD_SET_MATCHREJECTPID",
    "CMD_GET_MATCHREJECTLIST",
    "CMD_SEND_SHORTMAIL",
    "CMD_GET_SHORTMAILLIST",
    "CMD_GET_SENDSHORTMAILLIST",
    "CMD_GET_SHORTMAIL",
    "CMD_GET_SENDSHORTMAIL",
    "CMD_DEL_SHORTMAIL",
    "CMD_DEL_SENDSHORTMAIL",
];

pub fn routes(command: &str) -> bool {
    ROUTED.contains(&command)
}

/// The mail a request names. Zero, which no mail has, when it names none, so
/// the World's refusal answers it.
fn mail_id(request: &KvMessage) -> MailId {
    let id = request
        .num("smail_id")
        .or_else(|| request.text("smail_id").and_then(|t| t.trim().parse().ok()))
        .unwrap_or(0);
    MailId(id as i32)
}

/// Seconds since the Unix epoch, for a mail's `date`. Stamped here because the
/// World keeps no clock.
fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn command_for(conn: ConnId, request: &KvMessage) -> Option<Command> {
    let text = |k: &str| request.text(k).unwrap_or("").to_string();
    Some(match request.command()? {
        "CMD_SET_MATCHREJECTPID" => {
            let target: Vec<_> = pid(request).into_iter().collect();
            if request.text("is_reject") == Some("NO") {
                Command::UpdateMatchRejects {
                    conn,
                    list: RejectList::Match,
                    reject: vec![],
                    accept: target,
                }
            } else {
                Command::UpdateMatchRejects {
                    conn,
                    list: RejectList::Match,
                    reject: target,
                    accept: vec![],
                }
            }
        }
        "CMD_GET_MATCHREJECTLIST" => Command::ListMatchRejects {
            conn,
            list: RejectList::Match,
        },
        // A recipient nobody names is profile zero, which the World refuses as
        // not here - the `ERR_NOTFOUNDCLIENT` this command's error table has.
        "CMD_SEND_SHORTMAIL" => Command::SendMail {
            conn,
            to: pid(request).unwrap_or_default(),
            subject: text("mes_subject"),
            body: text("mes_body"),
            sent_at: now(),
        },
        "CMD_GET_SHORTMAILLIST" => Command::ListMail {
            conn,
            folder: MailFolder::Inbox,
        },
        "CMD_GET_SENDSHORTMAILLIST" => Command::ListMail {
            conn,
            folder: MailFolder::Sent,
        },
        "CMD_GET_SHORTMAIL" => Command::ReadMail {
            conn,
            folder: MailFolder::Inbox,
            mail: mail_id(request),
        },
        "CMD_GET_SENDSHORTMAIL" => Command::ReadMail {
            conn,
            folder: MailFolder::Sent,
            mail: mail_id(request),
        },
        "CMD_DEL_SHORTMAIL" => Command::DeleteMail {
            conn,
            folder: MailFolder::Inbox,
            mail: mail_id(request),
        },
        "CMD_DEL_SENDSHORTMAIL" => Command::DeleteMail {
            conn,
            folder: MailFolder::Sent,
            mail: mail_id(request),
        },
        _ => return None,
    })
}

/// Free text as this client can read it back.
///
/// Its tokenizer takes a quoted string whole, up to the next quote, and has no
/// escape (`FUN_00ce49b0`, `docs/pes2013-reply-routing.md`), so a quote inside
/// a value ends it early and fails the whole reply. A PES 2013 client cannot
/// send one; text from another title, or from storage, can carry one.
fn unquoted(text: &str) -> String {
    text.replace('"', "'")
}

fn flist_entry(entry: &SocialEntry, state: &str) -> KvMessage {
    let mut r = KvMessage::new();
    r.set_text("name", &unquoted(entry.name.as_str()));
    r.set_num("pid", wire_pid(entry.profile.get()));
    r.set_text("state", state);
    r
}

/// `CMD_GET_FRIENDLIST`: every entry the client's parser reads, in one list.
pub fn friend_list<'a>(
    entries: impl IntoIterator<Item = (&'a SocialEntry, &'static str)>,
) -> KvMessage {
    let list: Vec<KvMessage> = entries
        .into_iter()
        .map(|(e, state)| flist_entry(e, state))
        .collect();
    let mut reply = named("CMD_GET_FRIENDLIST", ResultCode::NoErr);
    reply.set_num("friend_num", list.len() as i64);
    reply.set_list("flist", list);
    reply
}

/// PES 2012's answer to `CMD_GET_BLACKLIST`: `list_num` and `blist`, each
/// row `pid` and `name`, then the friend list watch push.
///
/// READ (2026-10-20, `pes2012.exe` reply parser at `0x5304c0`, reached from
/// the scene at `0x6205d0`): it requires `result` NOERR, reads `list_num`
/// and per row `blist[i].pid` and `blist[i].name`. It does not read `count`,
/// which is what the other titles' shape sends. No friend list frame goes out
/// here: the scene that asks for it sends its own `CMD_GET_FRIENDLIST`, and a
/// second frame under the black list request's `rqid` would be a stray.
pub fn pes2012_black_list_reply(entries: &[SocialEntry]) -> Vec<KvMessage> {
    let rows: Vec<KvMessage> = entries
        .iter()
        .filter(|e| e.blocked)
        .map(|e| {
            let mut r = KvMessage::new();
            r.set_num("pid", wire_pid(e.profile.get()));
            r.set_text("name", &unquoted(e.name.as_str()));
            r
        })
        .collect();
    let mut reply = named("CMD_GET_BLACKLIST", ResultCode::NoErr);
    reply.set_num("list_num", rows.len() as i64);
    reply.set_list("blist", rows);
    vec![reply, watch("CMD_WATCH_FRIENDLIST")]
}

/// `YES` or `NO`, enum 0x5a in PES 2012's image (READ, `corpus/pes2012/reference/enums.txt`).
fn yes_no(value: bool) -> &'static str {
    if value {
        "YES"
    } else {
        "NO"
    }
}

/// One `flist` row as PES 2012's reader takes it.
///
/// READ (2026-10-22, the accessors at `0x5da6d0..0x5dbbe0` in a
/// `dump_image` of `pes2012.exe`): `name`, `pid` (signed 32 bits), `state`
/// (enum 0x1b), `rating`, `division` (enum 0x19, `D5` to `D1`), `is_login`
/// and `is_ingame` (enum 0x5a, `YES` or `NO`), `lobby_name`, `block_name`,
/// `room_name` and `room_id` for where an online friend is. `server` is
/// read through enum 0x55 (`GATE ACCOUNT MENU VDPCHAT`), which has no value
/// for a lobby, so it is left out. Where the friend is shown is CHOSEN from
/// the World's location.
fn pes2011_flist_entry(entry: &SocialEntry, state: &str) -> KvMessage {
    let mut r = flist_entry(entry, state);
    r.set_text("is_login", yes_no(entry.online));
    r.set_text(
        "is_ingame",
        yes_no(entry.location.as_ref().is_some_and(|at| at.in_match)),
    );
    if let (true, Some(at)) = (entry.online, &entry.location) {
        r.set_text("lobby_name", &unquoted(&at.lobby));
        r.set_text("block_name", &unquoted(&at.lobby));
        if let Some(room) = &at.room {
            r.set_text("room_name", &unquoted(room));
            r.set_num("room_id", i64::from(at.room_id));
        }
    }
    r
}

/// One `list` row of PES 2012's `CMD_SEARCH_PLAYER` reply.
///
/// READ (2026-10-22, accessors `0x61cb00..0x61db40`): `pid`, `xuid`, `name`,
/// `lobby_name`, `svrtype` (enum 0x55), `block_name`, `room_name`, `rating`,
/// `division` (enum 0x19), `mode` (enum 0x3e), `is_restricted` and `inmatch`
/// (enum 0x5a) and `block_id`. A search that finds nobody still sends
/// `count`. The reply carries no `manner` and no `room_id`, which the other
/// titles' search rows have.
fn pes2011_search_row(hit: &pes_world::model::SearchHit, is_restricted: bool) -> KvMessage {
    let p = &hit.profile;
    let mut r = KvMessage::new();
    r.set_num("pid", wire_pid(p.id.get()));
    r.set_text("name", &unquoted(p.name.as_str()));
    let rating = p.stats.current_rating();
    r.set_num("rating", i64::from(rating));
    r.set_text("division", crate::pes2013_division::division(rating));
    if is_restricted {
        r.set_text("is_restricted", "NO");
    }
    r.set_text(
        "inmatch",
        yes_no(hit.location.as_ref().is_some_and(|at| at.in_match)),
    );
    if let Some(at) = &hit.location {
        r.set_text("lobby_name", &unquoted(&at.lobby));
        r.set_text("block_name", &unquoted(&at.lobby));
        r.set_num("block_id", i64::from(at.lobby_index) + 1);
        if let Some(room) = &at.room {
            r.set_text("room_name", &unquoted(room));
        }
    }
    r
}

/// PES 2011's and PES 2012's rendering of the messages whose rows their
/// readers take with more or other fields than PES 2013's. `None` for
/// everything else. `is_restricted` is PES 2012 only: PES 2011's image has
/// no such key (READ, absent from its `.rdata`).
///
/// The inbox rows carry `mail_type`, `reply_enable` and `read_flag` besides
/// the sent list's fields (READ, `0x61f2c0`): without `reply_enable` the
/// Reply button is off, and without `read_flag` every mail shows unread.
/// `MAIL_NORMAL` is enum 0x27's first value; `reply_enable` is `YES` because
/// every mail here comes from a player (CHOSEN).
pub fn pes2011_render(message: &Message, is_restricted: bool) -> Option<Vec<KvMessage>> {
    Some(match message {
        Message::SocialOverview {
            friends,
            sent,
            received,
        } => {
            let rows: Vec<KvMessage> = friends
                .iter()
                .map(|e| pes2011_flist_entry(e, FRIEND))
                .chain(sent.iter().map(|e| pes2011_flist_entry(e, SENT_REQUEST)))
                .chain(
                    received
                        .iter()
                        .map(|e| pes2011_flist_entry(e, RECEIVED_REQUEST)),
                )
                .collect();
            let mut reply = named("CMD_GET_FRIENDLIST", ResultCode::NoErr);
            reply.set_num("friend_num", rows.len() as i64);
            reply.set_list("flist", rows);
            vec![reply]
        }
        Message::PlayerSearchResults(found) => {
            let mut reply = named("CMD_SEARCH_PLAYER", ResultCode::NoErr);
            reply.set_num("count", found.len() as i64);
            reply.set_list(
                "list",
                found
                    .iter()
                    .map(|hit| pes2011_search_row(hit, is_restricted))
                    .collect(),
            );
            vec![reply]
        }
        Message::MailList {
            folder: MailFolder::Inbox,
            mails,
        } => {
            let rows = mails
                .iter()
                .map(|m| {
                    let mut r = mail_entry(m, MailFolder::Inbox);
                    r.set_text("mail_type", "MAIL_NORMAL");
                    r.set_text("reply_enable", "YES");
                    r.set_text("read_flag", yes_no(m.read));
                    r
                })
                .collect::<Vec<_>>();
            let mut reply = named("CMD_GET_SHORTMAILLIST", ResultCode::NoErr);
            reply.set_num("smail_num", rows.len() as i64);
            reply.set_list("smlist", rows);
            vec![reply]
        }
        Message::MailDetail {
            folder: MailFolder::Inbox,
            mail,
        } => {
            // READ (`0x611350`): `from_pid`, `from_name`, `mail_type`,
            // `reply_enable`, `date`, `mes_subject` and `mes_body`, at the
            // top level of the reply.
            let mut reply = named("CMD_GET_SHORTMAIL", ResultCode::NoErr);
            for (key, value) in mail_entry(mail, MailFolder::Inbox).iter() {
                if let Some(n) = value.as_i64() {
                    reply.set_num(key, n);
                } else if let Some(t) = value.as_str() {
                    reply.set_text(key, t);
                }
            }
            reply.set_text("mail_type", "MAIL_NORMAL");
            reply.set_text("reply_enable", "YES");
            reply.set_text("mes_body", &unquoted(&mail.body));
            vec![reply]
        }
        _ => return None,
    })
}

/// A bare `NOERR` push on one of the two friend watches, which is what makes
/// the client ask for its list again.
fn watch(name: &str) -> KvMessage {
    crate::watches::push(name)
}

/// One `smlist` entry, from the side the list is for.
fn mail_entry(mail: &Mail, folder: MailFolder) -> KvMessage {
    let mut r = KvMessage::new();
    r.set_num("smail_id", i64::from(mail.id.get()));
    match folder {
        MailFolder::Sent => {
            r.set_num("to_pid", wire_pid(mail.to.get()));
            r.set_text("to_name", &unquoted(mail.to_name.as_str()));
        }
        MailFolder::Inbox => {
            r.set_num("from_pid", wire_pid(mail.from.get()));
            r.set_text("from_name", &unquoted(mail.from_name.as_str()));
        }
    }
    // Seconds, which fit the unsigned 32 bits the client reads until 2106.
    r.set_num("date", mail.sent_at as i64);
    r.set_text("mes_subject", &unquoted(&mail.subject));
    r
}

fn mail_list(command: &str, folder: MailFolder, mails: &[Mail]) -> KvMessage {
    let mut reply = named(command, ResultCode::NoErr);
    reply.set_num("smail_num", mails.len() as i64);
    reply.set_list(
        "smlist",
        mails.iter().map(|m| mail_entry(m, folder)).collect(),
    );
    reply
}

/// PES 2013's rendering of the messages this module is about, or `None` for a
/// message the bridge renders itself.
pub fn render(message: &Message) -> Option<Vec<KvMessage>> {
    Some(match message {
        Message::SocialOverview {
            friends,
            sent,
            received,
        } => vec![friend_list(
            friends
                .iter()
                .map(|e| (e, FRIEND))
                .chain(sent.iter().map(|e| (e, SENT_REQUEST)))
                .chain(received.iter().map(|e| (e, RECEIVED_REQUEST))),
        )],
        // Pushed after the graph changes. The two lists answer a request the
        // client may still have outstanding; the watch is what it is waiting
        // for otherwise.
        Message::FriendList(entries) => {
            let friends: Vec<_> = entries
                .iter()
                .filter(|e| !e.blocked)
                .map(|e| (e, FRIEND))
                .collect();
            let mut blacklist = named("CMD_GET_BLACKLIST", ResultCode::NoErr);
            blacklist.set_num("count", entries.iter().filter(|e| e.blocked).count() as i64);
            vec![
                friend_list(friends),
                blacklist,
                watch("CMD_WATCH_FRIENDLIST"),
            ]
        }
        Message::FriendRequestReceived { .. } => vec![watch("CMD_WATCH_FRIENDREQ")],
        // To the asker, whose outstanding request just ended. Its own
        // `CMD_SEND_FRIENDREQ` was answered when the offer went out, so the
        // refusal frame reaches nothing on this client; the push is what
        // refreshes its list.
        Message::FriendRequestFailed { reason } => {
            let mut refused = named("CMD_SEND_FRIENDREQ", ResultCode::Refused);
            refused.set_text(
                "reason",
                match reason {
                    // A withdrawn offer reads as a declined one here: this
                    // client has one refusal frame for both.
                    FriendFailure::Declined | FriendFailure::Withdrawn => "Declined",
                    FriendFailure::OwnListFull => "OwnListFull",
                    FriendFailure::TheirListFull => "TheirListFull",
                    FriendFailure::Failed => "Failed",
                },
            );
            vec![refused, watch("CMD_WATCH_FRIENDREQ")]
        }
        Message::FriendRequestAccepted => vec![watch("CMD_WATCH_FRIENDLIST")],

        Message::MatchRejectsUpdated {
            list: RejectList::Match,
            ..
        } => {
            vec![named("CMD_SET_MATCHREJECTPID", ResultCode::NoErr)]
        }
        Message::MatchRejectList {
            list: RejectList::Match,
            entries,
        } => {
            let mut reply = named("CMD_GET_MATCHREJECTLIST", ResultCode::NoErr);
            reply.set_num("reject_list_num", entries.len() as i64);
            let list = entries
                .iter()
                .map(|e| {
                    let mut r = KvMessage::new();
                    r.set_num("pid", wire_pid(e.profile.get()));
                    r.set_text("pname", &unquoted(e.name.as_str()));
                    r
                })
                .collect();
            reply.set_list("reject_list", list);
            vec![reply]
        }

        Message::MailSent { mail } => {
            let mut reply = named("CMD_SEND_SHORTMAIL", ResultCode::NoErr);
            reply.set_num("smail_id", i64::from(mail.get()));
            vec![reply]
        }
        Message::MailReceived(mail) => {
            let mut push = watch("CMD_WATCH_SHORTMAIL");
            push.set_num("smail_num", 1);
            push.set_list("smlist", vec![mail_entry(mail, MailFolder::Inbox)]);
            vec![push]
        }
        Message::MailList {
            folder: MailFolder::Inbox,
            mails,
        } => {
            vec![mail_list("CMD_GET_SHORTMAILLIST", MailFolder::Inbox, mails)]
        }
        Message::MailList {
            folder: MailFolder::Sent,
            mails,
        } => {
            vec![mail_list(
                "CMD_GET_SENDSHORTMAILLIST",
                MailFolder::Sent,
                mails,
            )]
        }
        Message::MailDetail { folder, mail } => {
            let command = match folder {
                MailFolder::Inbox => "CMD_GET_SHORTMAIL",
                MailFolder::Sent => "CMD_GET_SENDSHORTMAIL",
            };
            let mut reply = named(command, ResultCode::NoErr);
            for (key, value) in mail_entry(mail, *folder).iter() {
                if let Some(n) = value.as_i64() {
                    reply.set_num(key, n);
                } else if let Some(t) = value.as_str() {
                    reply.set_text(key, t);
                }
            }
            reply.set_text("mes_body", &unquoted(&mail.body));
            vec![reply]
        }
        Message::MailDeleted { folder } => vec![named(
            match folder {
                MailFolder::Inbox => "CMD_DEL_SHORTMAIL",
                MailFolder::Sent => "CMD_DEL_SENDSHORTMAIL",
            },
            ResultCode::NoErr,
        )],
        // The one refusal this command's own error table names.
        Message::Rejected {
            operation: Operation::SendMail,
            reason: Reject::PlayerNotHere,
        } => {
            let mut reply = named("CMD_SEND_SHORTMAIL", ResultCode::Refused);
            reply.set_text(envelope::RESULT, "ERR_NOTFOUNDCLIENT");
            vec![reply]
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_world::ids::ProfileId;
    use pes_world::model::Name;

    fn entry(id: i32, name: &str, blocked: bool) -> SocialEntry {
        SocialEntry {
            profile: ProfileId(id),
            name: Name::new(name),
            blocked,
            online: false,
            location: None,
        }
    }

    #[test]
    fn the_pes2012_black_list_has_list_num_and_rows_and_no_count() {
        let out = pes2012_black_list_reply(&[entry(2, "friend", false), entry(3, "blocked", true)]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].command(), Some("CMD_GET_BLACKLIST"));
        assert_eq!(out[0].num("list_num"), Some(1));
        assert_eq!(out[0].num("count"), None);
        assert!(out[0].get("blist").is_some());
        assert_eq!(out[1].command(), Some("CMD_WATCH_FRIENDLIST"));
    }

    #[test]
    fn an_empty_pes2012_black_list_is_list_num_zero() {
        let out = pes2012_black_list_reply(&[]);
        assert_eq!(out[0].num("list_num"), Some(0));
    }

    fn online(id: i32, name: &str) -> SocialEntry {
        SocialEntry {
            online: true,
            location: Some(pes_world::model::PlayerLocation {
                lobby: "Lobby 1".into(),
                lobby_index: 0,
                room: None,
                room_id: 0,
                in_match: false,
            }),
            ..entry(id, name, false)
        }
    }

    #[test]
    fn a_pes2011_friend_row_says_whether_the_friend_is_online_and_where() {
        let out = pes2011_render(
            &Message::SocialOverview {
                friends: vec![online(2, "Yara")],
                sent: vec![],
                received: vec![entry(3, "Zara", false)],
            },
            true,
        )
        .expect("rendered");
        let rows = out[0].list("flist").expect("rows");
        assert_eq!(out[0].num("friend_num"), Some(2));
        assert_eq!(rows[0].text("state"), Some(FRIEND));
        assert_eq!(rows[0].text("is_login"), Some("YES"));
        assert_eq!(rows[0].text("block_name"), Some("Lobby 1"));
        assert_eq!(rows[1].text("state"), Some(RECEIVED_REQUEST));
        assert_eq!(rows[1].text("is_login"), Some("NO"));
        // Enum 0x55 has no lobby value, so `server` is not sent.
        assert_eq!(rows[0].text("server"), None);
    }

    #[test]
    fn a_pes2011_search_reply_carries_its_rows_in_list() {
        let profile = pes_world::model::Profile::new(
            ProfileId(5),
            pes_world::ids::UserId(5),
            Name::new("Yara"),
        );
        let hit = pes_world::model::SearchHit {
            profile,
            location: None,
        };
        let out = pes2011_render(&Message::PlayerSearchResults(vec![hit.clone()]), true)
            .expect("rendered");
        assert_eq!(out[0].num("count"), Some(1));
        let rows = out[0].list("list").expect("rows");
        assert_eq!(rows[0].text("name"), Some("Yara"));
        assert_eq!(rows[0].text("is_restricted"), Some("NO"));
        assert_eq!(rows[0].text("inmatch"), Some("NO"));
        assert_eq!(rows[0].num("manner"), None);
        let out =
            pes2011_render(&Message::PlayerSearchResults(vec![hit]), false).expect("rendered");
        assert_eq!(out[0].list("list").unwrap()[0].text("is_restricted"), None);
    }

    #[test]
    fn an_inbox_row_has_the_flags_the_pes2011_reader_takes() {
        let mail = Mail {
            id: MailId(4),
            from: ProfileId(2),
            from_name: Name::new("Xavi"),
            to: ProfileId(3),
            to_name: Name::new("Yara"),
            subject: "Hello".into(),
            body: "Friend".into(),
            sent_at: 1_792_637_269,
            read: true,
        };
        let out = pes2011_render(
            &Message::MailList {
                folder: MailFolder::Inbox,
                mails: vec![mail],
            },
            true,
        )
        .expect("rendered");
        let row = &out[0].list("smlist").expect("rows")[0];
        assert_eq!(row.text("mail_type"), Some("MAIL_NORMAL"));
        assert_eq!(row.text("reply_enable"), Some("YES"));
        assert_eq!(row.text("read_flag"), Some("YES"));
        assert_eq!(row.text("from_name"), Some("Xavi"));
    }
}
