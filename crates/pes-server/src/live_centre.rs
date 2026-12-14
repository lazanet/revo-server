//! What the public Live page shows beyond the room list: a feed of match
//! events, how many players are searching per title, relay health, and the
//! team names a result can carry.
//!
//! Everything here is in memory and lost on restart (**chosen**: a feed is a
//! window on the last few minutes, and the durable record of a match is the
//! event log and the stored result).
//!
//! The feed is built from two sources the server already has each turn.
//! The per-second public board gives kick-off (a room that starts playing)
//! and goals (a room's score going up). The World's durable events give
//! "match found" (`MatchStarted`), the saved result (`MatchCompleted`) and a
//! match that ended unplayed (`MatchEndedEarly`). The match queue gives
//! "searching".
//!
//! **Seam.** A live goal names the side that scored, not the scorer or the
//! assist: no client reports them while the match runs. PES 2009 reports the
//! scorer's controller with its goal report and that reaches the stored
//! record (`MatchExtra::scorers`), so the finished result can name scorers
//! where the title sends them; assists and cards are held nowhere.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use pes_world::command::Event;
use pes_world::records::{ranking_pool, MatchRecord};
use pes_world::world::{OnlinePlayer, PublicLobby};

/// Items the feed keeps.
pub const FEED_LEN: usize = 200;

/// One line of the feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedItem {
    /// Rises by one per item, so a poller asks for what is newer than the
    /// last id it saw.
    pub id: u64,
    /// Unix seconds, by the server's clock.
    pub at: i64,
    /// The ranking pool of the title, empty where unknown.
    pub pool: &'static str,
    /// `searching`, `found`, `kickoff`, `goal`, `result` or `ended`.
    pub kind: &'static str,
    pub text: String,
}

