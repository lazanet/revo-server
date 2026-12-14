//! PES 2017's and PES 2021's news: the title list and one item's body, from the
//! operator's announcements.
//!
//! `CMD_GET_GLOBALINFOTITLELIST` lists the items and `CMD_GET_INFOBODY` fetches
//! one by `announce_id`. Both were answered with nothing to show: the list
//! empty (`crate::gateinfo::write_announcements`, still what PES 2013's
//! `CMD_GET_TOPINFOLIST` gets) and the body a bare acknowledgement. They are
//! answered here from [`crate::gateinfo::InformationFeed`], the list the web
//! panel's Announcements page edits, which the older titles' information list
//! already reads.
//!
//! Every field, its nesting and its type are **observed** from the clients'
//! decoders, and read nowhere against traffic:
//!
//! ```text
//! PES 2021, title list (decoder 0x141c81e60):
//!   announce_info_list: [ { announce_type, title, announce_id, priority, popup_type,
//!                           weekly_info_type, event_id, date, evoked_text,
//!                           list_banner_file_info: {..}, matchday_emblem_info: {..} } ]
//!   annnounce_info_list_num
//! PES 2021, body (decoder 0x141ba99d0):
//!   announce_info: { announce_basic_info: { the list element's fields },
//!                    body, link_url, direct_move, use_template, template_id,
//!                    banner_file_info: {..}, compe_name, compe_start_time }
//! PES 2017, title list (decoder 0x3ede09f):
//!   announce_info_list: [ { announce_type, title, announce_id, date } ]
//!   annnounce_info_list_num
//! PES 2017, body (decoder 0x3ee2755):
//!   announce_info: { announce_basic_info: { announce_type, title, announce_id, date },
//!                    text_1, text_2, param_1, param_2, link_url }
//! ```
//!
//! Every decoder walks the keys it is sent, so a field left out keeps its
//! default; nothing reads the count, which is sent because the name is the
//! client's (observed).
//!
//! What is sent, and why:
//!
//! - `announce_type` is `NO_BANNER_INFO` (both clients' tables, PES 2021
//!   `0x143800d58`, PES 2017 `0x26dd2f0`): the type that goes in the main news
//!   list and whose body handler downloads no banner (observed, PES 2021
//!   `0x1410635e0`, PES 2017 `0x34e025a`). **Chosen** as the plain-text type.
//! - `popup_type` is `ONCE` (PES 2021 table `0x143801d78`): an item is shown
//!   by itself the first time a player reaches the menu after it is posted,
//!   and not again (observed, `0x14102a890`). **Chosen**, as how an operator's
//!   announcement is meant to be seen. PES 2017 has no such field.
//! - `announce_id` is the item's own id. PES 2017 keeps it as 16 bits
//!   (observed, `0x34df687`), so its body is looked up by the low 16 bits of
//!   the id it asks for.
//! - `date` is the item's date in Unix seconds. **Chosen**: the unit is not
//!   established; it is the one this generation's other dates are sent in.
//! - `priority` 0 and the list newest first, as the operator ordered it.
//!   **Chosen.**
//! - PES 2021's `body` is copied by the client as it is (observed,
//!   `0x141063b80`), so the item's text goes there. PES 2017 has `text_1` and
//!   `text_2` and no `body`; **inferred** that `text_1` is the text and
//!   `text_2` a second part, so the text goes in `text_1`.
//! - The banner, emblem, template, weekly and competition fields are left out:
//!   they describe Konami's own event news and nothing here has them.

use pes_proto::{KvMessage, Title};

use crate::context::Context;
use crate::envelope::{self, ResultCode};
use crate::gateinfo::{InformationFeed, InformationItem, ANNOUNCE_LIST, ANNOUNCE_LIST_NUM};
use crate::service::{ContextHandler, Fidelity};

pub const TITLE_LIST: &str = "CMD_GET_GLOBALINFOTITLELIST";
pub const BODY: &str = "CMD_GET_INFOBODY";
const COMMANDS: &[&str] = &[TITLE_LIST, BODY];

/// The `announce_type` of a plain-text item. See the module doc.
pub const PLAIN: &str = "NO_BANNER_INFO";
/// PES 2021's `popup_type` for an item shown by itself once. See the module doc.
pub const POPUP_ONCE: &str = "ONCE";

/// The news for one title's clients.
#[derive(Debug, Clone)]
pub struct Pes2021News {
    title: Title,
    information: InformationFeed,
}

impl PartialEq for Pes2021News {
    /// The feed is a shared handle; two handlers for one title are the same.
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title
    }
}

impl Eq for Pes2021News {}

impl Pes2021News {
    pub fn new(title: Title, information: InformationFeed) -> Self {
        Self { title, information }
    }

