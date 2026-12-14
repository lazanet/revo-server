//! PES 2012's community topics (the community's board).
//!
//! READ (2026-10-19) from a dump of `pes2012.exe`, request builders at
//! `0x54d870`..`0x554400` and reply parsers (slot tables, every key
//! required):
//!
//! | command | sends | reply |
//! |---|---|---|
//! | `CMD_CREATE_COMMU_TOPIC` | `title`, `comment` | `topic_id` |
//! | `CMD_GET_COMMU_TOPIC_LIST` | `index` | `topic_count`, `topic_total_count`, `topic_list` (at most 100) |
//! | `CMD_GET_COMMU_TOPIC_COMMENT` | `topic_id`, `commu_id`, `index` | `comment_list_num`, `total_comment_num`, `comment_list` |
//! | `CMD_ADD_COMMU_TOPIC_COMMENT` | `topic_id`, `comment` | `index` |
//! | `CMD_DEL_COMMU_TOPIC_COMMENT` | `index`, `topic_id` | |
//! | `CMD_DEL_COMMU_TOPIC` | `topic_id` | |
//!
//! A topic row is `update_date`, `comment_count`, `topic_id`, `topic_title`
//! and `topic_owner_info`, a player record. A comment is `index`, `date`,
//! `pid`, `enable` (enum `NOTDELETE`, `SELFDELETE`, `OPEDELETE`),
//! `user_enable` (`FALSE`, `TRUE`), `name`, `comment`, `npid`. The client's
//! own error names for these are `ERR_COMMUTOPICNOTEXIST` and
//! `ERR_COMMUTOPICCOMMENTNOTEXIST`.
//!
//! # What this server keeps
//!
//! CHOSEN. A topic is stored with the member who made it, a comment with
//! its author and a deletion with whoever deleted, all under one player
//! record ([`KEY`]), and every read merges the records of all players (the
//! arrangement of `crate::pes2011_commu_league`). A topic's id is its
//! community's id times 10000 plus a sequence number. The topic's own text is
//! its first comment. A page is 20 topics or comments from `index`. The
//! community's owner and the topic's owner may delete a topic; the author or
//! the community's owner a comment, which stays in the list as `SELFDELETE` or
//! `OPEDELETE` with no text. INFERRED: `user_enable` says whether the asker
//! may delete the comment, from the name.

use pes_proto::KvMessage;

use crate::envelope::{self, ResultCode};
use crate::pes2011_commu_league::Who;
use crate::player_settings::{Fields, PlayerSettings};

/// Where a player's topics and comments are kept. CHOSEN.
pub const KEY: &str = "pes2013.ctopic";

pub const CREATE: &str = "CMD_CREATE_COMMU_TOPIC";
pub const LIST: &str = "CMD_GET_COMMU_TOPIC_LIST";
pub const COMMENTS: &str = "CMD_GET_COMMU_TOPIC_COMMENT";
pub const ADD: &str = "CMD_ADD_COMMU_TOPIC_COMMENT";
pub const DEL_COMMENT: &str = "CMD_DEL_COMMU_TOPIC_COMMENT";
pub const DEL: &str = "CMD_DEL_COMMU_TOPIC";

/// The commands PES 2012 is served here.
pub const COMMANDS: &[&str] = &[CREATE, LIST, COMMENTS, ADD, DEL_COMMENT, DEL];

/// Topics or comments in one page. CHOSEN; the topic parser accepts 100.
pub const PAGE: usize = 20;
/// The longest title or comment kept. CHOSEN.
pub const TEXT_MAX: usize = 200;
const SEP: char = '\u{1f}';

