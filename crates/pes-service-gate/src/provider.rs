//! Where news comes from.
//!
//! The message of the day is the one part of this service an operator changes
//! regularly, and the last thing they should have to restart a server to do. So
//! it comes from a provider rather than from a static list, with the same rule
//! that governs identity and community data elsewhere in this project:
//!
//! > Reads never leave the process.
//!
//! A client asking `0x2008` must not cause a file read, a database query or an
//! HTTP request. Providers are polled on a timer by [`NewsFeed`], which holds the
//! last result; the request path only ever reads that snapshot.
//!
//! # Failure serves stale rather than empty
//!
//! A provider that fails keeps the previous snapshot. Empty news is a visible
//! regression for every player who connects, and a forum being briefly
//! unreachable is not a reason to inflict it. This mirrors `CachingIdentity`,
//! which serves a stale success rather than locking out a known-good account.

use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use crate::config::NewsItem;

/// Default time between refreshes.
///
/// News changes on the order of days. A minute is already far more often than
/// anyone needs and keeps a misconfigured provider from hammering anything.
pub const DEFAULT_REFRESH: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum NewsError {
    #[error("news source unavailable: {0}")]
    Unavailable(String),
    #[error("news source returned something unusable: {0}")]
    Malformed(String),
}

/// Supplies the message of the day.
///
/// Called off the request path, so an implementation may block.
pub trait NewsProvider: Send {
    fn fetch(&mut self) -> Result<Vec<NewsItem>, NewsError>;

    /// How long to wait before asking again.
    fn refresh_interval(&self) -> Duration {
        DEFAULT_REFRESH
    }

    /// Name for logs, so an operator can tell which provider is failing.
    fn name(&self) -> &str {
        "news"
    }
}

/// A fixed list. The default, and what a deployment with nothing to say uses.
#[derive(Debug, Clone, Default)]
pub struct StaticNews {
    items: Vec<NewsItem>,
}

impl StaticNews {
    pub fn new(items: Vec<NewsItem>) -> Self {
        Self { items }
    }
}

impl NewsProvider for StaticNews {
    fn fetch(&mut self) -> Result<Vec<NewsItem>, NewsError> {
        Ok(self.items.clone())
    }

    /// Never changes, so never re-read.
    fn refresh_interval(&self) -> Duration {
        Duration::from_secs(u32::MAX as u64)
    }

    fn name(&self) -> &str {
        "static"
    }
}

/// Reads news from a text file, re-reading when it changes.
///
/// The format is deliberately not a config language. An operator writing a
/// message of the day should not have to escape quotes or worry about
/// indentation, and this is the one piece of server content that gets edited by
/// people who are not running the server.
///
/// ```text
/// Server maintenance
/// We will be down on Sunday from 14:00 UTC
/// for about an hour.
/// ---
/// New season
/// Division resets are live.
/// ```
///
/// First line of each block is the title, the rest is the body, blocks separated
/// by a line containing only `---`. Blank leading and trailing lines are dropped.
pub struct FileNews {
    path: std::path::PathBuf,
    interval: Duration,
}

impl FileNews {
    pub fn new(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            path: path.into(),
            interval: DEFAULT_REFRESH,
        }
    }

    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// Parse the file format. Exposed so it can be tested without a filesystem.
    pub fn parse(text: &str) -> Vec<NewsItem> {
        text.split('\n')
            .collect::<Vec<_>>()
            .split(|line| line.trim() == "---")
            .filter_map(|block| {
                let mut lines = block.iter().map(|l| l.trim_end_matches('\r'));
                let title = lines.by_ref().find(|l| !l.trim().is_empty())?;
                let body: Vec<&str> = lines.collect();
                let body = body.join("\n");
                Some(NewsItem::new(title.trim(), body.trim_matches('\n')))
            })
            .collect()
    }
}

impl NewsProvider for FileNews {
    fn fetch(&mut self) -> Result<Vec<NewsItem>, NewsError> {
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| NewsError::Unavailable(format!("{}: {e}", self.path.display())))?;
        Ok(Self::parse(&text))
    }

    fn refresh_interval(&self) -> Duration {
        self.interval
    }

    fn name(&self) -> &str {
        "file"
    }
}

/// Tries providers in order and serves the first that returns anything.
///
/// The shape for running a forum alongside a local file: ask the forum, fall
/// back to the file when it is down. A provider that errors does not stop the
/// chain, because one unreachable source should not suppress another's news.
pub struct ChainNews {
    links: Vec<Box<dyn NewsProvider>>,
}

