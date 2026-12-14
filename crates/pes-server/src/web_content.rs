//! The Announcements admin page: the EULA/terms notice, the 2010-2013 lobby
//! greeting, and the news list every title's gate or asset service can show.
//!
//! Kept apart from `web.rs`, which owns accounts and the rest of the admin
//! panel, so the two pieces of work do not collide in one file. This module
//! only adds a handful of route lines to `web.rs` (see its `route` method)
//! and one field to `WebApp` (see [`AnnouncementsAdmin`]); everything else -
//! the page markup, the forms, the database reads and writes -- lives
//! here.
//!
//! # Where an edit goes
//!
//! [`AnnouncementsAdmin`] holds the database and one live feed per wire
//! shape that needs the content: [`pes_service_gate::assets::NoticeFeed`]
//! for the EULA/terms text, [`pes_service_gate::NewsFeed`] for PES6/WE2007's
//! news service,
//! [`pes_era_keyvalue::gateinfo::InformationFeed`] for the key-value titles'
//! `CMD_GET_INFORMATIONLIST`,
//! [`pes_era_keyvalue::pes2013_menu::LobbyInfoFeed`] for
//! `CMD_GET_LOBBYINFO`, and
//! [`pes_era_keyvalue::pes2021_menu::OnlineNewsFeed`] for the 2021
//! generation's `CMD_GET_DMM_ONLINE_NEWS`. Every handler below writes the
//! database first and then recomputes every feed from what was just written,
//! so the database is always the one source of truth and a feed can never
//! drift from it. `pes-server/src/main.rs` builds one `AnnouncementsAdmin`
//! at start-up, reads it once to seed every gate/news/asset service it
//! constructs, and hands the same handle to [`crate::web::WebApp`].
//!
//! # What is deliberately left out
//!
//! `CMD_GET_GLOBALINFOTITLELIST`/`CMD_GET_TOPINFOLIST`/`CMD_GET_PRETOPINFOLIST`
//! (the key-value titles' other announcement list) and PES 2017/2021's own
//! reply to `CMD_GET_LOBBYINFO` are not wired to this page: nothing observed
//! or decompiled establishes either list's entry shape or that command's
//! reply for those titles (see `pes_era_keyvalue::gateinfo::write_announcements`
//! and the note on `handshake_login` in `pes_era_keyvalue::menu`), and
//! inventing fields for them would be exactly the mistake `docs/pes2013-bringup.md`
//! documents this project making before. They stay at their existing,
//! correct default (an empty, well-formed list) until a capture settles what
//! they should carry.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use pes_era_keyvalue::gateinfo::{InformationFeed, InformationItem};
use pes_era_keyvalue::pes2013_menu::{LobbyInfo, LobbyInfoFeed};
use pes_era_keyvalue::pes2021_menu::{NewsInfo, OnlineNewsFeed};
use pes_service_gate::assets::NoticeFeed;
use pes_service_gate::http::HttpResponse;
use pes_service_gate::{NewsFeed, NewsItem};
use pes_storage::storage::StorageError;
use pes_storage_sqlite::{AnnouncementLobby, AnnouncementNews, SqliteAnnouncements};

use crate::web::{csrf_field, esc, page, Session, WebApp};

/// The database and every live feed the Announcements page keeps in step.
///
/// Cheap to clone: every field is already `Arc`-backed (the database behind
/// a `Mutex`, each feed behind its own lock), so this is handed to
/// `pes-server/src/main.rs`'s gate/news/asset services and to [`WebApp`]
/// without anything being duplicated.
#[derive(Clone)]
pub struct AnnouncementsAdmin {
    pub(crate) db: Arc<Mutex<SqliteAnnouncements>>,
    pub notice: NoticeFeed,
    pub information: InformationFeed,
    pub lobby: LobbyInfoFeed,
    pub news: NewsFeed,
    pub online_news: OnlineNewsFeed,
}