#[derive(Debug, Clone, PartialEq, Eq)]
struct Topic {
    id: i64,
    commu: i64,
    owner: i64,
    title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Comment {
    topic: i64,
    index: i64,
    pid: i64,
    date: i64,
    text: String,
    /// `NOTDELETE`, `SELFDELETE` or `OPEDELETE`.
    state: &'static str,
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(TEXT_MAX)
        .collect::<String>()
        .trim()
        .to_string()
}

fn topics(store: &PlayerSettings) -> Vec<Topic> {
    let records = store.records(KEY);
    let removed: Vec<i64> = records
        .iter()
        .flat_map(|(_, f)| f.iter())
        .filter_map(|(k, _)| k.strip_prefix('X')?.parse().ok())
        .collect();
    let mut out: Vec<Topic> = records
        .iter()
        .flat_map(|(pid, fields)| {
            fields.iter().filter_map(move |(k, v)| {
                let id: i64 = k.strip_prefix('T')?.parse().ok()?;
                let (commu, title) = v.split_once(SEP)?;
                Some(Topic {
                    id,
                    commu: commu.parse().ok()?,
                    owner: *pid,
                    title: title.to_string(),
                })
            })
        })
        .filter(|t| !removed.contains(&t.id))
        .collect();
    out.sort_by_key(|t| t.id);
    out
}

fn comments(store: &PlayerSettings, topic: i64) -> Vec<Comment> {
    let records = store.records(KEY);
    let prefix = format!("C{topic}.");
    let marks = format!("D{topic}.");
    let mut deleted: std::collections::BTreeMap<i64, &'static str> = Default::default();
    for (_, fields) in &records {
        for (k, v) in fields {
            if let Some(i) = k.strip_prefix(&marks).and_then(|i| i.parse().ok()) {
                deleted.entry(i).or_insert(if v == "SELFDELETE" {
                    "SELFDELETE"
                } else {
                    "OPEDELETE"
                });
            }
        }
    }
    let mut out: Vec<Comment> = records
        .iter()
        .flat_map(|(pid, fields)| {
            let deleted = &deleted;
            let prefix = prefix.as_str();
            fields.iter().filter_map(move |(k, v)| {
                let index: i64 = k.strip_prefix(prefix)?.parse().ok()?;
                let (date, text) = v.split_once(SEP)?;
                let state = deleted.get(&index).copied().unwrap_or("NOTDELETE");
                Some(Comment {
                    topic,
                    index,
                    pid: *pid,
                    date: date.parse().ok()?,
                    text: if state == "NOTDELETE" {
                        text.to_string()
                    } else {
                        String::new()
                    },
                    state,
                })
            })
        })
        .collect();
    out.sort_by_key(|c| c.index);
    out
}

fn player_record(pid: i64) -> KvMessage {
    let mut m = KvMessage::new();
    m.set_num("pid", pid);
    m.set_text("name", &crate::pes2013_commu::city_member_name(pid, ""));
    m.set_num("manner", 0);
    m.set_text("is_restricted", "NO");
    m.set_text("division", "NONE");
    m.set_num("rating", 0);
    m.set_text("status", "LOGOUT");
    m.set_text("lang", "ANY");
    m.set_num("index", 0);
    m.set_text("npid", "");
    m
}

fn number(request: &KvMessage, key: &str) -> Option<i64> {
    request
        .num(key)
        .or_else(|| request.text(key)?.trim().parse().ok())
}

fn upsert(fields: &mut Fields, key: String, value: String) {
    match fields.iter_mut().find(|(k, _)| *k == key) {
        Some((_, v)) => *v = value,
        None => fields.push((key, value)),
    }
}

/// What a changing command does.
#[derive(Debug, Clone)]
pub struct Plan {
    pub result: &'static str,
    /// The asker's new record when the command succeeds and changes it.
    pub record: Option<Fields>,
    /// `topic_id` (create) or `index` (add), the one number the reply names.
    pub id: Option<i64>,
}

fn refuse(result: &'static str) -> Plan {
    Plan {
        result,
        record: None,
        id: None,
    }
}

/// Decide a changing command.
pub fn plan(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Plan {
    let mine = store.get(who.player, KEY).unwrap_or_default();
    let mut fields = mine.clone();
    let mut id = None;
    match request.command().unwrap_or_default() {
        CREATE => {
            let Some(commu) = who.commu else {
                return refuse("ERR_NOTJOINEDCOMMU");
            };
            let title = clean(request.text("title").unwrap_or_default());
            if title.is_empty() {
                return refuse("ERR_INVALIDARG");
            }
            let seq = topics(store)
                .iter()
                .filter(|t| t.commu == commu)
                .map(|t| t.id - commu * 10_000)
                .max()
                .unwrap_or(0)
                + 1;
            if seq > 9_999 {
                return refuse("ERR_TOOMANYRECORDS");
            }
            let topic = commu * 10_000 + seq;
            upsert(
                &mut fields,
                format!("T{topic}"),
                format!("{commu}{SEP}{title}"),
            );
            upsert(
                &mut fields,
                format!("C{topic}.1"),
                format!(
                    "{}{SEP}{}",
                    who.now,
                    clean(request.text("comment").unwrap_or_default())
                ),
            );
            id = Some(topic);
        }
        ADD => {
            let Some(topic) = number(request, "topic_id")
                .and_then(|t| topics(store).into_iter().find(|x| x.id == t))
            else {
                return refuse("ERR_COMMUTOPICNOTEXIST");
            };
            if Some(topic.commu) != who.commu {
                return refuse("ERR_NOTJOINEDCOMMU");
            }
            let text = clean(request.text("comment").unwrap_or_default());
            if text.is_empty() {
                return refuse("ERR_INVALIDARG");
            }
            let index = comments(store, topic.id).last().map_or(0, |c| c.index) + 1;
            upsert(
                &mut fields,
                format!("C{}.{index}", topic.id),
                format!("{}{SEP}{text}", who.now),
            );
            id = Some(index);
        }
        DEL_COMMENT => {
            let Some(topic) = number(request, "topic_id") else {
                return refuse("ERR_INVALIDARG");
            };
            let index = number(request, "index").unwrap_or(0);
            let Some(comment) = comments(store, topic)
                .into_iter()
                .find(|c| c.index == index)
            else {
                return refuse("ERR_COMMUTOPICCOMMENTNOTEXIST");
            };
            let own = comment.pid == who.player;
            if !own && who.owner != Some(who.player) {
                return refuse("ERR_NOTCOMMUOWNER");
            }
            upsert(
                &mut fields,
                format!("D{topic}.{index}"),
                (if own { "SELFDELETE" } else { "OPEDELETE" }).to_string(),
            );
        }
        DEL => {
            let Some(topic) = number(request, "topic_id")
                .and_then(|t| topics(store).into_iter().find(|x| x.id == t))
            else {
                return refuse("ERR_COMMUTOPICNOTEXIST");
            };
            if topic.owner != who.player && who.owner != Some(who.player) {
                return refuse("ERR_NOTCOMMUOWNER");
            }
            upsert(&mut fields, format!("X{}", topic.id), "1".into());
        }
        _ => {}
    }
    Plan {
        result: "NOERR",
        record: (fields != mine).then_some(fields),
        id,
    }
}

/// Keep the change a command makes, once it has been answered.
pub fn apply(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<Fields> {
    let command = request.command()?;
    if !COMMANDS.contains(&command) || matches!(command, LIST | COMMENTS) {
        return None;
    }
    let record = plan(store, who, request).record?;
    store
        .save(who.player, KEY, record.clone())
        .then_some(record)
}

/// The reply to one of [`COMMANDS`], or `None` for any other command.
pub fn answer(store: &PlayerSettings, who: &Who, request: &KvMessage) -> Option<KvMessage> {
    let command = request.command()?;
    if !COMMANDS.contains(&command) {
        return None;
    }
    let mut reply = envelope::reply_to(request, ResultCode::NoErr);
    match command {
        LIST => {
            let commu = who.commu;
            let mut all: Vec<Topic> = topics(store)
                .into_iter()
                .filter(|t| Some(t.commu) == commu)
                .collect();
            all.reverse();
            let skip = number(request, "index").unwrap_or(0).max(0) as usize;
            let rows: Vec<KvMessage> = all
                .iter()
                .skip(skip)
                .take(PAGE)
                .map(|t| {
                    let all = comments(store, t.id);
                    let mut m = KvMessage::new();
                    m.set_num("update_date", all.last().map_or(0, |c| c.date));
                    m.set_num("comment_count", all.len() as i64);
                    m.set_num("topic_id", t.id);
                    m.set_text("topic_title", &t.title);
                    m.set_list("topic_owner_info", vec![player_record(t.owner)]);
                    m
                })
                .collect();
            reply.set_num("topic_count", rows.len() as i64);
            reply.set_num("topic_total_count", all.len() as i64);
            reply.set_list("topic_list", rows);
        }
        COMMENTS => {
            let topic = number(request, "topic_id").unwrap_or(0);
            if !topics(store).iter().any(|t| t.id == topic) {
                reply.set_text(envelope::RESULT, "ERR_COMMUTOPICNOTEXIST");
                return Some(reply);
            }
            let all = comments(store, topic);
            let skip = number(request, "index").unwrap_or(0).max(0) as usize;
            let rows: Vec<KvMessage> = all
                .iter()
                .skip(skip)
                .take(PAGE)
                .map(|c| {
                    let mut m = KvMessage::new();
                    m.set_num("index", c.index);
                    m.set_num("date", c.date);
                    m.set_num("pid", c.pid);
                    m.set_text("enable", c.state);
                    let may = c.pid == who.player || who.owner == Some(who.player);
                    m.set_text("user_enable", if may { "TRUE" } else { "FALSE" });
                    m.set_text("name", &crate::pes2013_commu::city_member_name(c.pid, ""));
                    m.set_text("comment", &c.text);
                    m.set_text("npid", "");
                    m
                })
                .collect();
            reply.set_num("comment_list_num", rows.len() as i64);
            reply.set_num("total_comment_num", all.len() as i64);
            reply.set_list("comment_list", rows);
        }
        _ => {
            let plan = plan(store, who, request);
            reply.set_text(envelope::RESULT, plan.result);
            if plan.result == "NOERR" {
                match (command, plan.id) {
                    (CREATE, Some(id)) => {
                        reply.set_num("topic_id", id);
                    }
                    (ADD, Some(id)) => {
                        reply.set_num("index", id);
                    }
                    _ => {}
                }
            }
        }
    }
    Some(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_proto::Title;

    fn who(player: i64) -> Who {
        Who {
            title: Title::Pes2012,
            player,
            commu: Some(5),
            owner: Some(1),
            now: 100,
        }
    }

    fn request(command: &str) -> KvMessage {
        let mut m = KvMessage::new();
        m.set_num(envelope::RQID, 1)
            .set_text(envelope::MSG, command);
        m
    }

    fn run(store: &PlayerSettings, who: &Who, request: &KvMessage) -> KvMessage {
        let reply = answer(store, who, request).expect("answered");
        apply(store, who, request);
        reply
    }

    #[test]
    fn a_topic_collects_comments_and_a_deleted_one_stays_listed() {
        let store = PlayerSettings::default();
        let mut create = request(CREATE);
        create
            .set_text("title", "Rules")
            .set_text("comment", "Be kind");
        let made = run(&store, &who(2), &create);
        assert_eq!(made.num("topic_id"), Some(50_001));
        let mut add = request(ADD);
        add.set_num("topic_id", 50_001)
            .set_text("comment", "Agreed");
        assert_eq!(run(&store, &who(3), &add).num("index"), Some(2));
        let list = run(&store, &who(3), &request(LIST));
        assert_eq!(list.num("topic_total_count"), Some(1));
        let row = &list.list("topic_list").unwrap()[0];
        assert_eq!(row.num("comment_count"), Some(2));
        assert_eq!(row.text("topic_title"), Some("Rules"));
        let mut ask = request(COMMENTS);
        ask.set_num("topic_id", 50_001).set_num("index", 0);
        let shown = run(&store, &who(3), &ask);
        assert_eq!(shown.num("comment_list_num"), Some(2));
        let mut del = request(DEL_COMMENT);
        del.set_num("topic_id", 50_001).set_num("index", 2);
        assert_eq!(
            run(&store, &who(4), &del).text("result"),
            Some("ERR_NOTCOMMUOWNER")
        );
        assert_eq!(run(&store, &who(3), &del).text("result"), Some("NOERR"));
        let shown = run(&store, &who(1), &ask);
        let second = &shown.list("comment_list").unwrap()[1];
        assert_eq!(second.text("enable"), Some("SELFDELETE"));
        assert_eq!(second.text("comment"), Some(""));
        assert_eq!(second.text("user_enable"), Some("TRUE"));
    }

    #[test]
    fn a_topic_is_deleted_by_its_owner_or_the_community_owner_only() {
        let store = PlayerSettings::default();
        let mut create = request(CREATE);
        create.set_text("title", "T").set_text("comment", "c");
        run(&store, &who(2), &create);
        let mut del = request(DEL);
        del.set_num("topic_id", 50_001);
        assert_eq!(
            run(&store, &who(3), &del).text("result"),
            Some("ERR_NOTCOMMUOWNER")
        );
        assert_eq!(run(&store, &who(1), &del).text("result"), Some("NOERR"));
        assert_eq!(
            run(&store, &who(2), &request(LIST)).num("topic_total_count"),
            Some(0)
        );
        assert_eq!(
            run(&store, &who(2), &del).text("result"),
            Some("ERR_COMMUTOPICNOTEXIST")
        );
    }
}
