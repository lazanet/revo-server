//! What an operator edits from the web panel's Announcements page: the
//! EULA/terms notice, the 2010-2013 lobby greeting, and the news list.
//!
//! Three small tables rather than one, because the three are edited on
//! separate forms and read by separate wire replies, and a single-row table
//! with a fixed id is the simplest shape for a value that is either "the
//! current notice" or "the current greeting" and never a list of either.
//!
//! This module only persists and reads back what an operator saved. It does
//! not decide what a title's wire reply looks like - that is
//! `pes_service_gate::assets::NoticeFeed`, `pes_era_keyvalue::gateinfo`'s
//! `InformationFeed`, `pes_era_keyvalue::pes2013_menu`'s `LobbyInfoFeed` and
//! `pes_era_keyvalue::pes2021_menu`'s `OnlineNewsFeed`, each fed from
//! [`Announcements`] by the composition root in `pes-server`.

use rusqlite::{params, Connection, OptionalExtension};

use crate::to_err;
use pes_storage::storage::StorageError;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS announcement_notice (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    text TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS announcement_lobby (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    title TEXT NOT NULL DEFAULT '',
    intro TEXT NOT NULL DEFAULT '',
    info  TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS announcement_news (
    news_id   INTEGER PRIMARY KEY AUTOINCREMENT,
    position  INTEGER NOT NULL,
    title     TEXT NOT NULL,
    body      TEXT NOT NULL,
    posted_at INTEGER NOT NULL DEFAULT 0
);
";

/// One news item as an operator wrote it, before it is rendered into any
/// particular title's wire shape (`pes_service_gate::NewsItem`,
/// `pes_era_keyvalue::gateinfo::InformationItem`,
/// `pes_era_keyvalue::pes2021_menu::NewsInfo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnnouncementNews {
    pub id: i64,
    pub title: String,
    pub body: String,
    /// Unix seconds. `0` when the operator left the date blank.
    pub date: i64,
}

/// The 2010-2013 lobby's greeting. Empty is a legitimate value, and is what a
/// deployment that has said nothing gets: see
/// `pes_era_keyvalue::pes2013_menu::LobbyInfo`, which this mirrors field for
/// field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AnnouncementLobby {
    pub title: String,
    pub intro: String,
    pub info: String,
}

/// Everything the Announcements page edits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Announcements {
    /// The EULA/terms notice, plain text with a blank line between
    /// paragraphs. `None` until an operator saves one for the first time, so
    /// a fresh deployment keeps whatever static default or `notice_html`
    /// configuration it already had.
    pub notice: Option<String>,
    pub lobby: AnnouncementLobby,
    /// In display order. See [`SqliteAnnouncements::reorder_news`].
    pub news: Vec<AnnouncementNews>,
}

/// SQLite-backed storage for [`Announcements`].
pub struct SqliteAnnouncements {
    conn: Connection,
}

impl SqliteAnnouncements {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self, StorageError> {
        let conn = Connection::open(path).map_err(to_err)?;
        Self::init(conn)
    }

