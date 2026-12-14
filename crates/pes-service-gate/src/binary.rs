//! Rendering the four news-service replies.

use pes_era_fixedbinary::ids;
use pes_proto::{Framing, Packet, Title};
use pes_runtime::{PacketBuf, Parsed, RequestKey, TitleProfile, UnhandledReply};
use pes_world::command::Message;
use pes_world::{Command, ConnId};

use crate::clock::Clock;
use crate::config::{
    NewsConfig, NewsItem, ServerEntry, IP_LEN, NAME_LEN, NEWS_TEXT_MAX, NEWS_TIMESTAMP_LEN,
    NEWS_TITLE_LEN, RECORD_LEN,
};
use crate::provider::NewsFeed;

/// Marks the start and end of a list response. Four zero bytes, a success status.
const LIST_OK: [u8; 4] = [0, 0, 0, 0];

/// The two bytes preceding the timestamp in a news item.
///
/// Constant in every branch of the recorded session's handler, including the
/// banned and at-capacity messages, so nothing distinguishes their meanings.
/// Recorded as observed rather than named.
const NEWS_FLAGS: [u8; 2] = [0x01, 0x01];

/// Serves `0x2005`, `0x2006`, `0x2008` and `0x2200`.
pub struct NewsProfile<C: Clock> {
    framing: Framing,
    variant: Title,
    config: NewsConfig,
    /// News is served from a shared snapshot rather than from `config`, so an
    /// operator can change it without restarting. See [`crate::provider`].
    feed: NewsFeed,
    clock: C,
    /// Players online on this title, published by the game World, for the
    /// server list's count. `None` reports the configured occupancy.
    online: Option<std::sync::Arc<std::sync::atomic::AtomicU32>>,
    /// The deployment's access rules, and where this connection came from,
    /// for the notice a banned address or a full server is shown in place of
    /// the news.
    access: Option<std::sync::Arc<pes_era_fixedbinary::access::AccessPolicy>>,
    source: Option<std::net::IpAddr>,
}

impl<C: Clock> NewsProfile<C> {
    /// Serve the news in `config` and never change it.
    ///
    /// The simple case, and what a deployment with a fixed message uses.
    pub fn new(variant: Title, config: NewsConfig, clock: C) -> Self {
        let feed = NewsFeed::new(config.news.clone());
        Self {
            framing: Framing::PES6,
            variant,
            config,
            feed,
            clock,
            online: None,
            access: None,
            source: None,
        }
    }

    /// Serve news from a feed something else keeps up to date.
    ///
    /// The feed wins over anything in `config.news`, which is then only a
    /// starting value for the feed's own initialisation elsewhere.
    pub fn with_feed(variant: Title, config: NewsConfig, feed: NewsFeed, clock: C) -> Self {
        Self {
            framing: Framing::PES6,
            variant,
            config,
            feed,
            clock,
            online: None,
            access: None,
            source: None,
        }
    }

    /// Stop computing the digest on packets this profile sends.
    ///
    /// The field is still written at full width, zero-filled. See
    /// [`pes_proto::Framing::sign_outbound`].
    /// Show a banned address or a full server a notice in place of the news.
    pub fn with_access(
        mut self,
        access: std::sync::Arc<pes_era_fixedbinary::access::AccessPolicy>,
        source: std::net::IpAddr,
    ) -> Self {
        self.access = Some(access);
        self.source = Some(source);
        self
    }

    /// The notice that replaces the news for this connection, if any
    /// (inferred: banned and at-capacity messages).
    fn access_notice(&self) -> Option<crate::NewsItem> {
        let access = self.access.as_ref()?;
        if access.in_maintenance() {
            let (title, text) = access.maintenance_notice();
            return Some(crate::NewsItem::new(&title, &text));
        }
        if self.source.is_some_and(|ip| access.is_banned(ip)) {
            return Some(crate::NewsItem::new(
                "Banned",
                "Sorry, but you are banned from playing on this server.\r\nContact its administrator if you think this is a mistake.",
            ));
        }
        if access.at_capacity() {
            return Some(crate::NewsItem::new(
                "Server full",
                "Sorry, but the server is full.\r\nPlease come back later.",
            ));
        }
        None
    }

