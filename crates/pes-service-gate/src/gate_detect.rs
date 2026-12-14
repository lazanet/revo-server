//! Telling the titles of one gate port apart, per connection.
//!
//! PES 2015 and PES 2016 both dial TCP 15800. PES 2017 to PES 2021 all dial
//! 10000. Inside each group the frame, XOR key, Blowfish key and MessagePack
//! body are the same (OBSERVED for 2015/2016 and 2017 to 2020, READ from the
//! images for the constants), so the cipher cannot say which game is on the
//! other end. One listener serves the whole group and asks, per connection:
//!
//! 1. **The first request** (READ and OBSERVED). Every client opens its gate
//!    connection with `CMD_GET_SVRLIST` carrying `patch_version` and
//!    `dlc_version`. [`BUILDS`] maps those to a title. Nothing else in that
//!    request differs between titles: the field set is the same and `client`,
//!    `lang` and `timeout` are the same values.
//! 2. **The same address's recent HTTP requests.** Before the gate, PES 2015 to
//!    PES 2020 post `GateInfo.php` naming `titleCode` (PES 2021 does not post
//!    it), and the Steam generation fetches documents under a prefix of its own
//!    (`/pes2018/...`). An address that made such a request inside
//!    [`DetectConfig::http_window`] is probably the one connecting.
//! 3. **The same address's earlier gate connections.** A connection that opens
//!    with no build in it (the account connection starts with
//!    `CMD_GET_CHALLENGECODE`) belongs to the session whose gate connection was
//!    identified from the first request, for [`DetectConfig::session`].
//! 4. **A configured default.** Reported with the reason it was needed.
//!
//! When one address has live evidence for one title, that title is taken. When
//! it has evidence for several (two players behind one address, on different
//! titles of one group), a connection that opens within
//! [`DetectConfig::adjacent`] of one title's request, and of no other title's,
//! is taken to be that request's own: the account connection follows its HTTP
//! authentication by well under a second. Anything else is a race: the verdict
//! is the title most recently seen from the address (CHOSEN), and the log says
//! "race". A title whose tracked connections have all closed stops counting
//! after [`DetectConfig::closed_grace`]. A later connection with no build,
//! minutes after the last request of either title, is that case. Step 1 is
//! immune: it reads the connection's own bytes. A client whose build is not in
//! [`BUILDS`] (an older or newer one) falls through to steps 2 to 4, as does a
//! client that sends nothing within the peek timeout.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use pes_proto::{codec, kv2021, Framing, LoginCipher, Title};

/// The opening request of a gate connection, reduced to what identifies a title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstRequest {
    pub command: String,
    pub patch_version: Option<String>,
    pub dlc_version: Option<String>,
}

/// What the bytes received so far amount to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Peek {
    /// A frame has started and has not finished arriving.
    NeedMore,
    /// A complete request frame.
    Request(FirstRequest),
    /// Bytes that are not a request frame this module can read. The
    /// connection is handled as one with no first-request signal.
    Unreadable,
}

/// The largest first frame read. A real one is a couple of hundred bytes.
pub const MAX_FIRST_FRAME: usize = 4096;

/// Read the first request out of the start of a connection.
///
/// OBSERVED: the 0x0060 frame, XOR key `5b 9f 2e 64`, MD5 digest, Blowfish
/// body and MessagePack map are the same for PES 2015, 2016 and 2017 to 2020.
pub fn read_first_request(bytes: &[u8]) -> Peek {
    let packet = match codec::decode_with(bytes, &Framing::PES2021, MAX_FIRST_FRAME) {
        Ok(None) => return Peek::NeedMore,
        Ok(Some((packet, _))) => packet,
        Err(_) => return Peek::Unreadable,
    };
    let mut plain = packet.body;
    if LoginCipher::pes2013_shared().decrypt(&mut plain).is_err() {
        return Peek::Unreadable;
    }
    let Ok(message) = kv2021::decode(&plain) else {
        return Peek::Unreadable;
    };
    let text = |key: &str| message.text(key).map(str::to_owned);
    Peek::Request(FirstRequest {
        command: text("msgid").unwrap_or_default(),
        patch_version: text("patch_version"),
        dlc_version: text("dlc_version"),
    })
}

/// A title's own build, as its client reports it in `patch_version` and
/// `dlc_version`.
///
/// OBSERVED on a retail client's first gate frame: PES 2015 (1.01.00, 1.00)
/// and PES 2016 (1.01.00, 0.00); PES 2017 (1.04.01, 3.00); PES 2018 (1.05.02,
/// 4.01); PES 2019 (1.06.00, 6.00); PES 2020 (1.08.01, 8.00). PES 2021's
/// 1.07.02 and 7.00 are the build the recorded session's manifest reported to the
/// client, which the client echoes (INFERRED for the frame itself). These are
/// each title's last build, which Steam installs; an earlier build can
/// coincide with another title's and is not in the table. Patch is the key; the
/// data pack version only splits titles whose patch is equal (2015, 2016).
pub const BUILDS: [(Title, &str, &str); 7] = [
    (Title::Pes2015, "1.01.00", "1.00"),
    (Title::Pes2016, "1.01.00", "0.00"),
    (Title::Pes2017, "1.04.01", "3.00"),
    (Title::Pes2018, "1.05.02", "4.01"),
    (Title::Pes2019, "1.06.00", "6.00"),
    (Title::Pes2020, "1.08.01", "8.00"),
    (Title::Pes2021, "1.07.02", "7.00"),
];