    pub fn in_memory() -> Result<Self, StorageError> {
        let conn = Connection::open_in_memory().map_err(to_err)?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, StorageError> {
        conn.execute_batch(SCHEMA).map_err(to_err)?;
        Ok(Self { conn })
    }

    /// Everything saved so far, for reading at start-up and for rendering the
    /// admin page.
    pub fn load(&self) -> Result<Announcements, StorageError> {
        Ok(Announcements {
            notice: self.notice()?,
            lobby: self.lobby()?,
            news: self.list_news()?,
        })
    }

    pub fn notice(&self) -> Result<Option<String>, StorageError> {
        self.conn
            .query_row(
                "SELECT text FROM announcement_notice WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(to_err)
    }

    pub fn set_notice(&self, text: &str) -> Result<(), StorageError> {
        self.conn
            .execute(
                "INSERT INTO announcement_notice (id, text) VALUES (1, ?1)
                 ON CONFLICT(id) DO UPDATE SET text = excluded.text",
                params![text],
            )
            .map_err(to_err)?;
        Ok(())
    }

    pub fn lobby(&self) -> Result<AnnouncementLobby, StorageError> {
        self.conn
            .query_row(
                "SELECT title, intro, info FROM announcement_lobby WHERE id = 1",
                [],
                |r| {
                    Ok(AnnouncementLobby {
                        title: r.get(0)?,
                        intro: r.get(1)?,
                        info: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(to_err)
            .map(Option::unwrap_or_default)
    }

    pub fn set_lobby(&self, lobby: &AnnouncementLobby) -> Result<(), StorageError> {
        self.conn
            .execute(
                "INSERT INTO announcement_lobby (id, title, intro, info) VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET title = excluded.title, intro = excluded.intro,
                     info = excluded.info",
                params![lobby.title, lobby.intro, lobby.info],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// In display order (`position`, then `news_id` to break a tie between
    /// two rows a reorder has not yet separated).
    pub fn list_news(&self) -> Result<Vec<AnnouncementNews>, StorageError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT news_id, title, body, posted_at FROM announcement_news
                 ORDER BY position, news_id",
            )
            .map_err(to_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(AnnouncementNews {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    body: r.get(2)?,
                    date: r.get(3)?,
                })
            })
            .map_err(to_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(to_err)?;
        Ok(rows)
    }

    /// Add one item at the end of the list and return its id.
    pub fn add_news(&self, title: &str, body: &str, date: i64) -> Result<i64, StorageError> {
        let next_position: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM announcement_news",
                [],
                |r| r.get(0),
            )
            .map_err(to_err)?;
        self.conn
            .execute(
                "INSERT INTO announcement_news (position, title, body, posted_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![next_position, title, body, date],
            )
            .map_err(to_err)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Replace one item's text and date, leaving its position alone.
    pub fn update_news(
        &self,
        id: i64,
        title: &str,
        body: &str,
        date: i64,
    ) -> Result<(), StorageError> {
        self.conn
            .execute(
                "UPDATE announcement_news SET title = ?2, body = ?3, posted_at = ?4
                 WHERE news_id = ?1",
                params![id, title, body, date],
            )
            .map_err(to_err)?;
        Ok(())
    }

    pub fn delete_news(&self, id: i64) -> Result<(), StorageError> {
        self.conn
            .execute(
                "DELETE FROM announcement_news WHERE news_id = ?1",
                params![id],
            )
            .map_err(to_err)?;
        Ok(())
    }

    /// Set the display order to exactly `ids`, in the order given.
    ///
    /// An id not already in the table is silently skipped rather than
    /// inserted: this is how the panel moves a row up or down, not how it
    /// creates one. Ids not named here keep whatever position they had,
    /// after the ones this call placed, so a stale request cannot delete a
    /// row it did not mention.
    pub fn reorder_news(&self, ids: &[i64]) -> Result<(), StorageError> {
        let tx = self.conn.unchecked_transaction().map_err(to_err)?;
        for (position, id) in ids.iter().enumerate() {
            tx.execute(
                "UPDATE announcement_news SET position = ?2 WHERE news_id = ?1",
                params![id, position as i64],
            )
            .map_err(to_err)?;
        }
        tx.commit().map_err(to_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_saved_is_the_honest_default() {
        let db = SqliteAnnouncements::in_memory().unwrap();
        let all = db.load().unwrap();
        assert_eq!(all.notice, None);
        assert_eq!(all.lobby, AnnouncementLobby::default());
        assert!(all.news.is_empty());
    }

    #[test]
    fn the_notice_round_trips_and_can_be_replaced() {
        let db = SqliteAnnouncements::in_memory().unwrap();
        db.set_notice("Scheduled downtime Sunday.").unwrap();
        assert_eq!(
            db.notice().unwrap().as_deref(),
            Some("Scheduled downtime Sunday.")
        );
        db.set_notice("Downtime is over.").unwrap();
        assert_eq!(db.notice().unwrap().as_deref(), Some("Downtime is over."));
    }

    #[test]
    fn the_lobby_greeting_round_trips() {
        let db = SqliteAnnouncements::in_memory().unwrap();
        db.set_lobby(&AnnouncementLobby {
            title: "House".into(),
            intro: "Welcome".into(),
            info: "Be kind".into(),
        })
        .unwrap();
        let lobby = db.lobby().unwrap();
        assert_eq!(lobby.title, "House");
        assert_eq!(lobby.intro, "Welcome");
        assert_eq!(lobby.info, "Be kind");
    }

    #[test]
    fn news_items_are_added_edited_deleted_and_reordered() {
        let db = SqliteAnnouncements::in_memory().unwrap();
        let a = db.add_news("First", "a", 100).unwrap();
        let b = db.add_news("Second", "b", 200).unwrap();
        assert_eq!(
            db.list_news()
                .unwrap()
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            vec![a, b]
        );

        db.update_news(a, "First (edited)", "a2", 150).unwrap();
        let after_edit = db.list_news().unwrap();
        assert_eq!(after_edit[0].title, "First (edited)");
        assert_eq!(after_edit[0].date, 150);

        db.reorder_news(&[b, a]).unwrap();
        assert_eq!(
            db.list_news()
                .unwrap()
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            vec![b, a]
        );

        db.delete_news(b).unwrap();
        assert_eq!(
            db.list_news()
                .unwrap()
                .iter()
                .map(|n| n.id)
                .collect::<Vec<_>>(),
            vec![a]
        );
    }

    #[test]
    fn a_reopened_database_keeps_everything() {
        let dir = std::env::temp_dir().join(format!("pes-announcements-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");

        {
            let db = SqliteAnnouncements::open(&path).unwrap();
            db.set_notice("Persisted notice").unwrap();
            db.set_lobby(&AnnouncementLobby {
                title: "T".into(),
                intro: "I".into(),
                info: "F".into(),
            })
            .unwrap();
            db.add_news("Persisted", "body", 42).unwrap();
        }
        {
            let db = SqliteAnnouncements::open(&path).unwrap();
            let all = db.load().unwrap();
            assert_eq!(all.notice.as_deref(), Some("Persisted notice"));
            assert_eq!(all.lobby.title, "T");
            assert_eq!(all.news.len(), 1);
            assert_eq!(all.news[0].title, "Persisted");
        }

        let _ = std::fs::remove_dir_all(dir);
    }
}