    /// Report `online` as the server list's player count.
    pub fn with_online(mut self, online: std::sync::Arc<std::sync::atomic::AtomicU32>) -> Self {
        self.online = Some(online);
        self
    }

    /// The server list as sent now, with the live count on the main entry.
    fn servers_now(&self) -> Vec<crate::ServerEntry> {
        let mut config = self.config.clone();
        if let Some(online) = &self.online {
            config.report_online(online.load(std::sync::atomic::Ordering::Relaxed));
        }
        // The address the panel last detected.
        if let Some(ip) = self.access.as_ref().and_then(|a| a.advertised()) {
            for s in &mut config.servers {
                s.ip = ip.clone();
            }
        }
        // The server's name as the panel last set it.
        if let Some(name) = self
            .access
            .as_ref()
            .map(|a| a.server_name())
            .filter(|n| !n.trim().is_empty())
        {
            if let Some(main) = config
                .servers
                .iter_mut()
                .find(|s| s.role == crate::config::ServerRole::Main)
            {
                main.name = name;
            }
        }
        config.servers
    }

    pub fn unsigned(mut self) -> Self {
        self.framing = self.framing.unsigned();
        self
    }

    pub fn config(&self) -> &NewsConfig {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut NewsConfig {
        &mut self.config
    }

    /// The feed this profile reads. Clone it to publish into.
    pub fn feed(&self) -> &NewsFeed {
        &self.feed
    }
}

impl<C: Clock> NewsProfile<C> {
    /// PES 2009's gate, where its replayed bodies differ from PES6's.
    ///
    /// Observed from the replay: the server list's begin and end markers are
    /// empty where PES6's are four zero bytes; the news list opens with an
    /// empty `0x2009` and closes with four zero bytes on `0x200b`, the reverse
    /// of PES6; the web list has eleven records; and `0x2300` is answered.
    /// The time is PES6's reply, since the recorded session's four zero bytes
    /// are a placeholder rather than a clock.
    fn pes2009_reply(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        use pes_era_fixedbinary::pes2009;
        match packet.id {
            ids::SERVER_LIST_GET => {
                out.push(0x2002, &[]);
                out.push_with(0x2003, |b| {
                    b.extend_from_slice(&server_list_body(&self.servers_now()))
                });
                out.push(0x2004, &[]);
            }
            // Seam: the replay sends no news items, so nothing establishes PES
            // 2009's `0x200a` layout. PES6's would be the first thing to try;
            // until a client is seen reading it, the list stays empty, the
            // way the replay's is.
            ids::NEWS_GET => {
                out.push(0x2009, &[]);
                out.push(0x200b, &LIST_OK);
            }
            ids::WEB_SERVER_LIST_GET => {
                out.push(0x2201, &pes2009::WEB_LIST_BEGIN);
                for body in pes2009::web_list_packets() {
                    out.push(0x2202, &body);
                }
                out.push(0x2203, &LIST_OK);
            }
            pes2009::GATE_2300 => out.push(0x2301, &pes2009::GATE_2301_BODY),
            _ => return false,
        }
        true
    }
}

/// Write `value` truncated and zero-padded to exactly `width` bytes.
///
/// Both halves matter. The recorded session truncates with `s[:total]` and pads
/// the remainder, so a field is always exactly its width; a longer value would
/// shift every field after it and a shorter one would leave the client reading
/// into the next.
fn write_padded(out: &mut Vec<u8>, value: &str, width: usize) {
    let bytes = value.as_bytes();
    let n = bytes.len().min(width);
    out.extend_from_slice(&bytes[..n]);
    out.extend(std::iter::repeat_n(0u8, width - n));
}

/// Encode one server-list record.
///
/// Layout from the recorded session: id, kind, name padded to 32, address padded
/// to 15, port, occupancy, and [`ServerEntry::tail`], which PES6 sets to the
/// kind again. All integers big-endian.
pub fn write_server_record(out: &mut Vec<u8>, entry: &ServerEntry) {
    out.extend_from_slice(&entry.id.to_be_bytes());
    out.extend_from_slice(&(entry.code as i32).to_be_bytes());
    write_padded(out, &entry.name, NAME_LEN);
    write_padded(out, &entry.ip, IP_LEN);
    out.extend_from_slice(&entry.port.to_be_bytes());
    out.extend_from_slice(&entry.occupants.to_be_bytes());
    out.extend_from_slice(&entry.tail.to_be_bytes());
}

/// The seven ranking and group pages the in-game browser opens, in the order
/// of their types on `0x2202`. Served by the web panel under `/ranking/`.
pub const RANKING_PAGES: [&str; 7] = [
    "we10getrank.html",
    "we10getgrprank.html",
    "we10RankingWeek.html",
    "we10GrpRankingWeek.html",
    "we10RankingCup.html",
    "we10getgrpboard.html",
    "we10getgrpinvitelist.html",
];

/// Width of a URL on `0x2202`.
pub const RANKING_URL_LEN: usize = 128;

/// Encode a `0x2202` body: for each page its type (`nn 00`) and its URL under
/// `base`, padded to [`RANKING_URL_LEN`].
pub fn ranking_url_list(base: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(RANKING_PAGES.len() * (2 + RANKING_URL_LEN));
    for (i, page) in RANKING_PAGES.iter().enumerate() {
        out.extend_from_slice(&[i as u8, 0]);
        let mut url = format!("{base}/ranking/{page}").into_bytes();
        url.truncate(RANKING_URL_LEN);
        url.resize(RANKING_URL_LEN, 0);
        out.extend_from_slice(&url);
    }
    out
}

/// Encode the body of a `0x2003` server-list response.
pub fn server_list_body(servers: &[ServerEntry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(servers.len() * RECORD_LEN);
    for entry in servers {
        write_server_record(&mut out, entry);
    }
    out
}

/// Encode the body of one `0x200a` news item.
///
/// The text is **not** padded to its maximum. The recorded session pads it to 512
/// and then cuts at the first NUL, which for any normal message is the end of the
/// text, so what actually goes on the wire is variable-length. Two of its error
/// branches pad to a full 512 instead, so the client evidently accepts both; the
/// short form is what a working deployment sends.
pub fn news_item_body(timestamp: &str, item: &NewsItem) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 2 + NEWS_TIMESTAMP_LEN + NEWS_TITLE_LEN + item.text.len());
    out.extend_from_slice(&LIST_OK);
    out.extend_from_slice(&NEWS_FLAGS);
    write_padded(&mut out, timestamp, NEWS_TIMESTAMP_LEN);
    write_padded(&mut out, &item.title, NEWS_TITLE_LEN);