/// Where a sighting of a title came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// An HTTP request that names its title: the `GateInfo.php` `titleCode`,
    /// or a path under the title's own prefix.
    Http,
    /// A gate connection identified from its own first request.
    Gate,
}

#[derive(Debug, Clone)]
struct Seen {
    title: Title,
    http: Option<Instant>,
    gate: Option<Instant>,
    /// Connections of this title from this address that are open now, as
    /// counted by [`Sightings::track`].
    open: u32,
    /// When the last tracked connection closed. `None` while one is open and
    /// for a note made by [`Sightings::record`] alone.
    closed: Option<Instant>,
}

/// Which titles each address has recently been seen playing.
///
/// Bounded: past [`Sightings::MAX_ADDRESSES`] addresses, those not seen
/// recently are dropped first.
#[derive(Debug, Default)]
pub struct Sightings {
    by_address: Mutex<HashMap<IpAddr, Vec<Seen>>>,
    /// Where changes are queued for the store, when the sightings are kept
    /// across restarts. See [`Sightings::persistent`].
    sink: Option<std::sync::mpsc::Sender<SinkMsg>>,
}

/// One address and title as a store keeps it. Times are Unix seconds, so they
/// still mean something after the process that wrote them has gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSighting {
    pub address: IpAddr,
    pub title: Title,
    pub http_at: Option<i64>,
    pub gate_at: Option<i64>,
}

/// Somewhere sightings survive a restart. Called from one background thread.
pub trait SightingStore: Send + 'static {
    fn save(&mut self, row: &StoredSighting);
    /// Rows seen at or after `since` (Unix seconds); the store may drop older.
    fn load_since(&mut self, since: i64) -> Vec<StoredSighting>;
}

#[derive(Debug)]
enum SinkMsg {
    Save(StoredSighting),
    Flush(std::sync::mpsc::Sender<()>),
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// A monotonic time as Unix seconds.
fn to_unix(at: Instant, now: Instant, wall: i64) -> i64 {
    match now.checked_duration_since(at) {
        Some(age) => wall - age.as_secs() as i64,
        None => wall + at.duration_since(now).as_secs() as i64,
    }
}

/// Unix seconds as a monotonic time. `None` when it lies before the clock's
/// own origin, which is far older than any window.
fn from_unix(unix: i64, now: Instant, wall: i64) -> Option<Instant> {
    if unix <= wall {
        now.checked_sub(Duration::from_secs((wall - unix) as u64))
    } else {
        Some(now + Duration::from_secs((unix - wall) as u64))
    }
}

impl Sightings {
    pub const MAX_ADDRESSES: usize = 8192;