/// Team names read from a game database, by the pool of the title that
/// played them. A title with no table here shows the id (**chosen**: no
/// other title's client team list has been read into the server).
#[derive(Debug, Clone, Default)]
pub struct TeamNames(Arc<HashMap<&'static str, HashMap<u16, String>>>);

impl TeamNames {
    pub fn new(names: HashMap<&'static str, HashMap<u16, String>>) -> Self {
        Self(Arc::new(names))
    }

    /// The name of a team, if this title has a table that holds it.
    pub fn name(&self, pool: &str, team: u16) -> Option<&str> {
        self.0.get(pool)?.get(&team).map(String::as_str)
    }

    /// What a result shows for a side's team: the name, else `Team <id>`,
    /// else nothing when the match reported no team.
    pub fn label(&self, pool: &str, team: Option<u16>) -> String {
        match team {
            None => String::new(),
            Some(t) => self
                .name(pool, t)
                .map_or_else(|| format!("Team {t}"), str::to_string),
        }
    }
}

/// One relay line for the Live page: what it is and how it is doing.
pub type RelayLine = (String, String);

type RelayProbe = Arc<dyn Fn() -> Vec<RelayLine> + Send + Sync>;

#[derive(Default)]
struct Inner {
    next: u64,
    ring: VecDeque<FeedItem>,
    /// Rooms seen playing: (lobby, room name) to the score last seen.
    playing: HashMap<(u16, String), (u32, u32)>,
    /// Profile id to name and pool, for items the events only name by id.
    known: HashMap<i32, (String, &'static str)>,
    searching: HashSet<i64>,
    queue: BTreeMap<&'static str, usize>,
    /// Players online at the last look, and the most seen since this process
    /// started.
    online: usize,
    peak: usize,
    /// When the World last published, Unix seconds; zero before the first.
    last_tick: i64,
}

/// A relay, TURN or STUN endpoint the deployment turned on: what it is and
/// whether it is answering now.
type EndpointProbe = Arc<dyn Fn() -> bool + Send + Sync>;

/// A registered endpoint: kind, name and its probe.
type EndpointEntry = (&'static str, String, EndpointProbe);

/// The shared live state: cheap to clone.
#[derive(Clone)]
pub struct LiveFeed {
    inner: Arc<Mutex<Inner>>,
    relays: Arc<Mutex<Vec<RelayProbe>>>,
    endpoints: Arc<Mutex<Vec<EndpointEntry>>>,
    /// When this process started, Unix seconds.
    started: i64,
}

impl Default for LiveFeed {
    fn default() -> Self {
        Self {
            inner: Arc::default(),
            relays: Arc::default(),
            endpoints: Arc::default(),
            started: crate::ops::unix_now(),
        }
    }
}

/// One configured relay, TURN or STUN endpoint, for the status block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointState {
    pub kind: &'static str,
    pub name: String,
    pub up: bool,
}

/// The counters the status block shows, read at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveCounts {
    pub started: i64,
    pub online: usize,
    pub peak: usize,
    pub queue: BTreeMap<&'static str, usize>,
    /// Seconds since the World last published, `None` before the first time.
    pub quiet_for: Option<i64>,
}

fn names(list: &[String]) -> String {
    if list.is_empty() {
        "-".into()
    } else {
        list.join(" + ")
    }
}

impl LiveFeed {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(inner: &mut Inner, at: i64, pool: &'static str, kind: &'static str, text: String) {
        inner.next += 1;
        let id = inner.next;
        inner.ring.push_back(FeedItem {
            id,
            at,
            pool,
            kind,
            text,
        });
        while inner.ring.len() > FEED_LEN {
            inner.ring.pop_front();
        }
    }

    /// Remember who is online, so an event that names a profile by id reads
    /// as a name and finds its title.
    pub fn note_players(&self, online: &[OnlinePlayer]) {
        let mut inner = self.inner.lock().expect("no panic holds this lock");
        for p in online {
            if inner.known.len() > 20_000 && !inner.known.contains_key(&p.profile.get()) {
                continue;
            }
            inner.known.insert(
                p.profile.get(),
                (p.name.clone(), ranking_pool(p.title.as_str())),
            );
        }
    }

    /// Read the public board: a room that started playing is a kick-off, and
    /// a room whose score rose is a goal.
    pub fn observe_board(&self, lobbies: &[PublicLobby], teams: &TeamNames, now: i64) {
        let mut inner = self.inner.lock().expect("no panic holds this lock");
        let mut live = HashSet::new();
        for l in lobbies {
            let pool = ranking_pool(l.title.as_str());
            for (id, name) in &l.users {
                inner.known.insert(id.get(), (name.clone(), pool));
            }
            for r in &l.rooms {
                let Some(g) = &r.game else { continue };
                let key = (l.id.get(), r.name.clone());
                live.insert(key.clone());
                let side = |players: &[String], team: Option<u16>| {
                    let t = teams.label(pool, team);
                    if t.is_empty() {
                        names(players)
                    } else {
                        format!("{} ({t})", names(players))
                    }
                };
                let (home, away) = (side(&g.home, g.home_team), side(&g.away, g.away_team));
                match inner.playing.get(&key).copied() {
                    None => {
                        Self::push(
                            &mut inner,
                            now,
                            pool,
                            "kickoff",
                            format!("Kick-off: {home} vs {away}"),
                        );
                        if g.score != (0, 0) {
                            Self::push(
                                &mut inner,
                                now,
                                pool,
                                "goal",
                                format!("{home} {}-{} {away}", g.score.0, g.score.1),
                            );
                        }
                    }
                    Some(seen) if g.score.0 > seen.0 || g.score.1 > seen.1 => {
                        let scorer = if g.score.0 > seen.0 { &home } else { &away };
                        Self::push(
                            &mut inner,
                            now,
                            pool,
                            "goal",
                            format!(
                                "Goal for {scorer}: {home} {}-{} {away}",
                                g.score.0, g.score.1
                            ),
                        );
                    }
                    Some(_) => {}
                }
                inner.playing.insert(key, g.score);
            }
        }
        inner.playing.retain(|k, _| live.contains(k));
    }

    /// Read the match queue: who just started searching, and how many are
    /// searching per title. A pid is a profile id.
    pub fn observe_queue(&self, searching: &[i64], online: &[OnlinePlayer], now: i64) {
        self.note_players(online);
        let mut inner = self.inner.lock().expect("no panic holds this lock");
        inner.online = online.len();
        inner.peak = inner.peak.max(online.len());
        inner.last_tick = now;
        let mut sizes: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut now_set = HashSet::new();
        for pid in searching {
            now_set.insert(*pid);
            let who = i32::try_from(*pid)
                .ok()
                .and_then(|p| inner.known.get(&p).cloned());
            // A ticket left by a player who has gone (a known leak of the
            // queue) belongs to no title and is not counted.
            let Some((name, pool)) = who else { continue };
            *sizes.entry(pool).or_default() += 1;
            if !inner.searching.contains(pid) {
                Self::push(
                    &mut inner,
                    now,
                    pool,
                    "searching",
                    format!("{name} is searching for a match"),
                );
            }
        }
        inner.searching = now_set;
        inner.queue = sizes;
    }

    /// Read the World's durable events of one turn.
    pub fn observe_events(&self, events: &[Event], teams: &TeamNames, now: i64) {
        let mut inner = self.inner.lock().expect("no panic holds this lock");
        for e in events {
            match e {
                Event::MatchStarted { home, away, .. } => {
                    let name = |p: &pes_world::ProfileId| {
                        inner
                            .known
                            .get(&p.get())
                            .map_or_else(|| format!("Profile {}", p.get()), |k| k.0.clone())
                    };
                    let pool = inner.known.get(&home.get()).map_or("", |k| k.1);
                    let text = format!("Match found: {} vs {}", name(home), name(away));
                    Self::push(&mut inner, now, pool, "found", text);
                }
                Event::MatchCompleted {
                    record: Some(record),
                    ..
                } => {
                    let pool = [record.home.profile, record.away.profile]
                        .iter()
                        .find_map(|p| inner.known.get(&p.get()).map(|k| k.1))
                        .unwrap_or("");
                    let extras = |side| -> Vec<String> {
                        record
                            .extras
                            .iter()
                            .filter(|(_, s)| *s == side)
                            .map(|(p, _)| {
                                inner
                                    .known
                                    .get(&p.get())
                                    .map_or_else(|| format!("Profile {}", p.get()), |k| k.0.clone())
                            })
                            .collect()
                    };
                    let text = result_line(
                        record,
                        pool,
                        teams,
                        &extras(pes_world::model::Side::Home),
                        &extras(pes_world::model::Side::Away),
                    );
                    Self::push(&mut inner, now, pool, "result", text);
                }
                Event::MatchEndedEarly {
                    title,
                    home,
                    away,
                    kicked_off,
                    ..
                } => {
                    let text = format!(
                        "{home} vs {away}: ended {}",
                        if *kicked_off {
                            "before the result"
                        } else {
                            "before kick-off"
                        }
                    );
                    Self::push(&mut inner, now, ranking_pool(title), "ended", text);
                }
                _ => {}
            }
        }
    }

    /// Items newer than `since`, oldest first, optionally of one pool, and
    /// the id to ask from next.
    pub fn since(&self, since: u64, pool: Option<&str>) -> (Vec<FeedItem>, u64) {
        let inner = self.inner.lock().expect("no panic holds this lock");
        let items = inner
            .ring
            .iter()
            .filter(|i| i.id > since && pool.is_none_or(|p| i.pool == p))
            .cloned()
            .collect();
        (items, inner.next)
    }

    /// Players searching, by title pool.
    pub fn queue_sizes(&self) -> BTreeMap<&'static str, usize> {
        self.inner
            .lock()
            .expect("no panic holds this lock")
            .queue
            .clone()
    }

    /// Register a relay, TURN or STUN endpoint the deployment turned on.
    /// `up` is asked each time the status is read.
    pub fn add_endpoint(&self, kind: &'static str, name: impl Into<String>, up: EndpointProbe) {
        self.endpoints
            .lock()
            .expect("no panic holds this lock")
            .push((kind, name.into(), up));
    }

    /// Every registered endpoint and whether it answers.
    pub fn endpoints(&self) -> Vec<EndpointState> {
        self.endpoints
            .lock()
            .expect("no panic holds this lock")
            .iter()
            .map(|(kind, name, up)| EndpointState {
                kind,
                name: name.clone(),
                up: up(),
            })
            .collect()
    }

    /// The counters the status block shows.
    pub fn counts(&self, now: i64) -> LiveCounts {
        let inner = self.inner.lock().expect("no panic holds this lock");
        LiveCounts {
            started: self.started,
            online: inner.online,
            peak: inner.peak,
            queue: inner.queue.clone(),
            quiet_for: (inner.last_tick > 0).then(|| (now - inner.last_tick).max(0)),
        }
    }

    /// Add a source of relay health, called on every Live page view.
    pub fn add_relay_probe(&self, probe: RelayProbe) {
        self.relays
            .lock()
            .expect("no panic holds this lock")
            .push(probe);
    }

    /// The relays the server runs and how loaded each is; empty when no
    /// relay is configured.
    pub fn relay_health(&self) -> Vec<RelayLine> {
        let probes = self
            .relays
            .lock()
            .expect("no panic holds this lock")
            .clone();
        probes.iter().flat_map(|p| p()).collect()
    }
}

/// `Result: A (Team) 2-1 B (Team)`, with the winner or draw left to the score.
pub fn result_line(
    record: &MatchRecord,
    pool: &str,
    teams: &TeamNames,
    home_extras: &[String],
    away_extras: &[String],
) -> String {
    let side = |s: &pes_world::records::MatchSide, extras: &[String]| {
        let mut who = vec![if s.profile.get() == 0 {
            "COM".to_string()
        } else {
            s.name.clone()
        }];
        who.extend(extras.iter().cloned());
        let t = teams.label(pool, s.team);
        if t.is_empty() {
            names(&who)
        } else {
            format!("{} ({t})", names(&who))
        }
    };
    format!(
        "Result: {} {}-{} {}",
        side(&record.home, home_extras),
        record.home.total(),
        record.away.total(),
        side(&record.away, away_extras),
    )
}
