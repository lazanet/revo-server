//! The HTTP side of the gate, for PES 2010 through 2013.
//!
//! [`crate::gate`] parses one request body. This module is the server around it:
//! the two endpoints the captured PES 2013 session actually contacts, and enough
//! HTTP to answer them.
//!
//! ```text
//! POST /ntl/api/GateInfo.php          Host: ntl.konamionline.com
//!      req=<hex of a JSON object>     User-Agent: NTL HttpModule/0.1
//!
//! GET  /ME287-E1/info/info_en.txt     Host: info.service.konamionline.com
//!                                     User-Agent: WinningEleven/12.0
//! ```
//!
//! # Why no HTTP crate
//!
//! Two endpoints, two verbs, no chunked bodies, no keep-alive that matters, no
//! TLS on the plaintext port. Hyper and its dependency tree would be several
//! hundred times the code of what is here for capability this never uses, in a
//! server whose entire point is being small. The parser below is strict about
//! the things that can go wrong with a real client and refuses everything else.
//!
//! # What this can and cannot answer
//!
//! | Endpoint | Status |
//! |---|---|
//! | `GET /<code>/info/info_<lang>.txt` | Served. Plain text, and a deployment supplies the bytes |
//! | `POST /ntl/api/GateInfo.php` | Parsed and logged; PES 2017 to PES 2021 get a minimal text reply, every other title is **refused** |
//!
//! The gate response is refused because the capture does not contain one: the
//! plaintext request was answered `301`, the client reconnected over TLS and then
//! closed without asking again. So the question is in hand and the answer is not,
//! and [`crate::gate::respond`] returns [`crate::gate::Unresolved`] rather than a
//! guess. Running this endpoint is how a deployment collects real requests, which
//! is the one thing that would let somebody finish it.
//!
//! The info file is different: its content is a message of the day, so getting it
//! "wrong" costs a client the text and nothing else. The capture shows the client
//! carrying on to the binary gate after fetching it, so it is not a gate on
//! progress. What this serves is whatever the deployment configured, verbatim.

use std::collections::BTreeMap;

use crate::config::NewsConfig;
use crate::gate::GateInfoRequest;

/// Longest request this will read before giving up.
///
/// The two real requests are a few hundred bytes. Anything approaching this is
/// not a PES client.
pub const MAX_REQUEST: usize = 16 * 1024;

/// A parsed HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    /// Path with any query string removed.
    pub path: String,
    /// Query string, without the `?`. Empty when there was none.
    pub query: String,
    /// `Host` header, lowercased. Empty when absent.
    ///
    /// Kept because it is the only thing distinguishing the two endpoints when a
    /// deployment points both hostnames at one address, which is exactly what the
    /// capture's operator did.
    pub host: String,
    pub user_agent: String,
    /// `Cookie` header, verbatim. Empty when absent.
    ///
    /// Only the web account panel reads this; neither of this module's own two
    /// endpoints ever sees a cookie from a real client.
    pub cookie: String,
    pub body: String,
    /// The address the connection came from, when a socket was read. `None`
    /// for a request parsed from bytes alone.
    ///
    /// The TCP peer, never a forwarding header: a header is whatever the
    /// client wrote, and a limiter keyed on it is a limiter the client picks
    /// its own key for.
    pub peer: Option<std::net::IpAddr>,
    /// The first address in `X-Forwarded-For`, when the header is present and
    /// parses as one. Never trusted on its own - a caller must first check
    /// [`Self::peer`] against a configured list of trusted proxy addresses,
    /// or this is exactly the client-picks-its-own-key problem [`Self::peer`]
    /// exists to avoid. See `pes_server::web_security::effective_peer`.
    pub forwarded_for: Option<std::net::IpAddr>,
    /// Every hop of `X-Forwarded-For`, left to right. Empty when the header is
    /// absent or any entry is not an address, so a malformed header is never
    /// partly believed.
    pub forwarded_chain: Vec<std::net::IpAddr>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HttpError {
    #[error("the request head is not complete")]
    Incomplete,
    #[error("malformed request line")]
    BadRequestLine,
    #[error("request is larger than {MAX_REQUEST} bytes")]
    TooLarge,
    #[error("body is not UTF-8")]
    NotUtf8,
    #[error("the request did not arrive within the time allowed")]
    TimedOut,
}