    /// Sightings kept in `store`: the rows seen within `keep` are read back
    /// now, and every later change is queued to a background thread that
    /// writes it, so the accept path never waits on the database.
    ///
    /// A restored title counts as live until `keep` after its last
    /// sighting, and not by [`DetectConfig::closed_grace`]. CHOSEN: a restart
    /// closes every connection at once, and a client that was past its gate
    /// step reconnects straight to a service port with nothing in its first
    /// frame naming the game (READ and OBSERVED for PES 2010 to PES 2013,
    /// whose first frames carry no title field), so the address's earlier
    /// sighting is the only evidence there is. `keep` should be
    /// [`DetectConfig::session`].
    pub fn persistent(mut store: impl SightingStore, keep: Duration) -> std::sync::Arc<Self> {
        let (now, wall) = (Instant::now(), unix_now());
        let mut by_address: HashMap<IpAddr, Vec<Seen>> = HashMap::new();
        for row in store.load_since(wall - keep.as_secs() as i64) {
            let at = |t: Option<i64>| t.and_then(|t| from_unix(t, now, wall));
            let (http, gate) = (at(row.http_at), at(row.gate_at));
            if http.is_none() && gate.is_none() {
                continue;
            }
            by_address.entry(row.address).or_default().push(Seen {
                title: row.title,
                http,
                gate,
                open: 0,
                closed: None,
            });
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("sightings-store".into())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    match msg {
                        SinkMsg::Save(row) => store.save(&row),
                        SinkMsg::Flush(done) => {
                            let _ = done.send(());
                        }
                    }
                }
            })
            .expect("the sightings writer thread starts");
        std::sync::Arc::new(Self {
            by_address: Mutex::new(by_address),
            sink: Some(tx),
        })
    }

    /// Wait until every change made so far has reached the store.
    pub fn flush(&self) {
        if let Some(sink) = &self.sink {
            let (tx, rx) = std::sync::mpsc::channel();
            if sink.send(SinkMsg::Flush(tx)).is_ok() {
                let _ = rx.recv();
            }
        }
    }

    fn persist(&self, address: IpAddr, title: Title) {
        let Some(sink) = &self.sink else { return };
        let (now, wall) = (Instant::now(), unix_now());
        let row = {
            let all = self.by_address.lock().unwrap_or_else(|e| e.into_inner());
            all.get(&address)
                .and_then(|l| l.iter().find(|s| s.title == title))
                .map(|s| StoredSighting {
                    address,
                    title,
                    http_at: s.http.map(|t| to_unix(t, now, wall)),
                    gate_at: s.gate.map(|t| to_unix(t, now, wall)),
                })
        };
        if let Some(row) = row {
            let _ = sink.send(SinkMsg::Save(row));
        }
    }

    pub fn record(&self, address: IpAddr, title: Title, source: Source, at: Instant) {
        let mut all = self.by_address.lock().unwrap_or_else(|e| e.into_inner());
        if all.len() >= Self::MAX_ADDRESSES && !all.contains_key(&address) {
            let oldest = all
                .iter()
                .min_by_key(|(_, seen)| seen.iter().filter_map(|s| s.http.max(s.gate)).max())
                .map(|(ip, _)| *ip);
            if let Some(ip) = oldest {
                all.remove(&ip);
            }
        }
        let list = all.entry(address).or_default();
        let entry = match list.iter_mut().find(|s| s.title == title) {
            Some(entry) => entry,
            None => {
                list.push(Seen {
                    title,
                    http: None,
                    gate: None,
                    open: 0,
                    closed: None,
                });
                list.last_mut().expect("just pushed")
            }
        };
        let slot = match source {
            Source::Http => &mut entry.http,
            Source::Gate => &mut entry.gate,
        };
        *slot = Some(slot.map_or(at, |old| old.max(at)));
        drop(all);
        self.persist(address, title);
    }

    /// Note a connection that was identified as `title` and hold it open for
    /// as long as the returned guard lives. Dropping the guard (the
    /// connection ended) starts the clock on [`DetectConfig::closed_grace`],
    /// after which the note no longer names the address's title: a session
    /// that has disconnected must not outvote a game started since.
    pub fn track(self: &std::sync::Arc<Self>, address: IpAddr, title: Title) -> Tracked {
        let now = Instant::now();
        self.record(address, title, Source::Gate, now);
        self.with_entry(address, title, |s| {
            s.open += 1;
            s.closed = None;
        });
        Tracked {
            store: self.clone(),
            address,
            title,
        }
    }

    fn with_entry(&self, address: IpAddr, title: Title, f: impl FnOnce(&mut Seen)) {
        let mut all = self.by_address.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = all
            .get_mut(&address)
            .and_then(|l| l.iter_mut().find(|s| s.title == title))
        {
            f(entry);
        }
    }

    fn of(&self, address: IpAddr) -> Vec<Seen> {
        self.by_address
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&address)
            .cloned()
            .unwrap_or_default()
    }

    pub fn addresses(&self) -> usize {
        self.by_address
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

/// A connection counted open in a [`Sightings`] store; see
/// [`Sightings::track`].
#[derive(Debug)]
pub struct Tracked {
    store: std::sync::Arc<Sightings>,
    address: IpAddr,
    title: Title,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        let now = Instant::now();
        self.store.with_entry(self.address, self.title, |s| {
            s.open = s.open.saturating_sub(1);
            if s.open == 0 {
                s.closed = Some(now);
            }
            // CHOSEN: the session window runs from the last connection's end
            // as well as its start, so a player who stayed connected longer
            // than the window is still known when the server restarts.
            s.gate = Some(s.gate.map_or(now, |g| g.max(now)));
        });
        self.store.persist(self.address, self.title);
    }
}

/// The title an HTTP request names, when it names one.
///
/// `GateInfo.php` carries `titleCode` (`PES2015` to `PES2020`). The Steam
/// generation's document paths carry a prefix the gate put into the url list:
/// `/pes2016`, `/pes2017`, `/pes2018`, `/pes2019`, `/pes2020`. `/pes2015` is
/// not used: the terms documents of PES 2015 and PES 2016 are both under it
/// (`gateinfo::PES2015_EULA_PREFIX`), so it names neither. PES 2021's url list
/// has no prefix, so its authentication and live-data paths, which no other
/// title asks for without one, are taken for PES 2021.
pub fn title_of_http(path: &str, title_code: Option<&str>) -> Option<Title> {
    if let Some(code) = title_code {
        return Title::from_str(&code.to_ascii_lowercase());
    }
    let trimmed = path.trim_start_matches('/');
    let first = trimmed.split('/').next().unwrap_or("");
    match first {
        "pes2016" | "pes2017" | "pes2018" | "pes2019" | "pes2020" => Title::from_str(first),
        _ => {
            let rest = trimmed;
            (rest.starts_with("auth/steam") || rest.starts_with("livedata/"))
                .then_some(Title::Pes2021)
        }
    }
}