    // Truncate at the maximum, then stop at the first NUL, matching the
    // recorded session exactly. A NUL inside configured text would otherwise produce a
    // body the client reads past the end of.
    let text = item.text.as_bytes();
    let end = text.len().min(NEWS_TEXT_MAX);
    let text = &text[..end];
    let end = text.iter().position(|b| *b == 0).unwrap_or(text.len());
    out.extend_from_slice(&text[..end]);
    out
}

impl<C: Clock> TitleProfile for NewsProfile<C> {
    fn framing(&self) -> &Framing {
        &self.framing
    }

    fn describe(&self, id: u16) -> &'static str {
        ids::name(id)
    }

    fn variant(&self) -> Title {
        self.variant
    }

    /// This service holds no domain state at all, so a connection to it never
    /// has to be serialised behind the task that owns one. See
    /// [`pes_runtime::TitleProfile::is_stateless`].
    fn is_stateless(&self) -> bool {
        true
    }

    /// Nothing to render. Never called: a stateless service produces no domain
    /// messages, so nothing reaches this.
    fn render(&self, _message: &Message, _out: &mut PacketBuf) {}

    /// Nothing reaches the World either. Every request is answered from
    /// configuration in [`Self::handle_directly`], so anything arriving here is a
    /// packet this service does not serve, except the client's goodbye.
    ///
    /// `0x0003` is the client's close routine for a service connection: READ
    /// from `pes5.exe`, `0x845ea0` sends it with an empty body and then calls
    /// `closesocket`, each time the client leaves the news service for the
    /// login service. PES6 sends the same (observed). Naming it
    /// `Disconnected` is what tells the stateless loop there is nothing to
    /// answer and nothing to warn about; the client closes the socket itself.
    fn parse(&self, conn: ConnId, packet: &Packet) -> Parsed {
        if packet.id == ids::DISCONNECT {
            return Parsed::Command(Command::Disconnected { conn });
        }
        Parsed::Unhandled(RequestKey::Id(packet.id))
    }

    fn handle_directly(&self, packet: &Packet, out: &mut PacketBuf) -> bool {
        if self.variant == Title::Pes2009 && self.pes2009_reply(packet, out) {
            return true;
        }
        // PES 2008 reads PES6's gate replies (READ: its `0x2002`, `0x2009`
        // and `0x2201` parsers, 0xb03c50, 0xb03aa0 and 0xb038f0, read a
        // status where PES 2009's replay sends none) and asks PES 2009's
        // `0x2300`, whose `0x2301` names the server it dials next (see
        // `pes2008::gate_2301_body`).
        if self.variant == Title::Pes2008 && packet.id == pes_era_fixedbinary::pes2009::GATE_2300 {
            out.push(0x2301, &pes_era_fixedbinary::pes2008::gate_2301_body());
            return true;
        }
        // PES 2008's web list is three 129-byte records in one packet, and
        // its ranking is a POST to the type-0 record's URL (see
        // `pes2008::web_list_body`), so it is answered whether or not the
        // web panel runs.
        if self.variant == Title::Pes2008 && packet.id == ids::WEB_SERVER_LIST_GET {
            use pes_era_fixedbinary::pes2008;
            out.push(0x2201, &pes2008::WEB_LIST_HEAD);
            out.push_with(0x2202, |b| b.extend_from_slice(&pes2008::web_list_body()));
            out.push(0x2203, &LIST_OK);
            return true;
        }
        match packet.id {
            ids::HEARTBEAT => {
                out.push(ids::HEARTBEAT, &packet.body);
                true
            }

            ids::SERVER_LIST_GET => {
                out.push(0x2002, &LIST_OK);
                out.push_with(0x2003, |b| {
                    b.extend_from_slice(&server_list_body(&self.servers_now()))
                });
                out.push(0x2004, &LIST_OK);
                true
            }

            ids::TIME_GET => {
                out.push(0x2007, &self.clock.unix_seconds().to_be_bytes());
                true
            }

            ids::NEWS_GET => {
                out.push(0x2009, &LIST_OK);
                let timestamp = self.clock.timestamp();
                // One snapshot for the whole run, so a refresh landing mid-render
                // cannot produce a list whose begin and end disagree.
                let items = match self.access_notice() {
                    Some(notice) => std::sync::Arc::new(vec![notice]),
                    None => self.feed.snapshot(),
                };
                for item in items.iter() {
                    out.push_with(0x200a, |b| {
                        b.extend_from_slice(&news_item_body(&timestamp, item))
                    });
                }
                // Zero-length, not four zero bytes. The recorded session ends this
                // list differently from the others and the asymmetry is real.
                out.push(0x200b, &[]);
                true
            }

            ids::WEB_SERVER_LIST_GET => match &self.config.ranking_base {
                // The inferred list: `0x2201` of seven zeros and `0x55`,
                // one `0x2202` of seven entries (type `nn 00`, URL in 128
                // bytes), and four zero bytes on `0x2203`.
                Some(base) => {
                    out.push(0x2201, &[0, 0, 0, 0, 0, 0, 0, 0x55]);
                    out.push_with(0x2202, |b| b.extend_from_slice(&ranking_url_list(base)));
                    out.push(0x2203, &LIST_OK);
                    true
                }
                // Begin and end with nothing between them. The recorded session
                // has the data packet commented out and clients work anyway, so
                // an empty list is a complete answer rather than a stub.
                None => {
                    out.push(0x2201, &LIST_OK);
                    out.push(0x2203, &LIST_OK);
                    true
                }
            },

            _ => false,
        }
    }

    fn unhandled_reply(&self, _key: &RequestKey) -> Option<UnhandledReply> {
        // This service knows four requests. Anything else is a client talking to
        // the wrong port, and there is no reply shape to guess at. The runtime
        // still records it, which is what makes a misconfigured port visible.
        None
    }
}