impl AnnouncementsAdmin {
    /// Read whatever an operator already saved and build the feeds every
    /// service reads from, so a restart shows exactly what was showing
    /// before it.
    pub fn open(db: Arc<Mutex<SqliteAnnouncements>>) -> Result<Self, StorageError> {
        let loaded = db.lock().expect("no panic holds this lock").load()?;
        Ok(Self {
            db,
            notice: NoticeFeed::new(loaded.notice),
            information: InformationFeed::new(information_items(&loaded.news)),
            lobby: LobbyInfoFeed::new(lobby_info(&loaded.lobby)),
            news: NewsFeed::new(news_items(&loaded.news)),
            online_news: OnlineNewsFeed::new(online_news_entry(&loaded.news)),
        })
    }

    /// An empty, in-memory instance, for a deployment with no database and
    /// for tests. Every feed starts at its own honest default (see each
    /// feed type's doc comment).
    /// The first news item in display order, for the public pages' banner.
    pub(crate) fn newest_news(
        &self,
    ) -> Option<pes_storage_sqlite::announcements::AnnouncementNews> {
        self.db
            .lock()
            .expect("no panic holds this lock")
            .load()
            .ok()?
            .news
            .into_iter()
            .find(|n| !is_page_item(&n.title))
    }

    /// The news items that are the public Rules and FAQ page rather than
    /// news, with the tag taken off their title, in display order.
    pub(crate) fn tagged_news(&self) -> Vec<pes_storage_sqlite::announcements::AnnouncementNews> {
        let loaded = self.db.lock().expect("no panic holds this lock").load();
        loaded
            .map(|l| l.news)
            .unwrap_or_default()
            .into_iter()
            .filter(|n| is_page_item(&n.title))
            .map(|mut n| {
                n.title = n
                    .title
                    .trim_start_matches("[rules]")
                    .trim_start_matches("[faq]")
                    .trim()
                    .to_string();
                n
            })
            .collect()
    }

    #[allow(dead_code)] // used by tests only
    pub fn in_memory() -> Self {
        let db = Arc::new(Mutex::new(
            SqliteAnnouncements::in_memory().expect("an in-memory database always opens"),
        ));
        Self::open(db).expect("an in-memory database always opens")
    }

    /// Push the database's current content into every feed. Called after
    /// every write below, so the feeds and the database can never disagree
    /// about what was just saved.
    fn refresh(&self) -> Result<(), StorageError> {
        let loaded = self.db.lock().expect("no panic holds this lock").load()?;
        self.notice.set(loaded.notice);
        self.information.set(information_items(&loaded.news));
        self.lobby.set(lobby_info(&loaded.lobby));
        self.news.set(news_items(&loaded.news));
        self.online_news.set(online_news_entry(&loaded.news));
        Ok(())
    }
}

/// Whether a news title is a Rules or FAQ entry for the public site
/// (**chosen**: a `[rules]` or `[faq]` prefix).
fn is_page_item(title: &str) -> bool {
    title.starts_with("[rules]") || title.starts_with("[faq]")
}

/// `CMD_GET_INFORMATIONLIST`'s items, from the operator's own news list.
/// `important` and `present` are left at their `InformationItem` default:
/// nothing on this page distinguishes an important item from an ordinary
/// one, and inventing that distinction is not this page's job.
fn information_items(news: &[AnnouncementNews]) -> Vec<InformationItem> {
    news.iter()
        .map(|n| InformationItem::new(n.id, n.date, &n.title, &n.body))
        .collect()
}

/// PES6/WE2007's news items, from the same list. That service's `NewsItem`
/// has only a title and a body, so the date the panel keeps is not sent
/// here; nothing observed shows this service reading one.
fn news_items(news: &[AnnouncementNews]) -> Vec<NewsItem> {
    news.iter()
        .map(|n| NewsItem::new(&n.title, &n.body))
        .collect()
}