impl HttpRequest {
    /// Parse a whole request from bytes.
    ///
    /// Expects the head and the full body. [`head_len`] and [`content_length`]
    /// are what a reader uses to work out when that is true.
    pub fn parse(bytes: &[u8]) -> Result<Self, HttpError> {
        if bytes.len() > MAX_REQUEST {
            return Err(HttpError::TooLarge);
        }
        let head_end = head_len(bytes).ok_or(HttpError::Incomplete)?;
        let head =
            std::str::from_utf8(&bytes[..head_end]).map_err(|_| HttpError::BadRequestLine)?;
        let mut lines = head.split("\r\n");

        let request_line = lines.next().ok_or(HttpError::BadRequestLine)?;
        let mut parts = request_line.split(' ');
        let method = parts
            .next()
            .ok_or(HttpError::BadRequestLine)?
            .to_ascii_uppercase();
        let target = parts.next().ok_or(HttpError::BadRequestLine)?;
        // The version is present in every real request and this does not care
        // which it is, but its absence means the line is not a request line.
        parts.next().ok_or(HttpError::BadRequestLine)?;

        // An absolute URL in the request line, as a request to a proxy
        // carries it, is taken as its path: PES6's in-game browser sends
        // `POST http://<host>/ranking/... HTTP/1.0` straight to the server
        // (observed, 2026-09-30).
        let target = match target.split_once("://") {
            Some((_, rest)) => rest.find('/').map_or("/", |i| &rest[i..]),
            None => target,
        };
        let (path, query) = match target.split_once('?') {
            Some((p, q)) => (p, q),
            None => (target, ""),
        };

        let mut host = String::new();
        let mut user_agent = String::new();
        let mut cookie = String::new();
        let mut forwarded_for = None;
        let mut forwarded_chain: Vec<std::net::IpAddr> = Vec::new();
        let mut forwarded_bad = false;
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let value = value.trim();
            if name.eq_ignore_ascii_case("host") {
                // Port suffix dropped: a client that reached us on a redirected
                // hostname sends the name it looked up, sometimes with the port.
                host = value
                    .split(':')
                    .next()
                    .unwrap_or(value)
                    .to_ascii_lowercase();
            } else if name.eq_ignore_ascii_case("user-agent") {
                user_agent = value.to_string();
            } else if name.eq_ignore_ascii_case("cookie") {
                cookie = value.to_string();
            } else if name.eq_ignore_ascii_case("x-forwarded-for") {
                // The first hop, which is the original client only when
                // exactly one trusted proxy appended it. A deployment behind
                // more than one hop needs a caller that knows its chain; this
                // parser has no opinion beyond "one address, parseable".
                forwarded_for = value.split(',').next().and_then(|a| a.trim().parse().ok());
                // A header sent twice is one list, in order.
                for hop in value.split(',') {
                    match hop.trim().parse() {
                        Ok(ip) => forwarded_chain.push(ip),
                        Err(_) => forwarded_bad = true,
                    }
                }
            }
        }

        let body = std::str::from_utf8(&bytes[head_end..]).map_err(|_| HttpError::NotUtf8)?;

        Ok(Self {
            method,
            path: path.to_string(),
            query: query.to_string(),
            host,
            user_agent,
            cookie,
            body: body.to_string(),
            peer: None,
            forwarded_for,
            forwarded_chain: if forwarded_bad {
                Vec::new()
            } else {
                forwarded_chain
            },
        })
    }
}

/// Length of the request head including the blank line, if it is all there.
pub fn head_len(bytes: &[u8]) -> Option<usize> {
    head_len_from(bytes, 0)
}

/// [`head_len`], searching only from `from` onward.
///
/// A reader that calls this after every chunk passes where the last search
/// stopped, less the three bytes a terminator split across two chunks could
/// have left behind, so a request trickled in a byte at a time costs linear
/// work rather than quadratic.
pub fn head_len_from(bytes: &[u8], from: usize) -> Option<usize> {
    let from = from.min(bytes.len());
    bytes[from..]
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| from + i + 4)
}

/// The `Content-Length` a head declares, or zero when it declares none.
///
/// Returns `None` when the head is not complete, so a reader can tell "no body"
/// from "cannot tell yet".
pub fn content_length(bytes: &[u8]) -> Option<usize> {
    let head_end = head_len(bytes)?;
    let head = std::str::from_utf8(&bytes[..head_end]).ok()?;
    for line in head.split("\r\n").skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            return Some(value.trim().parse().unwrap_or(0));
        }
    }
    Some(0)
}

/// A response, before it is bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    /// Headers beyond `Content-Type`, `Content-Length` and `Connection`, which
    /// [`Self::to_bytes`] always writes itself. `Set-Cookie` and `Location` are
    /// the two the web account panel needs; nothing here parses either back
    /// out, because nothing in this crate has needed to yet.
    pub headers: Vec<(String, String)>,
}

impl HttpResponse {
    pub fn text(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "text/plain; charset=utf-8",
            body: body.into(),
            headers: Vec::new(),
        }
    }

    /// For a document a browser renders. See [`crate::assets`].
    pub fn html(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "text/html; charset=utf-8",
            body: body.into(),
            headers: Vec::new(),
        }
    }

    /// For a reply written the way the request was, which is what the
    /// authentication endpoint sends and receives.
    pub fn form(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "application/x-www-form-urlencoded; charset=utf-8",
            body: body.into(),
            headers: Vec::new(),
        }
    }

    /// For a MessagePack reply, which is what the authentication endpoint
    /// sends. A recorded session labels it `application/octet-stream` (observed).
    pub fn octet_stream(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "application/octet-stream",
            body: body.into(),
            headers: Vec::new(),
        }
    }

    pub fn xml(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "text/xml; charset=utf-8",
            body: body.into(),
            headers: Vec::new(),
        }
    }

    pub fn json(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            content_type: "application/json; charset=utf-8",
            body: body.into(),
            headers: Vec::new(),
        }
    }

    /// A `302 Found` pointing the browser at `location`, with no body worth
    /// reading. What a form handler answers with once it is done: a browser
    /// that posted the form gets a fresh `GET` for the redirected page rather
    /// than resubmitting the form on reload.
    pub fn redirect(location: &str) -> Self {
        Self::text(302, "").with_header("Location", location)
    }

    /// Add one header. Repeating a name (`Set-Cookie` may legitimately be sent
    /// more than once) appends rather than replaces.
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }

    fn reason(&self) -> &'static str {
        match self.status {
            200 => "OK",
            302 => "Found",
            303 => "See Other",
            400 => "Bad Request",
            403 => "Forbidden",
            404 => "Not Found",
            405 => "Method Not Allowed",
            413 => "Payload Too Large",
            429 => "Too Many Requests",
            500 => "Internal Server Error",
            501 => "Not Implemented",
            503 => "Service Unavailable",
            _ => "Unknown",
        }
    }

    /// Serialise, with `Connection: close`.
    ///
    /// Closing after each response is what the captured client does anyway: it
    /// opened a fresh connection for each of the two requests. Not keeping them
    /// alive means there is no second request to frame on a socket, which is the
    /// only part of HTTP/1.1 framing this would otherwise have to get right.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n",
            self.status,
            self.reason(),
            self.content_type,
            self.body.len(),
        )
        .into_bytes();
        // A header value built from request data must not carry a line break:
        // it would end the header block early and let the sender write the rest
        // of the response.
        let flat = |s: &str| s.replace(['\r', '\n'], "");
        for (name, value) in &self.headers {
            out.extend_from_slice(format!("{}: {}\r\n", flat(name), flat(value)).as_bytes());
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&self.body);
        out
    }
}