/// How long each kind of evidence stays good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectConfig {
    /// How long an HTTP request names the address's title. CHOSEN: the client
    /// posts `GateInfo.php` and connects to the gate within seconds, and the
    /// window is far longer than that so a slow start does not miss.
    pub http_window: Duration,
    /// How long a gate connection identified from its own bytes names the
    /// title of the address's later connections. CHOSEN: a menu connection can
    /// open minutes after login.
    pub session: Duration,
    /// A connection this soon after one title's request, and not this soon
    /// after any other title's, is that title's own. CHOSEN: the account
    /// connection opens within a second of the authentication request.
    pub adjacent: Duration,
    /// How long a connection is given to send its first request. CHOSEN:
    /// clients send it on connect.
    pub peek: Duration,
    /// How long a title's note from an address survives after its last
    /// tracked connection closed. CHOSEN: the gate connection of the Steam
    /// generation can close before its account connection opens, which takes
    /// seconds; a minute or two covers that and no more, so a player who quit
    /// one game and started another is not mistaken for the first.
    pub closed_grace: Duration,
}

impl Default for DetectConfig {
    fn default() -> Self {
        Self {
            http_window: Duration::from_secs(120),
            session: Duration::from_secs(1800),
            adjacent: Duration::from_secs(5),
            peek: Duration::from_secs(3),
            closed_grace: Duration::from_secs(120),
        }
    }
}

/// The titles one port serves and the one it falls back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub titles: Vec<Title>,
    pub default: Title,
}

/// What decided a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Basis {
    /// The connection's own first request named a build.
    Build,
    /// The connection's first frame left one title possible: its framing key
    /// and body format belong to that title alone (shared service ports).
    Frame,
    /// This address made an HTTP request that named the title.
    Http,
    /// This address's earlier gate connection was identified.
    Session,
    /// Nothing decided it. The reason says why.
    Default(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub title: Title,
    pub basis: Basis,
}

impl Verdict {
    /// Whether the connection's identity is worth remembering for the
    /// address's next connection.
    pub fn is_evidence(&self) -> bool {
        !matches!(self.basis, Basis::Default(_))
    }
}

/// Decide which title of `group` the connection from `address` is.
///
/// Pure: the clock and the store are passed in. The caller records the
/// verdict as a [`Source::Gate`] sighting when [`Verdict::is_evidence`].
pub fn decide(
    group: &Group,
    config: &DetectConfig,
    first: Option<&FirstRequest>,
    address: IpAddr,
    sightings: &Sightings,
    now: Instant,
) -> Verdict {
    // Titles still possible after the first request.
    let mut possible: Vec<Title> = group.titles.clone();
    let mut why = String::from("no build in the first request");
    if let Some(patch) = first.and_then(|f| f.patch_version.as_deref()) {
        let dlc = first.and_then(|f| f.dlc_version.as_deref());
        let by_patch: Vec<Title> = BUILDS
            .iter()
            .filter(|(t, p, _)| *p == patch && group.titles.contains(t))
            .map(|(t, _, _)| *t)
            .collect();
        match by_patch.as_slice() {
            [only] => {
                return Verdict {
                    title: *only,
                    basis: Basis::Build,
                };
            }
            [] => why = format!("patch_version {patch} is not a known build of this port"),
            several => {
                let by_dlc: Vec<Title> = BUILDS
                    .iter()
                    .filter(|(t, p, d)| *p == patch && Some(*d) == dlc && several.contains(t))
                    .map(|(t, _, _)| *t)
                    .collect();
                if let [only] = by_dlc.as_slice() {
                    return Verdict {
                        title: *only,
                        basis: Basis::Build,
                    };
                }
                why = format!(
                    "patch_version {patch} is shared by {} and dlc_version {} splits no further",
                    join(several),
                    dlc.unwrap_or("(absent)")
                );
                possible = several.to_vec();
            }
        }
    }

    // What this address has been seen playing, newest first.
    struct Evidence {
        title: Title,
        at: Instant,
        basis: Basis,
    }
    let fresh = |at: Option<Instant>, within: Duration| {
        at.filter(|t| {
            now.checked_duration_since(*t)
                .is_some_and(|age| age <= within)
        })
    };
    let mut evidence: Vec<Evidence> = sightings
        .of(address)
        .into_iter()
        .filter(|s| possible.contains(&s.title))
        .filter_map(|s| {
            let http = fresh(s.http, config.http_window).map(|at| (at, Basis::Http));
            // A note whose connections have all closed expires early.
            let alive = s.open > 0
                || s.closed.is_none_or(|c| {
                    now.checked_duration_since(c)
                        .is_none_or(|age| age <= config.closed_grace)
                });
            let gate = fresh(s.gate, config.session)
                .filter(|_| alive)
                .map(|at| (at, Basis::Session));
            http.into_iter()
                .chain(gate)
                .max_by_key(|(at, _)| *at)
                .map(|(at, basis)| Evidence {
                    title: s.title,
                    at,
                    basis,
                })
        })
        .collect();
    evidence.sort_by_key(|e| std::cmp::Reverse(e.at));

    let fallback = |reason: String| {
        // CHOSEN: when the port's default is a title the first frame already
        // ruled out, PES 6 among fixed-binary titles and PES 2013 among
        // text-body ones (the most played of each set), else the first
        // possible. The first possible alone served a PES 2013 account
        // connection as PES 2010.
        let title = if possible.contains(&group.default) {
            group.default
        } else if possible.contains(&Title::Pes6) {
            Title::Pes6
        } else if possible.contains(&Title::Pes2013) {
            Title::Pes2013
        } else {
            possible[0]
        };
        Verdict {
            title,
            basis: Basis::Default(reason),
        }
    };
    match evidence.as_slice() {
        [] => fallback(format!("{why}; no recent request from this address")),
        [only] => Verdict {
            title: only.title,
            basis: only.basis.clone(),
        },
        [newest, rest @ ..] => {
            let age = |e: &Evidence| now.checked_duration_since(e.at).unwrap_or_default();
            let others_adjacent: Vec<Title> = rest
                .iter()
                .filter(|e| age(e) <= config.adjacent)
                .map(|e| e.title)
                .collect();
            if age(newest) <= config.adjacent && others_adjacent.is_empty() {
                Verdict {
                    title: newest.title,
                    basis: newest.basis.clone(),
                }
            } else {
                // Nothing the connection sent or the address's timing settles
                // it. CHOSEN: the title the address was last seen as, over the
                // static default, because the player who just started a game
                // is more likely to be the one connecting than one who has
                // been quiet longer. Not remembered as evidence.
                let live: Vec<Title> = evidence.iter().map(|e| e.title).collect();
                Verdict {
                    title: newest.title,
                    basis: Basis::Default(format!(
                        "{why}; race: {} are all live from this address and none is the one \
                         request in the last {}s; took the most recent, {}",
                        join(&live),
                        config.adjacent.as_secs(),
                        newest.title.as_str()
                    )),
                }
            }
        }
    }
}