fn lobby_info(lobby: &AnnouncementLobby) -> LobbyInfo {
    LobbyInfo {
        title: lobby.title.clone(),
        intro: lobby.intro.clone(),
        info: lobby.info.clone(),
    }
}

/// `CMD_GET_DMM_ONLINE_NEWS`'s one record: the item at the top of the
/// operator's own order, or none. **Chosen**: nothing observed shows this
/// reply carrying more than one item at a time (see
/// `pes_era_keyvalue::pes2021_menu::NewsInfo`), so an operator who wants a
/// particular item shown here moves it to the top of the list with the
/// same reorder control that orders every other title's list.
fn online_news_entry(news: &[AnnouncementNews]) -> Option<NewsInfo> {
    news.first().map(|n| NewsInfo {
        announce_id: n.id,
        begin_date: n.date,
        end_date: 0,
        text: if n.title.is_empty() {
            n.body.clone()
        } else {
            format!("{}: {}", n.title, n.body)
        },
        category: "SYSTEM".to_string(),
    })
}

/// Days since the Unix epoch for a Gregorian civil date, Howard Hinnant's
/// `days_from_civil`: the standard constant-time algorithm for converting a
/// proleptic Gregorian date with no library and no floating point.
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of [`days_from_civil`].
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Parse an operator's `YYYY-MM-DD`, or `0` for a blank field. `0` is what
/// [`format_date`] reads back as the empty string, so a date nobody set
/// round-trips as nobody having set one.
fn parse_date(s: &str) -> i64 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    let parts: Vec<&str> = s.split('-').collect();
    let (Some(y), Some(m), Some(d)) = (
        parts.first().and_then(|v| v.parse::<i64>().ok()),
        parts.get(1).and_then(|v| v.parse::<i64>().ok()),
        parts.get(2).and_then(|v| v.parse::<i64>().ok()),
    ) else {
        return 0;
    };
    days_from_civil(y, m, d) * 86_400
}