/// What the info endpoint serves, per language.
///
/// The key is the language tag from the path, so `info_en.txt` looks up `en`.
/// The content is served verbatim, because nothing establishes a format: the
/// capture contains the request and no response.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InfoFiles {
    by_language: BTreeMap<String, String>,
    fallback: Option<String>,
}

impl InfoFiles {
    pub fn new() -> Self {
        Self::default()
    }

    /// Text for one language tag.
    pub fn with(mut self, language: &str, text: &str) -> Self {
        self.by_language
            .insert(language.to_ascii_lowercase(), text.to_string());
        self
    }

    /// Text for every language with nothing more specific.
    pub fn with_fallback(mut self, text: &str) -> Self {
        self.fallback = Some(text.to_string());
        self
    }

    /// Build from the same news a binary-era deployment already configured.
    ///
    /// One item per paragraph, title then text. A deployment that knows the real
    /// format overrides this with [`InfoFiles::with`]; this exists so a
    /// deployment that configured news once gets something for both eras.
    pub fn from_news(config: &NewsConfig) -> Self {
        let text = config
            .news
            .iter()
            .map(|item| format!("{}\n{}\n", item.title, item.text))
            .collect::<Vec<_>>()
            .join("\n");
        Self::new().with_fallback(&text)
    }

    pub fn get(&self, language: &str) -> Option<&str> {
        self.by_language
            .get(&language.to_ascii_lowercase())
            .or(self.fallback.as_ref())
            .map(String::as_str)
    }
}

/// The title and language an info request names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoPath {
    /// `ME287-E1` in the capture. A Konami product code, which is this
    /// endpoint's discriminator the way `titleCode` is the gate's.
    pub title_code: String,
    /// `en` in the capture.
    pub language: String,
}

impl InfoPath {
    /// Match `/<code>/info/info_<lang>.txt`.
    pub fn parse(path: &str) -> Option<Self> {
        let mut parts = path.trim_start_matches('/').split('/');
        let title_code = parts.next()?;
        if parts.next()? != "info" {
            return None;
        }
        let file = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let language = file.strip_prefix("info_")?.strip_suffix(".txt")?;
        if title_code.is_empty() || language.is_empty() {
            return None;
        }
        Some(Self {
            title_code: title_code.to_string(),
            language: language.to_string(),
        })
    }
}

/// Everything the HTTP gate serves.
#[derive(Debug, Clone, Default)]
pub struct HttpGate {
    pub info: InfoFiles,
    pub news: NewsConfig,
    /// The 2021 generation's out-of-band endpoints, when this deployment serves
    /// them. `None` for the older titles, which advertise none.
    pub assets: Option<crate::assets::AssetService>,
    /// The title this listener belongs to, when it is that title's own port.
    /// `None` on a shared port, where the discovery request names its title.
    pub title: Option<String>,
    /// PES 2009's web service, on a listener that serves it. It answers every
    /// GET, so it is only ever given a port of its own.
    pub pes2009: Option<crate::pes2009_web::Pes2009Web>,
    /// PES 2008's and PES 2009's web service on a shared listener: answered
    /// only for their web host names ([`PES2009_WEB_HOSTS`]), because it
    /// answers every GET.
    pub pes2009_by_host: Option<crate::pes2009_web::Pes2009Web>,
    /// Where requests that name their title are noted, for the shared gate
    /// ports to read. See [`crate::gate_detect`].
    pub sightings: Option<std::sync::Arc<crate::gate_detect::Sightings>>,
    /// Rewritten host name to the original one, both lowercase. A request whose
    /// `Host` is a key here is routed as if it named the value, so a client
    /// sent through a hostname rewrite is told apart exactly as before.
    pub host_aliases: std::collections::HashMap<String, String>,
    /// Reverse proxies in front of this listener. A request whose TCP peer is
    /// one of these is attributed to the address in its `X-Forwarded-For`
    /// (see [`HttpRequest::attribute_to_forwarded`]); empty trusts no header.
    pub trusted_proxies: Vec<std::net::IpAddr>,
}

impl HttpRequest {
    /// Replace [`Self::peer`] with the client a trusted reverse proxy reports.
    ///
    /// Only when the TCP peer is in `trusted`. The chain is read from the
    /// right: each hop that is itself a trusted proxy is stepped over, and the
    /// first one that is not is the client. A header from an untrusted peer,
    /// an absent or malformed one, or a chain made only of trusted proxies
    /// leaves the peer as it was, so a client cannot choose the address it is
    /// attributed to. The same rule as `web_security::effective_peer`.
    pub fn attribute_to_forwarded(&mut self, trusted: &[std::net::IpAddr]) {
        let Some(peer) = self.peer.filter(|p| trusted.contains(p)) else {
            return;
        };
        if let Some(client) = self
            .forwarded_chain
            .iter()
            .rev()
            .find(|h| !trusted.contains(h))
        {
            self.peer = Some(*client);
        } else {
            self.peer = Some(peer);
        }
    }
}