fn join(titles: &[Title]) -> String {
    titles
        .iter()
        .map(|t| t.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A shared gate port: the group, the evidence store and the timings.
#[derive(Debug, Clone)]
pub struct SharedGate {
    pub group: Group,
    pub config: DetectConfig,
    pub sightings: std::sync::Arc<Sightings>,
}

impl SharedGate {
    /// Decide and remember. `first` is what the connection opened with.
    pub fn identify(&self, address: IpAddr, first: Option<&FirstRequest>) -> Verdict {
        self.identify_tracked(address, first).0
    }

    /// As [`SharedGate::identify`], and when the verdict is evidence, the
    /// guard that keeps the note alive while the connection is open.
    pub fn identify_tracked(
        &self,
        address: IpAddr,
        first: Option<&FirstRequest>,
    ) -> (Verdict, Option<Tracked>) {
        let now = Instant::now();
        let verdict = decide(
            &self.group,
            &self.config,
            first,
            address,
            &self.sightings,
            now,
        );
        let guard = verdict
            .is_evidence()
            .then(|| self.sightings.track(address, verdict.title));
        (verdict, guard)
    }
}

/// Wait for the first request on `sock` without consuming it, so the
/// connection's reader still sees every byte.
#[cfg(feature = "listener")]
pub async fn peek_first_request(
    sock: &tokio::net::TcpStream,
    wait: Duration,
) -> Option<FirstRequest> {
    let deadline = tokio::time::Instant::now() + wait;
    let mut buf = vec![0u8; MAX_FIRST_FRAME];
    let mut seen = 0usize;
    loop {
        let n = match tokio::time::timeout_at(deadline, sock.peek(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => return None,
            Ok(Ok(n)) => n,
        };
        match read_first_request(&buf[..n]) {
            Peek::Request(request) => return Some(request),
            Peek::Unreadable => return None,
            Peek::NeedMore => {}
        }
        if n >= MAX_FIRST_FRAME {
            return None;
        }
        // `peek` returns at once while unread bytes sit in the buffer, so a
        // frame still arriving is waited for by sleeping, not by peeking.
        if n == seen {
            tokio::time::sleep_until(
                (tokio::time::Instant::now() + Duration::from_millis(5)).min(deadline),
            )
            .await;
        }
        seen = n;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pes_proto::KvMessage;

    fn ip(last: u8) -> IpAddr {
        IpAddr::from([192, 0, 2, last])
    }

    /// A first gate frame the way a client builds it: Blowfish body behind the
    /// inner header, wrapped in the 0x0060 frame.
    fn first_frame(patch: &str, dlc: &str) -> Vec<u8> {
        let mut message = KvMessage::new();
        message.set_text("msgid", "CMD_GET_SVRLIST");
        message.set_num("rqid", 1);
        message.set_text("svrtype", "GATE");
        message.set_text("client", "NETCLIENT");
        message.set_num("timeout", 0);
        message.set_text("lang", "US");
        message.set_text("patch_version", patch);
        message.set_text("dlc_version", dlc);
        let mut body = kv2021::encode_body(&message);
        LoginCipher::pes2013_shared()
            .encrypt(&mut body)
            .expect("block aligned");
        codec::encode_with(&Framing::PES2021, 0x0060, 1, &body)
    }

    fn request(patch: &str, dlc: &str) -> FirstRequest {
        match read_first_request(&first_frame(patch, dlc)) {
            Peek::Request(r) => r,
            other => panic!("{other:?}"),
        }
    }

    fn steam() -> Group {
        Group {
            titles: vec![
                Title::Pes2017,
                Title::Pes2018,
                Title::Pes2019,
                Title::Pes2020,
                Title::Pes2021,
            ],
            default: Title::Pes2021,
        }
    }

    fn fifteen_sixteen() -> Group {
        Group {
            titles: vec![Title::Pes2015, Title::Pes2016],
            default: Title::Pes2015,
        }
    }

    fn verdict(
        group: &Group,
        first: Option<&FirstRequest>,
        store: &Sightings,
        now: Instant,
    ) -> Verdict {
        decide(group, &DetectConfig::default(), first, ip(1), store, now)
    }

    #[test]
    fn a_first_frame_is_read_back_into_its_build() {
        let r = request("1.05.02", "4.01");
        assert_eq!(r.command, "CMD_GET_SVRLIST");
        assert_eq!(r.patch_version.as_deref(), Some("1.05.02"));
        assert_eq!(r.dlc_version.as_deref(), Some("4.01"));
    }

    #[test]
    fn a_partial_frame_asks_for_more_and_noise_is_unreadable() {
        let frame = first_frame("1.05.02", "4.01");
        assert_eq!(read_first_request(&frame[..10]), Peek::NeedMore);
        assert_eq!(
            read_first_request(&frame[..frame.len() - 1]),
            Peek::NeedMore
        );
        assert_eq!(
            read_first_request(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
            Peek::Unreadable
        );
    }

    #[test]
    fn every_title_of_the_steam_generation_is_read_from_its_build() {
        let store = Sightings::default();
        let now = Instant::now();
        for (title, patch, dlc) in BUILDS.iter().filter(|(t, _, _)| steam().titles.contains(t)) {
            let v = verdict(&steam(), Some(&request(patch, dlc)), &store, now);
            assert_eq!((v.title, v.basis), (*title, Basis::Build), "{title}");
        }
    }

    #[test]
    fn pes2015_and_pes2016_share_a_patch_and_are_split_by_the_data_pack() {
        let store = Sightings::default();
        let now = Instant::now();
        let fifteen = verdict(
            &fifteen_sixteen(),
            Some(&request("1.01.00", "1.00")),
            &store,
            now,
        );
        let sixteen = verdict(
            &fifteen_sixteen(),
            Some(&request("1.01.00", "0.00")),
            &store,
            now,
        );
        assert_eq!(
            (fifteen.title, fifteen.basis),
            (Title::Pes2015, Basis::Build)
        );
        assert_eq!(
            (sixteen.title, sixteen.basis),
            (Title::Pes2016, Basis::Build)
        );
    }

    #[test]
    fn a_title_not_on_the_port_is_not_chosen() {
        // PES 2020's build on a port configured for 2015 and 2016 only.
        let v = verdict(
            &fifteen_sixteen(),
            Some(&request("1.08.01", "8.00")),
            &Sightings::default(),
            Instant::now(),
        );
        assert_eq!(v.title, Title::Pes2015);
        assert!(matches!(v.basis, Basis::Default(_)));
    }

    #[test]
    fn a_shared_patch_with_an_unknown_data_pack_falls_through_with_the_reason() {
        let v = verdict(
            &fifteen_sixteen(),
            Some(&request("1.01.00", "2.00")),
            &Sightings::default(),
            Instant::now(),
        );
        let Basis::Default(reason) = v.basis else {
            panic!("{v:?}")
        };
        assert!(reason.contains("shared by"), "{reason}");
    }

    #[test]
    fn a_shared_patch_is_settled_by_the_titlecode_the_address_posted() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2016, Source::Http, now);
        let v = verdict(
            &fifteen_sixteen(),
            Some(&request("1.01.00", "2.00")),
            &store,
            now + Duration::from_secs(2),
        );
        assert_eq!((v.title, v.basis), (Title::Pes2016, Basis::Http));
    }

    #[test]
    fn an_unknown_build_defers_to_the_http_request_from_the_same_address() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2019, Source::Http, now);
        let first = request("1.06.01", "6.00");
        let v = verdict(&steam(), Some(&first), &store, now + Duration::from_secs(3));
        assert_eq!((v.title, v.basis), (Title::Pes2019, Basis::Http));
    }

    #[test]
    fn a_titlecode_for_a_title_not_on_the_port_is_ignored() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2016, Source::Http, now);
        let v = verdict(&steam(), None, &store, now);
        assert_eq!(v.title, Title::Pes2021);
        assert!(matches!(v.basis, Basis::Default(_)));
    }

    #[test]
    fn the_http_window_ends() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2018, Source::Http, now);
        let inside = verdict(&steam(), None, &store, now + Duration::from_secs(119));
        let outside = verdict(&steam(), None, &store, now + Duration::from_secs(121));
        assert_eq!((inside.title, inside.basis), (Title::Pes2018, Basis::Http));
        assert!(matches!(outside.basis, Basis::Default(_)));
    }

    #[test]
    fn another_address_is_not_taken_for_this_one() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(2), Title::Pes2018, Source::Http, now);
        let v = verdict(&steam(), None, &store, now);
        assert!(matches!(v.basis, Basis::Default(_)));
    }

    #[test]
    fn a_connection_with_no_build_follows_the_session_its_gate_connection_opened() {
        let shared = SharedGate {
            group: steam(),
            config: DetectConfig::default(),
            sightings: Default::default(),
        };
        let gate = shared.identify(ip(1), Some(&request("1.06.00", "6.00")));
        assert_eq!((gate.title, gate.basis), (Title::Pes2019, Basis::Build));
        // The account connection opens with CMD_GET_CHALLENGECODE: no build.
        let account = shared.identify(ip(1), None);
        assert_eq!(
            (account.title, account.basis),
            (Title::Pes2019, Basis::Session)
        );
    }

    #[test]
    fn the_session_outlasts_the_http_window_and_ends_at_its_own_limit() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2020, Source::Gate, now);
        let later = verdict(&steam(), None, &store, now + Duration::from_secs(900));
        let gone = verdict(&steam(), None, &store, now + Duration::from_secs(1801));
        assert_eq!((later.title, later.basis), (Title::Pes2020, Basis::Session));
        assert!(matches!(gone.basis, Basis::Default(_)));
    }

    #[test]
    fn a_later_launch_of_another_title_takes_over_from_an_old_session() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2020, Source::Gate, now);
        let later = now + Duration::from_secs(600);
        store.record(ip(1), Title::Pes2018, Source::Http, later);
        let v = verdict(&steam(), None, &store, later + Duration::from_secs(2));
        assert_eq!((v.title, v.basis), (Title::Pes2018, Basis::Http));
    }

    #[test]
    fn two_titles_behind_one_address_requesting_together_take_the_most_recent() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2019, Source::Http, now);
        store.record(
            ip(1),
            Title::Pes2020,
            Source::Http,
            now + Duration::from_secs(2),
        );
        let v = verdict(&steam(), None, &store, now + Duration::from_secs(3));
        assert_eq!(
            v.title,
            Title::Pes2020,
            "the newer request, not the default"
        );
        let Basis::Default(reason) = v.basis else {
            panic!("{v:?}")
        };
        assert!(reason.contains("race"), "{reason}");
    }

    #[test]
    fn the_race_still_cannot_move_a_connection_that_names_its_own_build() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2019, Source::Http, now);
        store.record(
            ip(1),
            Title::Pes2020,
            Source::Http,
            now + Duration::from_secs(2),
        );
        let v = verdict(
            &steam(),
            Some(&request("1.06.00", "6.00")),
            &store,
            now + Duration::from_secs(3),
        );
        assert_eq!((v.title, v.basis), (Title::Pes2019, Basis::Build));
    }

    #[test]
    fn the_connection_right_after_one_titles_request_is_that_titles_own() {
        // Two players behind one address: 2019 authenticated a minute ago, 2020
        // has just authenticated, and the account connection arrives.
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2019, Source::Gate, now);
        store.record(
            ip(1),
            Title::Pes2019,
            Source::Http,
            now + Duration::from_secs(1),
        );
        let later = now + Duration::from_secs(60);
        store.record(ip(1), Title::Pes2020, Source::Http, later);
        let v = verdict(&steam(), None, &store, later + Duration::from_secs(1));
        assert_eq!((v.title, v.basis), (Title::Pes2020, Basis::Http));
    }

    #[test]
    fn a_connection_long_after_both_titles_last_spoke_is_a_race() {
        let store = Sightings::default();
        let now = Instant::now();
        store.record(ip(1), Title::Pes2019, Source::Gate, now);
        store.record(
            ip(1),
            Title::Pes2020,
            Source::Gate,
            now + Duration::from_secs(100),
        );
        // 2019's menu connection, 200 s on: the newest sighting is not its own.
        let v = verdict(&steam(), None, &store, now + Duration::from_secs(300));
        assert_eq!(
            v.title,
            Title::Pes2020,
            "the newer sighting, not the default"
        );
        let Basis::Default(reason) = v.basis else {
            panic!("{v:?}")
        };
        assert!(reason.contains("race"), "{reason}");
    }

    /// OBSERVED race (full layout, one source address): PES 2017 clients had
    /// run and exited, then a PES 2019 joiner's connection with no build in
    /// its first request was served as the default, PES 2021.
    #[test]
    fn pes2019_after_pes2017_from_one_address_is_pes2019() {
        let shared = SharedGate {
            group: steam(),
            config: DetectConfig::default(),
            sightings: Default::default(),
        };
        let a = ip(1);
        // PES 2017's session: gate and account connections, then it exits.
        let (g17, t17) = shared.identify_tracked(a, Some(&request("1.04.01", "3.00")));
        assert_eq!(g17.title, Title::Pes2017);
        let (_, t17b) = shared.identify_tracked(a, None);
        // PES 2019 starts while the PES 2017 connections are still closing.
        drop((t17, t17b));
        let (g19, t19) = shared.identify_tracked(a, Some(&request("1.06.00", "6.00")));
        assert_eq!((g19.title, g19.basis), (Title::Pes2019, Basis::Build));
        let now = Instant::now();
        // Within the closed grace both are live: the newer is taken, not the
        // default.
        let v = decide(
            &steam(),
            &shared.config,
            None,
            a,
            &shared.sightings,
            now + Duration::from_secs(30),
        );
        assert_eq!(v.title, Title::Pes2019, "{v:?}");
        // Past it, PES 2017's note is gone and PES 2019's open connection
        // identifies the later one outright.
        let v = decide(
            &steam(),
            &shared.config,
            None,
            a,
            &shared.sightings,
            now + Duration::from_secs(300),
        );
        assert_eq!((v.title, v.basis), (Title::Pes2019, Basis::Session));
        drop(t19);
    }

    #[test]
    fn a_closed_connections_note_expires_after_the_grace_and_not_before() {
        let store = std::sync::Arc::new(Sightings::default());
        let cfg = DetectConfig::default();
        let guard = store.track(ip(1), Title::Pes2018);
        let now = Instant::now();
        let open = decide(
            &steam(),
            &cfg,
            None,
            ip(1),
            &store,
            now + Duration::from_secs(600),
        );
        assert_eq!((open.title, open.basis), (Title::Pes2018, Basis::Session));
        drop(guard);
        let soon = decide(
            &steam(),
            &cfg,
            None,
            ip(1),
            &store,
            now + Duration::from_secs(60),
        );
        assert_eq!(soon.title, Title::Pes2018);
        let gone = decide(
            &steam(),
            &cfg,
            None,
            ip(1),
            &store,
            now + Duration::from_secs(200),
        );
        assert!(matches!(gone.basis, Basis::Default(_)), "{gone:?}");
    }

    #[test]
    fn the_default_prefers_the_configured_title_and_otherwise_a_possible_one() {
        let v = verdict(&steam(), None, &Sightings::default(), Instant::now());
        assert_eq!(v.title, Title::Pes2021);
        let Basis::Default(reason) = v.basis else {
            panic!()
        };
        assert!(reason.contains("no recent request"), "{reason}");
        let group = Group {
            titles: vec![Title::Pes2015, Title::Pes2016],
            default: Title::Pes2019,
        };
        assert_eq!(
            verdict(&group, None, &Sightings::default(), Instant::now()).title,
            Title::Pes2015
        );
    }

    #[test]
    fn a_default_is_not_remembered_as_a_session() {
        let shared = SharedGate {
            group: steam(),
            config: DetectConfig::default(),
            sightings: Default::default(),
        };
        let first = shared.identify(ip(1), None);
        assert!(!first.is_evidence());
        assert_eq!(shared.sightings.addresses(), 0);
    }

    #[test]
    fn http_requests_name_their_title() {
        assert_eq!(
            title_of_http("/ntl/api/GateInfo.php", Some("PES2016")),
            Some(Title::Pes2016)
        );
        assert_eq!(
            title_of_http("/ntl/api/GateInfo.php", Some("ME287-E1")),
            None
        );
        assert_eq!(
            title_of_http("//pes2018/auth/steam", None),
            Some(Title::Pes2018)
        );
        assert_eq!(
            title_of_http("/pes2020/ranking/RANK", None),
            Some(Title::Pes2020)
        );
        assert_eq!(title_of_http("/pes2015/eula/pes", None), None);
        assert_eq!(title_of_http("/auth/steam", None), Some(Title::Pes2021));
        assert_eq!(title_of_http("/eula/pes", None), None);
    }

    #[test]
    fn the_store_is_bounded() {
        let store = Sightings::default();
        let now = Instant::now();
        for n in 0..(Sightings::MAX_ADDRESSES as u32 + 50) {
            store.record(
                IpAddr::from(n.to_be_bytes()),
                Title::Pes2018,
                Source::Http,
                now,
            );
        }
        assert!(store.addresses() <= Sightings::MAX_ADDRESSES);
    }
}