/// `unix_seconds` as `YYYY-MM-DD`, or the empty string for `0`. Midday
/// rather than midnight-exact arithmetic is not needed: this only ever
/// round-trips a date this same page wrote with [`parse_date`], which always
/// lands on a UTC midnight.
fn format_date(unix_seconds: i64) -> String {
    if unix_seconds == 0 {
        return String::new();
    }
    let (y, m, d) = civil_from_days(unix_seconds.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

impl WebApp {
    pub(crate) fn admin_announcements_page(&self, session: &Session) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        let loaded = match self
            .announcements
            .db
            .lock()
            .expect("no panic holds this lock")
            .load()
        {
            Ok(loaded) => loaded,
            Err(e) => return HttpResponse::text(500, format!("cannot read announcements: {e}\n")),
        };

        let news_rows: String = loaded
            .news
            .iter()
            .map(|item| {
                format!(
                    "<tr><td>\
                     <form method=\"post\" action=\"/admin/announcements/news/{id}\">{csrf}\
                     <input type=\"text\" name=\"title\" value=\"{title}\" required>\
                     <textarea name=\"body\" rows=\"2\" style=\"width:100%\">{body}</textarea>\
                     <label>Date <input type=\"text\" name=\"date\" value=\"{date}\" placeholder=\"YYYY-MM-DD\"></label>\
                     <button type=\"submit\">Save</button></form></td>\
                     <td style=\"vertical-align:top\">\
                     <form method=\"post\" action=\"/admin/announcements/news/{id}/move\">{csrf}\
                     <input type=\"hidden\" name=\"direction\" value=\"up\">\
                     <button type=\"submit\">Up</button></form>\
                     <form method=\"post\" action=\"/admin/announcements/news/{id}/move\">{csrf}\
                     <input type=\"hidden\" name=\"direction\" value=\"down\">\
                     <button type=\"submit\">Down</button></form>\
                     <form method=\"post\" action=\"/admin/announcements/news/{id}/delete\">{csrf}\
                     <button type=\"submit\" class=\" btn-danger\">Delete</button></form></td></tr>",
                    id = item.id,
                    csrf = csrf_field(session),
                    title = esc(&item.title),
                    body = esc(&item.body),
                    date = esc(&format_date(item.date)),
                )
            })
            .collect();

        let body = format!(
            "<div class=\"card\"><h2>EULA / terms notice</h2>\
             <p class=\"muted\">Plain text. A blank line starts a new paragraph. \
             Shown as a web page to a browser and as plain text to the game itself; \
             see docs/setup.md.</p>\
             <form method=\"post\" action=\"/admin/announcements/notice\">{csrf}\
             <textarea name=\"notice\" rows=\"8\" style=\"width:100%\">{notice}</textarea>\
             <button type=\"submit\">Save notice</button></form></div>\
             <div class=\"card\"><h2>Lobby greeting</h2>\
             <p class=\"muted\">Shown by PES 2010-2013's lobby (CMD_GET_LOBBYINFO).</p>\
             <form method=\"post\" action=\"/admin/announcements/lobby\">{csrf}\
             <label>Title <input type=\"text\" name=\"title\" value=\"{lobby_title}\"></label>\
             <label>Introduction <input type=\"text\" name=\"intro\" value=\"{lobby_intro}\"></label>\
             <label>Info <input type=\"text\" name=\"info\" value=\"{lobby_info}\"></label>\
             <button type=\"submit\">Save greeting</button></form></div>\
             <div class=\"card\"><h2>News</h2>\
             <p class=\"muted\">Shown by PES6/WE2007's news service, the key-value \
             titles' information list, and (the top item only) PES 2021/2017's \
             online news.</p>\
             <table><tr><th>Item</th><th></th></tr>{news_rows}</table>\
             <h3>Add a news item</h3>\
             <form method=\"post\" action=\"/admin/announcements/news\">{csrf}\
             <label>Title <input type=\"text\" name=\"title\" required></label>\
             <label>Body <textarea name=\"body\" rows=\"2\" style=\"width:100%\"></textarea></label>\
             <label>Date <input type=\"text\" name=\"date\" placeholder=\"YYYY-MM-DD\"></label>\
             <button type=\"submit\">Add</button></form></div>",
            csrf = csrf_field(session),
            notice = esc(loaded.notice.as_deref().unwrap_or("")),
            lobby_title = esc(&loaded.lobby.title),
            lobby_intro = esc(&loaded.lobby.intro),
            lobby_info = esc(&loaded.lobby.info),
        );
        HttpResponse::html(200, page("Announcements", session, None, &body))
    }

    pub(crate) fn admin_set_notice(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !WebApp::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let notice = fields.get("notice").map(String::as_str).unwrap_or("");
        // `refresh` locks the same mutex, which `std::sync::Mutex` does not
        // allow re-entering from one thread; the guard is bound to a name
        // and dropped explicitly so it cannot outlive this write by being
        // kept alive as a statement-level temporary.
        let db = self
            .announcements
            .db
            .lock()
            .expect("no panic holds this lock");
        let write = db.set_notice(notice);
        drop(db);
        let result = write.and_then(|()| self.announcements.refresh());
        if let Err(e) = result {
            tracing::error!(error = %e, "cannot save the announcements notice");
        }
        HttpResponse::redirect("/admin/announcements")
    }

    pub(crate) fn admin_set_lobby(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !WebApp::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let get = |name: &str| {
            fields
                .get(name)
                .map(String::as_str)
                .unwrap_or("")
                .to_string()
        };
        let lobby = AnnouncementLobby {
            title: get("title"),
            intro: get("intro"),
            info: get("info"),
        };
        let db = self
            .announcements
            .db
            .lock()
            .expect("no panic holds this lock");
        let write = db.set_lobby(&lobby);
        drop(db);
        let result = write.and_then(|()| self.announcements.refresh());
        if let Err(e) = result {
            tracing::error!(error = %e, "cannot save the lobby greeting");
        }
        HttpResponse::redirect("/admin/announcements")
    }

    pub(crate) fn admin_add_news(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !WebApp::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let title = fields.get("title").map(String::as_str).unwrap_or("").trim();
        if title.is_empty() {
            return HttpResponse::redirect("/admin/announcements");
        }
        let body = fields.get("body").map(String::as_str).unwrap_or("");
        let date = parse_date(fields.get("date").map(String::as_str).unwrap_or(""));
        let db = self
            .announcements
            .db
            .lock()
            .expect("no panic holds this lock");
        let write = db.add_news(title, body, date);
        drop(db);
        let result = write.and_then(|_| self.announcements.refresh());
        if let Err(e) = result {
            tracing::error!(error = %e, "cannot add a news item");
        }
        HttpResponse::redirect("/admin/announcements")
    }

    pub(crate) fn admin_news_action(
        &self,
        session: &Session,
        fields: &HashMap<String, String>,
        path: &str,
    ) -> HttpResponse {
        if let Err(r) = self.require_admin(session) {
            return r;
        }
        if !WebApp::csrf_ok(session, fields) {
            return HttpResponse::text(403, "Bad request\n");
        }
        let rest = path
            .strip_prefix("/admin/announcements/news/")
            .unwrap_or("");
        let (id_part, action) = rest.split_once('/').unwrap_or((rest, ""));
        let Ok(id) = id_part.parse::<i64>() else {
            return HttpResponse::text(404, "Not found\n");
        };

        let result = (|| -> Result<(), StorageError> {
            let db = self
                .announcements
                .db
                .lock()
                .expect("no panic holds this lock");
            match action {
                "" => {
                    let title = fields.get("title").map(String::as_str).unwrap_or("");
                    let body = fields.get("body").map(String::as_str).unwrap_or("");
                    let date = parse_date(fields.get("date").map(String::as_str).unwrap_or(""));
                    db.update_news(id, title, body, date)?;
                }
                "delete" => db.delete_news(id)?,
                "move" => {
                    let ids: Vec<i64> = db.list_news()?.iter().map(|n| n.id).collect();
                    let Some(at) = ids.iter().position(|i| *i == id) else {
                        return Ok(());
                    };
                    let swap_with = match fields.get("direction").map(String::as_str) {
                        Some("up") if at > 0 => Some(at - 1),
                        Some("down") if at + 1 < ids.len() => Some(at + 1),
                        _ => None,
                    };
                    if let Some(other) = swap_with {
                        let mut reordered = ids;
                        reordered.swap(at, other);
                        db.reorder_news(&reordered)?;
                    }
                }
                _ => return Ok(()),
            }
            Ok(())
        })();
        match result.and_then(|()| self.announcements.refresh()) {
            Ok(()) => {}
            Err(e) => tracing::error!(error = %e, action, id, "cannot update a news item"),
        }
        HttpResponse::redirect("/admin/announcements")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, SteamVerifyMode};
    use crate::steam_verify::FakeSteamProfileFetcher;
    use pes_service_gate::http::HttpRequest;
    use pes_storage_sqlite::SqliteIdentity;

    fn app() -> WebApp {
        WebApp::new(
            Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
            None,
            None,
            Arc::new(Config::default()),
            SteamVerifyMode::None,
            Arc::new(FakeSteamProfileFetcher::default()),
            Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
            AnnouncementsAdmin::in_memory(),
        )
    }

    fn get(path: &str) -> HttpRequest {
        HttpRequest {
            method: "GET".into(),
            path: path.into(),
            query: String::new(),
            host: String::new(),
            user_agent: String::new(),
            cookie: String::new(),
            body: String::new(),
            peer: None,
            forwarded_for: None,
            forwarded_chain: Vec::new(),
        }
    }

    fn form(path: &str, fields: &[(&str, &str)]) -> HttpRequest {
        let body = fields
            .iter()
            .map(|(k, v)| format!("{k}={}", v.replace('&', "%26")))
            .collect::<Vec<_>>()
            .join("&");
        HttpRequest {
            method: "POST".into(),
            body,
            ..get(path)
        }
    }

    fn cookie_from(response: &HttpResponse) -> String {
        response
            .headers
            .iter()
            .find(|(name, _)| name == "Set-Cookie")
            .map(|(_, v)| v.split(';').next().unwrap_or("").to_string())
            .expect("a session cookie")
    }

    fn extract_csrf(response: &HttpResponse) -> String {
        let body = String::from_utf8(response.body.clone()).unwrap();
        let marker = "name=\"csrf\" value=\"";
        let start = body.find(marker).expect("a csrf field") + marker.len();
        body[start..].split('"').next().unwrap().to_string()
    }

    /// A fresh admin session: register the first account, make it an admin
    /// directly in storage (there is no other path to the first admin), and
    /// log in again so the session picks up the flag, the same sequence
    /// `web.rs`'s own admin tests use.
    fn admin_session(app: &WebApp) -> String {
        let register_page = app.route(&get("/register"));
        let cookie = cookie_from(&register_page);
        let mut register = form(
            "/register",
            &[
                ("username", "root"),
                ("password", "correcthorse"),
                ("csrf", &extract_csrf(&register_page)),
            ],
        );
        register.cookie = cookie;
        let cookie = cookie_from(&app.route(&register));

        let account = app
            .identity
            .lock()
            .unwrap()
            .account_by_username("root")
            .unwrap()
            .unwrap()
            .id;
        app.identity
            .lock()
            .unwrap()
            .set_admin(account, true)
            .unwrap();

        // The session already has this account's flag stale from before it
        // was granted; logging in again is how a real browser would pick up
        // the change too, so the panel's own tests do the same
        // (`web.rs::tests::relogin`).
        let mut login_page_request = get("/login");
        login_page_request.cookie = cookie.clone();
        let login_page = app.route(&login_page_request);
        let mut login = form(
            "/login",
            &[
                ("username", "root"),
                ("password", "correcthorse"),
                ("csrf", &extract_csrf(&login_page)),
            ],
        );
        login.cookie = cookie;
        cookie_from(&app.route(&login))
    }

    #[test]
    fn a_date_round_trips_through_parse_and_format() {
        for (text, seconds) in [
            ("2024-01-01", 1_704_067_200),
            ("1970-01-01", 0),
            ("2000-02-29", 951_782_400),
        ] {
            assert_eq!(parse_date(text), seconds, "{text}");
            if seconds != 0 {
                assert_eq!(format_date(seconds), text, "{seconds}");
            }
        }
        assert_eq!(parse_date(""), 0);
        assert_eq!(format_date(0), "");
        assert_eq!(parse_date("not a date"), 0);
    }

    #[test]
    fn saving_a_notice_reaches_the_live_feed() {
        let admin = AnnouncementsAdmin::in_memory();
        assert_eq!(admin.notice.snapshot().as_ref(), &None);
        admin
            .db
            .lock()
            .unwrap()
            .set_notice("Scheduled downtime")
            .unwrap();
        admin.refresh().unwrap();
        assert_eq!(
            admin.notice.snapshot().as_deref(),
            Some("Scheduled downtime")
        );
    }

    #[test]
    fn a_news_item_reaches_every_titles_feed() {
        let admin = AnnouncementsAdmin::in_memory();
        admin
            .db
            .lock()
            .unwrap()
            .add_news("Maintenance", "Sunday", 1_700_000_000)
            .unwrap();
        admin.refresh().unwrap();

        assert_eq!(admin.information.snapshot().len(), 1);
        assert_eq!(admin.information.snapshot()[0].subject, "Maintenance");
        assert_eq!(admin.news.snapshot().len(), 1);
        assert_eq!(admin.news.snapshot()[0].title, "Maintenance");
        let online = admin.online_news.snapshot();
        assert_eq!(
            online.as_ref().as_ref().map(|n| n.text.as_str()),
            Some("Maintenance: Sunday")
        );
    }

    #[test]
    fn the_lobby_greeting_reaches_its_feed() {
        let admin = AnnouncementsAdmin::in_memory();
        admin
            .db
            .lock()
            .unwrap()
            .set_lobby(&AnnouncementLobby {
                title: "House".into(),
                intro: "Hi".into(),
                info: "Rules".into(),
            })
            .unwrap();
        admin.refresh().unwrap();
        let lobby = admin.lobby.snapshot();
        assert_eq!(lobby.title, "House");
        assert_eq!(lobby.intro, "Hi");
    }

    /// Anonymous is sent to log in, the same as every other admin route.
    #[test]
    fn an_anonymous_visitor_cannot_reach_the_page() {
        let reply = app().route(&get("/admin/announcements"));
        assert_eq!(reply.status, 302);
    }

    /// A signed-in, non-admin session is refused with 403, not redirected:
    /// `require_admin` tells the two cases apart, and this page has to use
    /// the same check as the rest of the panel rather than inventing its
    /// own.
    #[test]
    fn a_signed_in_non_admin_is_refused() {
        let app = app();
        let register_page = app.route(&get("/register"));
        let cookie = cookie_from(&register_page);
        let mut register = form(
            "/register",
            &[
                ("username", "player"),
                ("password", "correcthorse"),
                ("csrf", &extract_csrf(&register_page)),
            ],
        );
        register.cookie = cookie;
        let cookie = cookie_from(&app.route(&register));
        let mut request = get("/admin/announcements");
        request.cookie = cookie;
        assert_eq!(app.route(&request).status, 403);
    }

    /// The whole point of the page: an edit made over HTTP is what the next
    /// request to a real title's reply builder carries, with no restart in
    /// between. Checked against the actual encoders, not against the
    /// database: `GateInfo::write_information` for the key-value titles and
    /// `pes_service_gate::assets::notice_html`/`notice_plain` for the EULA
    /// notice.
    #[test]
    fn an_edit_over_http_reaches_the_real_reply_builders() {
        let app = app();
        let cookie = admin_session(&app);

        // The CSRF token is per session; read it off the page this session
        // can already see.
        let mut page_request = get("/admin/announcements");
        page_request.cookie = cookie.clone();
        let csrf = extract_csrf(&app.route(&page_request));

        let mut save_notice = form(
            "/admin/announcements/notice",
            &[
                ("notice", "Scheduled downtime\n\nSunday 14:00 UTC."),
                ("csrf", &csrf),
            ],
        );
        save_notice.cookie = cookie.clone();
        assert_eq!(app.route(&save_notice).status, 302);

        let mut add_news = form(
            "/admin/announcements/news",
            &[
                ("title", "Maintenance"),
                ("body", "Sunday"),
                ("date", ""),
                ("csrf", &csrf),
            ],
        );
        add_news.cookie = cookie.clone();
        assert_eq!(app.route(&add_news).status, 302);

        // The EULA notice, through the real asset service: the same
        // `AssetService::route` a deployment's HTTP listener calls, fed the
        // exact `NoticeFeed` handle the HTTP handler above just wrote to.
        let assets = pes_service_gate::assets::AssetService {
            notice: app.announcements.notice.clone(),
            ..Default::default()
        };
        let browser = assets.route(&get("/eula/pes")).expect("routed");
        let html = String::from_utf8(browser.body).unwrap();
        assert!(html.contains("<p>Scheduled downtime</p>"), "{html}");
        assert!(html.contains("<p>Sunday 14:00 UTC.</p>"), "{html}");

        let mut game_request = get("/eula/pes");
        game_request.user_agent = "WinningEleven/16.0".into();
        let game = assets.route(&game_request).expect("routed");
        let plain = String::from_utf8(game.body.iter().take_while(|b| **b != 0).copied().collect())
            .unwrap();
        assert!(plain.starts_with("Scheduled downtime"), "{plain}");

        // The key-value information list, through the real gate handler.
        let info = pes_era_keyvalue::gateinfo::GateInfo {
            information: app.announcements.information.clone(),
            ..Default::default()
        };
        let gate = pes_era_keyvalue::gate::GateProfile::new(pes_proto::Title::Pes2013).info(info);
        let mut request = pes_proto::KvMessage::new();
        request.set_text(pes_era_keyvalue::envelope::MSG, "CMD_GET_INFORMATIONLIST");
        request.set_num(pes_era_keyvalue::envelope::RQID, 1);
        let reply = pes_era_keyvalue::service::ContextHandler::answer(gate.handler(), &request)
            .expect("answered");
        assert_eq!(reply.num("info_num"), Some(1));
        let entry = reply
            .list("ilist")
            .and_then(|l| l.first())
            .expect("one entry");
        assert_eq!(entry.text("mes_subject"), Some("Maintenance"));

        // PES6/WE2007's own news service.
        assert_eq!(app.announcements.news.snapshot()[0].title, "Maintenance");
    }

    /// Persistence across reopening the database file: an edit made through
    /// the HTTP handler is still there for an `AnnouncementsAdmin` opened
    /// fresh against the same file, the way a restarted server would see it.
    #[test]
    fn an_edit_survives_reopening_the_database_file() {
        let dir =
            std::env::temp_dir().join(format!("pes-web-announcements-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");

        {
            let db = Arc::new(Mutex::new(SqliteAnnouncements::open(&path).unwrap()));
            let admin = AnnouncementsAdmin::open(db).unwrap();
            let app = WebApp::new(
                Arc::new(Mutex::new(SqliteIdentity::in_memory().unwrap())),
                None,
                None,
                Arc::new(Config::default()),
                SteamVerifyMode::None,
                Arc::new(FakeSteamProfileFetcher::default()),
                Arc::new(crate::steam_openid::FakeSteamOpenIdVerifier::default()),
                admin,
            );
            let cookie = admin_session(&app);
            let mut page_request = get("/admin/announcements");
            page_request.cookie = cookie.clone();
            let csrf = extract_csrf(&app.route(&page_request));
            let mut save = form(
                "/admin/announcements/notice",
                &[("notice", "Persisted notice"), ("csrf", &csrf)],
            );
            save.cookie = cookie;
            assert_eq!(app.route(&save).status, 302);
        }
        {
            let db = Arc::new(Mutex::new(SqliteAnnouncements::open(&path).unwrap()));
            let admin = AnnouncementsAdmin::open(db).unwrap();
            assert_eq!(admin.notice.snapshot().as_deref(), Some("Persisted notice"));
        }

        let _ = std::fs::remove_dir_all(dir);
    }

    /// A `<script>` typed into any of the three forms must not become live
    /// markup on the page the admin panel itself renders back.
    #[test]
    fn the_page_escapes_everything_it_renders_back() {
        let app = app();
        let cookie = admin_session(&app);
        let mut page_request = get("/admin/announcements");
        page_request.cookie = cookie.clone();
        let csrf = extract_csrf(&app.route(&page_request));

        let mut save_lobby = form(
            "/admin/announcements/lobby",
            &[
                ("title", "<script>alert(1)</script>"),
                ("intro", ""),
                ("info", ""),
                ("csrf", &csrf),
            ],
        );
        save_lobby.cookie = cookie.clone();
        app.route(&save_lobby);

        let mut request = get("/admin/announcements");
        request.cookie = cookie;
        let reply = app.route(&request);
        let body = String::from_utf8(reply.body).unwrap();
        assert!(!body.contains("<script>alert(1)</script>"), "{body}");
        assert!(body.contains("&lt;script&gt;"), "{body}");
    }
}