impl HttpGate {
    pub fn new(news: NewsConfig) -> Self {
        Self {
            info: InfoFiles::from_news(&news),
            news,
            assets: None,
            title: None,
            pes2009: None,
            pes2009_by_host: None,
            sightings: None,
            host_aliases: Default::default(),
            trusted_proxies: Vec::new(),
        }
    }

    /// Note, per source address, the title each request names. See
    /// [`crate::gate_detect::title_of_http`].
    pub fn with_sightings(
        mut self,
        sightings: std::sync::Arc<crate::gate_detect::Sightings>,
    ) -> Self {
        self.sightings = Some(sightings);
        self
    }

    fn note_title(&self, request: &HttpRequest) {
        let (Some(store), Some(peer)) = (&self.sightings, request.peer) else {
            return;
        };
        let code = (request.path == GATE_INFO_PATH)
            .then(|| GateInfoRequest::parse_form(&request.body).ok())
            .flatten()
            .map(|r| r.title_code);
        if request.path == GATE_INFO_PATH && code.is_none() {
            return;
        }
        if let Some(title) = crate::gate_detect::title_of_http(&request.path, code.as_deref()) {
            store.record(
                peer,
                title,
                crate::gate_detect::Source::Http,
                std::time::Instant::now(),
            );
        }
    }

    /// Serve one title only. See [`Self::title`].
    pub fn for_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn with_info(mut self, info: InfoFiles) -> Self {
        self.info = info;
        self
    }

    /// Also serve the 2021 generation's out-of-band endpoints.
    pub fn with_assets(mut self, assets: crate::assets::AssetService) -> Self {
        self.assets = Some(assets);
        self
    }

    /// Serve PES 2009's web service. See [`crate::pes2009_web`].
    pub fn with_pes2009_web(mut self, web: crate::pes2009_web::Pes2009Web) -> Self {
        self.pes2009 = Some(web);
        self
    }

    /// Answer one request.
    ///
    /// Pure, so a test can drive every path without a socket, and so the
    /// listener below is only the part that reads and writes.
    pub fn route(&self, request: &HttpRequest) -> HttpResponse {
        if let Some(original) = self.host_aliases.get(&request.host) {
            let mut original_request = request.clone();
            original_request.host = original.clone();
            return self.route_named(&original_request);
        }
        self.route_named(request)
    }

    fn route_named(&self, request: &HttpRequest) -> HttpResponse {
        self.note_title(request);
        if request.host.starts_with(PES2009_WEB_HOSTS[0])
            || request.host.starts_with(PES2009_WEB_HOSTS[1])
        {
            if let Some(reply) = self
                .pes2009_by_host
                .as_ref()
                .and_then(|web| web.route(request))
            {
                return reply;
            }
        }
        if let Some(reply) = self.pes2009.as_ref().and_then(|web| web.route(request)) {
            return reply;
        }
        if request.path == GATE_INFO_PATH {
            return self.gate_info(request);
        }
        if let Some(info) = InfoPath::parse(&request.path) {
            return self.info_file(request, &info);
        }
        if let Some(assets) = &self.assets {
            if let Some(reply) = assets.route(request) {
                return reply;
            }
        }
        tracing::info!(
            method = %request.method,
            path = %request.path,
            host = %request.host,
            agent = %request.user_agent,
            peer = ?request.peer,
            "unrouted request",
        );
        crate::assets::unrouted_messagepack_response(&request.path)
            .unwrap_or_else(|| HttpResponse::text(404, "not found\n"))
    }

    fn gate_info(&self, request: &HttpRequest) -> HttpResponse {
        if request.method != "POST" {
            return HttpResponse::text(405, "GateInfo.php takes POST\n");
        }
        let parsed = match GateInfoRequest::parse_form(&request.body) {
            Ok(r) => r,
            Err(e) => {
                // Logged at warn because a request this endpoint cannot parse is
                // either a client this project has not seen or a bug here, and
                // both are worth an operator's attention.
                tracing::warn!(error = %e, body = ?request.body, "GateInfo request did not parse");
                return HttpResponse::text(400, format!("{e}\n"));
            }
        };
        // A client on another title's own port was sent there by a wrong
        // client-side port rule, which the operator needs to hear about.
        if let Some(title) = &self.title {
            if !parsed.title_code.eq_ignore_ascii_case(title) {
                tracing::warn!(
                    listener = %title,
                    title_code = %parsed.title_code,
                    "GateInfo request for another title on this title's own port",
                );
            }
        }
        // The point of running this endpoint at all. Logged at info so an
        // operator collecting requests does not have to raise the level.
        tracing::info!(
            listener = self.title.as_deref().unwrap_or("shared"),
            title_code = %parsed.title_code,
            locale = %parsed.locale,
            version = %parsed.version,
            extra = %parsed.extra,
            "GateInfo request",
        );
        match crate::gate::respond(&parsed, &self.news) {
            Ok(body) => HttpResponse {
                status: 200,
                content_type: "text/plain",
                body,
                headers: Vec::new(),
            },
            Err(unresolved) => HttpResponse::text(501, format!("{unresolved}\n")),
        }
    }