    /// The fields one item's list entry and its body's `announce_basic_info`
    /// share.
    fn basic(&self, item: &InformationItem) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text("announce_type", PLAIN)
            .set_text("title", &item.subject);
        match self.title {
            t if t.is_2017_dialect() => {
                r.set_num("announce_id", item.id & 0xffff)
                    .set_num("date", item.date);
            }
            _ => {
                r.set_num("announce_id", item.id)
                    .set_num("priority", 0)
                    .set_text("popup_type", POPUP_ONCE)
                    .set_num("date", item.date);
            }
        }
        r
    }

    fn find(&self, id: i64) -> Option<InformationItem> {
        let items = self.information.snapshot();
        let matches = |item: &&InformationItem| match self.title {
            t if t.is_2017_dialect() => item.id & 0xffff == id & 0xffff,
            _ => item.id == id,
        };
        items.iter().find(matches).cloned()
    }
}

impl ContextHandler for Pes2021News {
    fn context(&self) -> Context {
        Context::Menu
    }

    /// None of its own: this sits in a chain whose first half names the
    /// contexts, and the client sends the list on the gate's connection.
    fn serves(&self, _context: Context) -> bool {
        false
    }

    fn commands(&self) -> &'static [&'static str] {
        COMMANDS
    }

    /// Full: every field these replies carry is the client's, and the ones
    /// left out describe content this server does not have.
    fn fidelity(&self, command: &str) -> Option<Fidelity> {
        COMMANDS.contains(&command).then_some(Fidelity::Full)
    }

    fn answer(&self, request: &KvMessage) -> Option<KvMessage> {
        let command = request.command()?;
        if !COMMANDS.contains(&command) {
            return None;
        }
        let mut reply = envelope::reply_to(request, ResultCode::NoErr);
        match command {
            TITLE_LIST => {
                let items = self.information.snapshot();
                reply.set_list(
                    ANNOUNCE_LIST,
                    items.iter().map(|item| self.basic(item)).collect(),
                );
                reply.set_num(ANNOUNCE_LIST_NUM, items.len() as i64);
            }
            BODY => {
                // An id nobody posted, or one taken down since the list was
                // read, is answered with no item: the decoder keeps its
                // defaults and the screen shows nothing. Chosen over a
                // refusal, which ends in an error dialog.
                if let Some(item) = request.num("announce_id").and_then(|id| self.find(id)) {
                    let mut info = KvMessage::new();
                    info.set_record("announce_basic_info", self.basic(&item));
                    match self.title {
                        t if t.is_2017_dialect() => {
                            info.set_text("text_1", &item.body).set_text("text_2", "");
                        }
                        _ => {
                            info.set_text("body", &item.body);
                        }
                    }
                    reply.set_record("announce_info", info);
                }
            }
            _ => return None,
        }
        Some(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed() -> InformationFeed {
        InformationFeed::new(vec![
            InformationItem::new(70_001, 1_790_000_000, "Maintenance", "Down at noon."),
            InformationItem::new(2, 1_780_000_000, "Welcome", "Hello."),
        ])
    }

    fn ask(news: &Pes2021News, command: &str, id: Option<i64>) -> KvMessage {
        let mut r = KvMessage::new();
        r.set_text(envelope::MSG, command)
            .set_num(envelope::RQID, 3);
        if let Some(id) = id {
            r.set_num("announce_id", id);
        }
        news.answer(&r).expect("answered")
    }

    #[test]
    fn the_list_names_every_item_and_its_body_is_the_text() {
        let news = Pes2021News::new(Title::Pes2021, feed());
        let list = ask(&news, TITLE_LIST, None);
        let items = list.list(ANNOUNCE_LIST).expect("a list");
        assert_eq!(list.num(ANNOUNCE_LIST_NUM), Some(2));
        assert_eq!(items[0].text("title"), Some("Maintenance"));
        assert_eq!(items[0].text("announce_type"), Some(PLAIN));
        assert_eq!(items[0].num("announce_id"), Some(70_001));
        let body = ask(&news, BODY, items[0].num("announce_id"));
        let info = body.record("announce_info").expect("an item");
        assert_eq!(info.text("body"), Some("Down at noon."));
        assert_eq!(
            info.record("announce_basic_info")
                .and_then(|b| b.text("title")),
            Some("Maintenance")
        );
    }

    /// PES 2017 keeps the id in 16 bits and asks with what it kept.
    #[test]
    fn pes2017_asks_by_the_id_it_kept() {
        let news = Pes2021News::new(Title::Pes2017, feed());
        let id = ask(&news, TITLE_LIST, None)
            .list(ANNOUNCE_LIST)
            .expect("a list")[0]
            .num("announce_id");
        assert_eq!(id, Some(70_001 & 0xffff));
        let info = ask(&news, BODY, id)
            .record("announce_info")
            .cloned()
            .expect("an item");
        assert_eq!(info.text("text_1"), Some("Down at noon."));
        assert!(info.text("body").is_none());
    }

    #[test]
    fn an_unknown_item_is_an_empty_answer() {
        let news = Pes2021News::new(Title::Pes2021, feed());
        let reply = ask(&news, BODY, Some(99));
        assert_eq!(reply.text(envelope::RESULT), Some("NOERR"));
        assert!(reply.record("announce_info").is_none());
    }
}