impl ChainNews {
    pub fn new(links: Vec<Box<dyn NewsProvider>>) -> Self {
        Self { links }
    }
}

impl NewsProvider for ChainNews {
    fn fetch(&mut self) -> Result<Vec<NewsItem>, NewsError> {
        let mut last_error = None;
        for link in &mut self.links {
            match link.fetch() {
                // An empty result is a real answer, not a failure, but it is not
                // worth stopping the chain for: a source with nothing to say
                // should let the next one speak.
                Ok(items) if !items.is_empty() => return Ok(items),
                Ok(_) => continue,
                Err(e) => last_error = Some(e),
            }
        }
        match last_error {
            Some(e) => Err(e),
            None => Ok(Vec::new()),
        }
    }

    fn refresh_interval(&self) -> Duration {
        self.links
            .iter()
            .map(|l| l.refresh_interval())
            .min()
            .unwrap_or(DEFAULT_REFRESH)
    }

    fn name(&self) -> &str {
        "chain"
    }
}

/// The snapshot the request path reads.
///
/// Cheap to clone; every clone shares one snapshot, so a service handing a
/// profile to each connection task is not duplicating news per connection.
#[derive(Clone, Default)]
pub struct NewsFeed {
    items: Arc<RwLock<Arc<Vec<NewsItem>>>>,
}

impl NewsFeed {
    pub fn new(items: Vec<NewsItem>) -> Self {
        Self {
            items: Arc::new(RwLock::new(Arc::new(items))),
        }
    }

    /// The current snapshot.
    ///
    /// One read lock per `0x2008`, which is once per client connection rather
    /// than per packet, so this is not a hot path in any meaningful sense. The
    /// inner `Arc` means the lock is held only long enough to bump a refcount,
    /// never for the length of the render.
    ///
    /// A poisoned lock yields an empty list rather than panicking. A refresh
    /// thread that died must not take the whole service with it, and no news is
    /// a survivable outcome where a panic in a connection task is not.
    pub fn snapshot(&self) -> Arc<Vec<NewsItem>> {
        match self.items.read() {
            Ok(guard) => Arc::clone(&guard),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    pub fn set(&self, items: Vec<NewsItem>) {
        match self.items.write() {
            Ok(mut guard) => *guard = Arc::new(items),
            Err(poisoned) => *poisoned.into_inner() = Arc::new(items),
        }
    }
}

/// Drives a provider on its own schedule and publishes into a [`NewsFeed`].
///
/// Deliberately not a task or a thread. This project's runtime owns its own
/// scheduling, and a type that spawns something is a type that has to be shut
/// down. [`Refresher::tick`] is called by whatever timer the deployment already
/// has, and returns whether anything was published.
pub struct Refresher<P: NewsProvider> {
    provider: P,
    feed: NewsFeed,
    last: Option<Instant>,
    failures: u32,
}

impl<P: NewsProvider> Refresher<P> {
    pub fn new(provider: P, feed: NewsFeed) -> Self {
        Self {
            provider,
            feed,
            last: None,
            failures: 0,
        }
    }

    pub fn feed(&self) -> &NewsFeed {
        &self.feed
    }

    /// Consecutive failures since the last success, for logging and health.
    pub fn consecutive_failures(&self) -> u32 {
        self.failures
    }

    /// Refresh if the interval has elapsed.
    ///
    /// Returns `true` when a new snapshot was published. A failure leaves the
    /// previous snapshot in place and is reported through
    /// [`Self::consecutive_failures`] rather than by clearing the news.
    pub fn tick(&mut self, now: Instant) -> bool {
        if let Some(last) = self.last {
            if now.duration_since(last) < self.provider.refresh_interval() {
                return false;
            }
        }
        self.last = Some(now);
        match self.provider.fetch() {
            Ok(items) => {
                self.failures = 0;
                self.feed.set(items);
                true
            }
            Err(_) => {
                self.failures += 1;
                false
            }
        }
    }

    /// Refresh now, ignoring the interval. Used at startup so the first client
    /// does not see an empty feed while waiting for the first tick.
    pub fn refresh_now(&mut self) -> Result<(), NewsError> {
        self.last = Some(Instant::now());
        let items = self.provider.fetch().inspect_err(|_| self.failures += 1)?;
        self.failures = 0;
        self.feed.set(items);
        Ok(())
    }
}