    fn info_file(&self, request: &HttpRequest, info: &InfoPath) -> HttpResponse {
        if request.method != "GET" {
            return HttpResponse::text(405, "the info file takes GET\n");
        }
        tracing::info!(
            title_code = %info.title_code,
            language = %info.language,
            "info file request",
        );
        match self.info.get(&info.language) {
            Some(text) => HttpResponse::text(200, text),
            // No text configured for this language and no fallback. Empty with a
            // 200 rather than a 404: the client asked for a message of the day
            // and there isn't one, which is not an error.
            None => HttpResponse::text(200, ""),
        }
    }
}

/// The web host names of PES 2008 and PES 2009 (READ, `client_config`).
pub const PES2009_WEB_HOSTS: [&str; 2] = ["pes2008web.", "pes2009web."];

/// The path the client posts its gate request to.
pub const GATE_INFO_PATH: &str = "/ntl/api/GateInfo.php";

#[cfg(feature = "listener")]
mod listener;
#[cfg(feature = "listener")]
pub use listener::{
    read_request, read_request_within, serve_connection, serve_connection_blocking,
    serve_connection_within, write_response, DEFAULT_REQUEST_TIMEOUT,
};

#[cfg(test)]
mod tests {
    /// PES6's in-game browser sends an absolute URL, as to a proxy, with a
    /// form body (observed, 2026-09-30).
    #[test]
    fn an_absolute_url_in_the_request_line_is_taken_as_its_path() {
        let raw = b"POST http://192.168.0.149/ranking/we10getgrpboard.html HTTP/1.0\r\n\
User-Agent: WinningEleven10/1.00 (KONAMI)\r\nContent-Type: application/x-www-form-urlencoded; Charset=ISO-8859-4\r\n\
Content-Length:28\r\n\r\npid=3&from=0&records=100\r\n\r\n";
        let r = HttpRequest::parse(raw).expect("parses");
        assert_eq!(
            (r.method.as_str(), r.path.as_str()),
            ("POST", "/ranking/we10getgrpboard.html")
        );
        assert!(r.body.starts_with("pid=3&from=0&records=100"));
    }

    use super::*;

    /// A terminator split across the point where the last search stopped is
    /// still found, as long as the caller backs up by three bytes.
    #[test]
    fn head_len_from_finds_a_terminator_split_across_searches() {
        let head = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
        for cut in 1..head.len() {
            let first = &head[..cut];
            let resume = if head_len_from(first, 0).is_some() {
                0
            } else {
                first.len().saturating_sub(3)
            };
            assert_eq!(
                head_len_from(head, resume),
                Some(head.len()),
                "cut at {cut}"
            );
        }
        assert_eq!(
            head_len_from(b"abc", 10),
            None,
            "a start past the end is not a panic"
        );
    }

    const CAPTURED: &str = "7b227469746c65436f6465223a2250455332303133222c226c6f63616c65\
223a224555222c2276657273696f6e223a22312e3034222c226578747261223a22227d";

    fn gate_post() -> Vec<u8> {
        let body = format!("req={CAPTURED}");
        format!(
            "POST /ntl/api/GateInfo.php HTTP/1.1\r\n\
             Host: ntl.konamionline.com\r\n\
             User-Agent: NTL HttpModule/0.1\r\n\
             Content-Type: application/x-www-form-urlencoded\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len(),
        )
        .into_bytes()
    }

    /// The request the capture's client actually sent, end to end.
    #[test]
    fn the_captured_gate_request_parses() {
        let r = HttpRequest::parse(&gate_post()).unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.path, GATE_INFO_PATH);
        assert_eq!(r.host, "ntl.konamionline.com");
        assert_eq!(r.user_agent, "NTL HttpModule/0.1");
        assert_eq!(
            GateInfoRequest::parse_form(&r.body).unwrap().title_code,
            "PES2013"
        );
    }

    /// The shared gate ports read these: the title a request names, by source
    /// address.
    fn forwarded(header: &str, peer: [u8; 4]) -> HttpRequest {
        let mut r = HttpRequest::parse(
            format!("GET / HTTP/1.1\r\nHost: h\r\nX-Forwarded-For: {header}\r\n\r\n").as_bytes(),
        )
        .unwrap();
        r.peer = Some(peer.into());
        r
    }

    #[test]
    fn a_trusted_proxy_s_forwarded_address_replaces_its_own() {
        let trusted: Vec<std::net::IpAddr> = vec![[127, 0, 0, 1].into()];
        let mut r = forwarded("198.51.100.4", [127, 0, 0, 1]);
        r.attribute_to_forwarded(&trusted);
        assert_eq!(r.peer, Some([198, 51, 100, 4].into()));
        // A client-supplied first hop is skipped: the last untrusted hop wins.
        let mut r = forwarded("10.9.9.9, 198.51.100.4", [127, 0, 0, 1]);
        r.attribute_to_forwarded(&trusted);
        assert_eq!(r.peer, Some([198, 51, 100, 4].into()));
        // A trusted hop at the right end is stepped over.
        let mut r = forwarded("198.51.100.4, 127.0.0.1", [127, 0, 0, 1]);
        r.attribute_to_forwarded(&trusted);
        assert_eq!(r.peer, Some([198, 51, 100, 4].into()));
    }

    #[test]
    fn an_untrusted_peer_keeps_its_own_address() {
        let mut r = forwarded("198.51.100.4", [203, 0, 113, 9]);
        r.attribute_to_forwarded(&[[127, 0, 0, 1].into()]);
        assert_eq!(r.peer, Some([203, 0, 113, 9].into()));
        let mut r = forwarded("198.51.100.4", [127, 0, 0, 1]);
        r.attribute_to_forwarded(&[]);
        assert_eq!(r.peer, Some([127, 0, 0, 1].into()));
    }

    #[test]
    fn a_malformed_forwarded_header_is_ignored() {
        for header in ["not-an-address", "198.51.100.4, junk", ""] {
            let mut r = forwarded(header, [127, 0, 0, 1]);
            r.attribute_to_forwarded(&[[127, 0, 0, 1].into()]);
            assert_eq!(r.peer, Some([127, 0, 0, 1].into()), "{header:?}");
        }
    }

    #[test]
    fn a_request_that_names_its_title_is_noted_against_its_address() {
        use crate::gate_detect::Sightings;
        let store = std::sync::Arc::new(Sightings::default());
        let gate = HttpGate::default().with_sightings(store.clone());
        let peer: std::net::IpAddr = [192, 0, 2, 7].into();
        let json = r#"{"titleCode":"PES2019","locale":"US","version":"1.06.00","extra":""}"#;
        let hex: String = json.bytes().map(|b| format!("{b:02x}")).collect();
        let mut post = HttpRequest::parse(
            format!(
                "POST /ntl/api/GateInfo.php HTTP/1.1\r\nHost: h\r\nContent-Length: {}\r\n\r\nreq={hex}",
                hex.len() + 4
            )
            .as_bytes(),
        )
        .unwrap();
        post.peer = Some(peer);
        gate.route(&post);
        let mut asset =
            HttpRequest::parse(b"GET //pes2020/auth/steam HTTP/1.1\r\nHost: h\r\n\r\n").unwrap();
        asset.peer = Some(peer);
        gate.route(&asset);
        // No peer, no note.
        let mut anonymous = asset.clone();
        anonymous.peer = None;
        gate.route(&anonymous);
        assert_eq!(store.addresses(), 1);
        let group = crate::gate_detect::Group {
            titles: vec![pes_proto::Title::Pes2019],
            default: pes_proto::Title::Pes2019,
        };
        let v = crate::gate_detect::decide(
            &group,
            &Default::default(),
            None,
            peer,
            &store,
            std::time::Instant::now(),
        );
        assert_eq!(v.basis, crate::gate_detect::Basis::Http);
    }

    /// One listener on port 80 serves every title's HTTP by host name: the
    /// GateInfo host and the info host of the 2010 to 2020 titles, and the web
    /// host of PES 2008 and PES 2009, which answers every GET and so must not
    /// answer the others.
    #[test]
    fn a_shared_port_80_dispatches_by_host() {
        let mut gate = HttpGate::default().with_info(InfoFiles::new().with("en", "hello"));
        gate.pes2009_by_host = Some(crate::pes2009_web::Pes2009Web {
            text: "web page".into(),
            ..Default::default()
        });
        let get = |host: &str, path: &str| {
            let raw = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
            gate.route(&HttpRequest::parse(raw.as_bytes()).unwrap())
        };
        for host in [
            "pes2009web.winning-eleven.net",
            "pes2008web.winning-eleven.net",
        ] {
            assert_eq!(get(host, "/anything").body, b"web page", "{host}");
        }
        for host in ["info.service.konamionline.com", "info.service.konami.net"] {
            assert_eq!(
                get(host, "/ME287-E1/info/info_en.txt").body,
                b"hello",
                "{host}"
            );
        }
        // The same path on the web host of another title is not PES 2009's.
        assert_ne!(get("ntl.konamionline.com", "/anything").body, b"web page");
        for (host, code) in [
            ("ntl.konamionline.com", "PES2015"),
            ("ntl.service.konami.net", "PES2019"),
        ] {
            let json =
                format!(r#"{{"titleCode":"{code}","locale":"US","version":"1","extra":""}}"#);
            let hex: String = json.bytes().map(|b| format!("{b:02x}")).collect();
            let raw = format!(
                "POST /ntl/api/GateInfo.php HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\nreq={hex}",
                hex.len() + 4
            );
            let reply = gate.route(&HttpRequest::parse(raw.as_bytes()).unwrap());
            assert_ne!(reply.status, 400, "{host}");
        }
    }

    /// The second request in the capture.
    #[test]
    fn the_captured_info_request_parses_and_is_routed() {
        let raw = b"GET /ME287-E1/info/info_en.txt HTTP/1.1\r\n\
                    Host: info.service.konamionline.com\r\n\
                    User-Agent: WinningEleven/12.0\r\n\r\n";
        let r = HttpRequest::parse(raw).unwrap();
        let info = InfoPath::parse(&r.path).expect("the captured path must route");
        assert_eq!(info.title_code, "ME287-E1");
        assert_eq!(info.language, "en");

        let gate = HttpGate::default().with_info(InfoFiles::new().with("en", "hello"));
        let response = gate.route(&r);
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"hello");
    }

    fn gate_post_for(code: &str) -> Vec<u8> {
        let json = format!(r#"{{"titleCode":"{code}","locale":"US","version":"1","extra":""}}"#);
        let hex: String = json.bytes().map(|b| format!("{b:02x}")).collect();
        let body = format!("req={hex}");
        format!(
            "POST /ntl/api/GateInfo.php HTTP/1.1\r\nHost: ntl.konamionline.com\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len(),
        )
        .into_bytes()
    }

    /// PES 2017 to PES 2021 are answered 200 with the minimal text reply; the
    /// lines are `KEY: value`, STATUS is 200 and the log upload is off.
    #[test]
    fn the_steam_generation_gets_a_200_text_reply() {
        for code in ["PES2017", "PES2018", "PES2019", "PES2020", "PES2021"] {
            let r = HttpRequest::parse(&gate_post_for(code)).unwrap();
            let response = HttpGate::default().route(&r);
            assert_eq!(response.status, 200, "{code}");
            assert_eq!(response.content_type, "text/plain", "{code}");
            let text = String::from_utf8(response.body).unwrap();
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(
                lines[..3],
                ["STATUS: 200", "API_STATUS: 0", "LOG_ACTIVE: 0"]
            );
            let time: u64 = lines[3]
                .strip_prefix("SERVER_TIME: ")
                .unwrap()
                .parse()
                .unwrap();
            assert!(time > 1_700_000_000);
            assert_eq!(lines.len(), 4);
        }
    }

    #[test]
    fn the_older_titles_are_still_refused() {
        for code in ["PES2013", "PES2015", "PES2016"] {
            let r = HttpRequest::parse(&gate_post_for(code)).unwrap();
            assert_eq!(HttpGate::default().route(&r).status, 501, "{code}");
        }
    }

    /// PES 2021's product code under the info host is answered 200 whatever
    /// text is configured: an empty message of the day is not an error.
    #[test]
    fn the_pes2021_info_path_answers_200() {
        let raw = b"GET /XME994-E1/info/info_en.txt HTTP/1.1\r\nHost: info.service.konamionline.com\r\n\r\n";
        let r = HttpRequest::parse(raw).unwrap();
        let response = HttpGate::default().route(&r);
        assert_eq!(response.status, 200);
        assert!(response.content_type.starts_with("text/plain"));
        let configured = HttpGate::default().with_info(InfoFiles::new().with("en", "hello"));
        assert_eq!(configured.route(&r).body, b"hello");
    }

    /// The gate response is refused, not invented. This test fails the day
    /// someone implements a guess, which is the point of it.
    #[test]
    fn the_gate_endpoint_refuses_rather_than_inventing_a_reply() {
        let r = HttpRequest::parse(&gate_post()).unwrap();
        let response = HttpGate::default().route(&r);
        assert_eq!(response.status, 501);
        assert!(
            String::from_utf8_lossy(&response.body).contains("not known"),
            "the refusal has to say why: {}",
            String::from_utf8_lossy(&response.body),
        );
    }

    #[test]
    fn a_gate_request_that_does_not_parse_is_a_400_naming_the_reason() {
        let raw = b"POST /ntl/api/GateInfo.php HTTP/1.1\r\n\
                    Host: x\r\nContent-Length: 7\r\n\r\nother=1";
        let response = HttpGate::default().route(&HttpRequest::parse(raw).unwrap());
        assert_eq!(response.status, 400);
        assert!(String::from_utf8_lossy(&response.body).contains("req"));
    }

    #[test]
    fn the_wrong_verb_is_405_rather_than_404() {
        // Distinguishing these matters when reading a log: a 404 says the path is
        // wrong and a 405 says the path is right and something else is not.
        let raw = b"GET /ntl/api/GateInfo.php HTTP/1.1\r\nHost: x\r\n\r\n";
        assert_eq!(
            HttpGate::default()
                .route(&HttpRequest::parse(raw).unwrap())
                .status,
            405
        );

        let raw = b"POST /ME287-E1/info/info_en.txt HTTP/1.1\r\nHost: x\r\n\r\n";
        assert_eq!(
            HttpGate::default()
                .route(&HttpRequest::parse(raw).unwrap())
                .status,
            405
        );
    }

    #[test]
    fn an_unknown_path_is_404() {
        let raw = b"GET /favicon.ico HTTP/1.1\r\nHost: x\r\n\r\n";
        assert_eq!(
            HttpGate::default()
                .route(&HttpRequest::parse(raw).unwrap())
                .status,
            404
        );
    }

    #[test]
    fn info_paths_that_are_not_info_paths_do_not_match() {
        assert!(InfoPath::parse("/ME287-E1/info/info_en.dat").is_none());
        assert!(InfoPath::parse("/ME287-E1/news/info_en.txt").is_none());
        assert!(InfoPath::parse("/ME287-E1/info/info_.txt").is_none());
        assert!(InfoPath::parse("/info/info_en.txt").is_none());
        assert!(InfoPath::parse("/ME287-E1/info/info_en.txt/x").is_none());
        assert!(InfoPath::parse("/ME287-E1/info/other.txt").is_none());
    }

    /// A deployment that pointed both redirected hostnames at one address gets
    /// one listener serving both, which is what the capture's operator did.
    #[test]
    fn one_listener_serves_both_hostnames() {
        let gate = HttpGate::default().with_info(InfoFiles::new().with_fallback("motd"));
        let info = HttpRequest::parse(
            b"GET /ME287-E1/info/info_fr.txt HTTP/1.1\r\nHost: info.service.konamionline.com\r\n\r\n",
        )
        .unwrap();
        assert_eq!(
            gate.route(&info).body,
            b"motd",
            "fallback covers a language with no text"
        );
        let gate_request = HttpRequest::parse(&gate_post()).unwrap();
        assert_ne!(
            gate.route(&gate_request).status,
            404,
            "the same gate answers both names"
        );
    }

    #[test]
    fn a_language_with_no_text_and_no_fallback_is_an_empty_two_hundred() {
        // Empty rather than 404: the client asked whether there is a message of
        // the day, and "no" is an answer.
        let gate = HttpGate::default().with_info(InfoFiles::new().with("ja", "..."));
        let raw = b"GET /ME287-E1/info/info_en.txt HTTP/1.1\r\nHost: x\r\n\r\n";
        let response = gate.route(&HttpRequest::parse(raw).unwrap());
        assert_eq!(response.status, 200);
        assert!(response.body.is_empty());
    }

    #[test]
    fn news_configured_once_serves_both_eras() {
        let news = NewsConfig::new().with_news(vec![crate::config::NewsItem::new("SYSTEM", "up")]);
        let gate = HttpGate::new(news);
        let raw = b"GET /ME287-E1/info/info_en.txt HTTP/1.1\r\nHost: x\r\n\r\n";
        let body = gate.route(&HttpRequest::parse(raw).unwrap()).body;
        let text = String::from_utf8(body).unwrap();
        assert!(
            text.contains("SYSTEM") && text.contains("up"),
            "got {text:?}"
        );
    }

    #[test]
    fn a_query_string_is_split_off_the_path() {
        let raw = b"GET /ME287-E1/info/info_en.txt?v=1 HTTP/1.1\r\nHost: x\r\n\r\n";
        let r = HttpRequest::parse(raw).unwrap();
        assert_eq!(r.path, "/ME287-E1/info/info_en.txt");
        assert_eq!(r.query, "v=1");
    }

    #[test]
    fn a_rewritten_host_is_routed_as_the_original() {
        let mut gate = HttpGate {
            pes2009_by_host: Some(crate::pes2009_web::Pes2009Web {
                login: None,
                text: "web page".into(),
                standings: Default::default(),
                now: None,
            }),
            ..Default::default()
        };
        let get = |gate: &HttpGate, host: &str| {
            let raw = format!("GET /anything HTTP/1.1\r\nHost: {host}\r\n\r\n");
            gate.route(&HttpRequest::parse(raw.as_bytes()).unwrap())
        };
        let alias = "pes2009web-winning-eleven-net.revo.example.com";
        assert_eq!(get(&gate, alias).status, 404);
        gate.host_aliases
            .insert(alias.into(), "pes2009web.winning-eleven.net".into());
        assert_eq!(get(&gate, alias).body, b"web page");
    }

    #[test]
    fn a_host_header_with_a_port_keeps_only_the_name() {
        let raw = b"GET / HTTP/1.1\r\nHost: info.service.konamionline.com:8080\r\n\r\n";
        assert_eq!(
            HttpRequest::parse(raw).unwrap().host,
            "info.service.konamionline.com"
        );
    }

    #[test]
    fn a_cookie_header_is_kept_verbatim_and_absent_is_empty() {
        let raw = b"GET / HTTP/1.1\r\nHost: x\r\nCookie: session=abc; other=1\r\n\r\n";
        assert_eq!(
            HttpRequest::parse(raw).unwrap().cookie,
            "session=abc; other=1"
        );
        assert_eq!(
            HttpRequest::parse(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
                .unwrap()
                .cookie,
            ""
        );
    }

    #[test]
    fn an_incomplete_head_is_told_apart_from_a_bad_one() {
        assert_eq!(
            HttpRequest::parse(b"GET / HTTP/1.1\r\n"),
            Err(HttpError::Incomplete)
        );
        assert_eq!(
            HttpRequest::parse(b"nonsense\r\n\r\n"),
            Err(HttpError::BadRequestLine)
        );
    }

    #[test]
    fn content_length_drives_how_much_body_to_read() {
        let raw = gate_post();
        assert_eq!(
            content_length(b"GET / HTTP/1.1\r\n"),
            None,
            "head not complete yet"
        );
        assert_eq!(
            content_length(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
            Some(0)
        );
        let declared = content_length(&raw).unwrap();
        assert_eq!(head_len(&raw).unwrap() + declared, raw.len());
    }

    #[test]
    fn an_oversized_request_is_refused_by_size_rather_than_parsed() {
        let raw = vec![b'x'; MAX_REQUEST + 1];
        assert_eq!(HttpRequest::parse(&raw), Err(HttpError::TooLarge));
    }

    #[test]
    fn a_redirect_carries_a_location_and_an_empty_body() {
        let bytes = HttpResponse::redirect("/login").to_bytes();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("HTTP/1.1 302 Found\r\n"));
        assert!(text.contains("Location: /login\r\n"));
        assert!(text.contains("Content-Length: 0\r\n"));
    }

    #[test]
    fn extra_headers_are_written_before_the_blank_line() {
        let bytes = HttpResponse::html(200, "hi")
            .with_header("Set-Cookie", "session=abc; HttpOnly")
            .to_bytes();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("Set-Cookie: session=abc; HttpOnly\r\n"));
        assert!(text.ends_with("\r\n\r\nhi"));
    }

    #[test]
    fn a_header_value_cannot_inject_a_line() {
        let bytes = HttpResponse::redirect("/a\r\nSet-Cookie: x=1\r\n\r\n<b>").to_bytes();
        let text = String::from_utf8(bytes).unwrap();
        let head = text.split("\r\n\r\n").next().unwrap();
        assert!(!head.lines().any(|l| l.starts_with("Set-Cookie")), "{head}");
    }

    #[test]
    fn a_response_serialises_with_a_content_length_and_a_close() {
        let bytes = HttpResponse::text(200, "hi").to_bytes();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("Content-Length: 2\r\n"));
        assert!(text.contains("Connection: close\r\n"));
        assert!(text.ends_with("\r\n\r\nhi"));
    }
}
